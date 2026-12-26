//! `ps5-sysprobed` — Native `#![no_std]` Rust PS5 Hardware Probe & Multi-FW Diagnostics MCP Server.
//! Built on `renan-marcel/ps5-mcp-core` + `renan-marcel/PS5_PayloadSDK`.
#![cfg_attr(not(test), no_std)]

use core::ffi::{c_char, c_int};
use core::fmt::Write;

use ps5_mcp_core::buf::{write_json_escaped, StackBuf};
use ps5_mcp_core::http::HttpWriter;
use ps5_mcp_core::mcp::{
    send_streaming_tool_text_fn, send_tool_text, McpServerInfo, McpToolHandler,
};
use ps5_mcp_runtime::{run_daemon, DaemonConfig, Ps5McpApp, RuntimeFirmware};
use ps5_sysprobe_core::{
    write_storage_entry_json, write_sys_info_json, MountState, StorageEntry, SysInfoSnapshot,
    DEFAULT_PORT, MCP_INSTRUCTIONS, MCP_TOOLS_JSON, VERSION,
};

const WEB_UI_HTML: &str = include_str!("web_ui.html");

#[repr(C)]
#[derive(Default)]
struct Ps5StorageStat {
    mounted: i32,
    state: i32,
    error_errno: i32,
    total_bytes: u64,
    free_bytes: u64,
}

#[repr(C)]
#[derive(Default)]
struct Ps5VideoMode {
    available: i32,
    stage: i32,
    error_code: i32,
    loaded_on_demand: i32,
    width: u32,
    height: u32,
    refresh_hz: u32,
    flags: u32,
}

fn video_stage_str(stage: i32) -> &'static str {
    match stage {
        0 => "ok",
        1 => "module_load",
        2 => "symbol",
        3 => "open",
        4 => "query",
        _ => "unknown",
    }
}

extern "C" {
    fn ps5_sysprobe_cpu_temp() -> i32;
    fn ps5_sysprobe_soc_temp() -> i32;
    fn ps5_sysprobe_cpu_count() -> u32;
    fn ps5_sysprobe_uptime_sec() -> u64;
    fn ps5_sysprobe_pid() -> i32;
    fn ps5_sysprobe_uid() -> u32;
    fn ps5_sysprobe_osrelease(buf: *mut c_char, cap: u32) -> u32;
    fn ps5_sysprobe_statvfs(path: *const c_char, out: *mut Ps5StorageStat);
    fn ps5_sysprobe_video_mode(out: *mut Ps5VideoMode);
    fn ps5_sysprobe_is_module_loaded(soname: *const c_char, sym_name: *const c_char) -> i32;
    fn ps5_sysprobe_proc_count() -> u32;
}

struct SysprobeApp {
    fw: RuntimeFirmware,
}

impl SysprobeApp {
    const fn new() -> Self {
        Self {
            fw: RuntimeFirmware::new(),
        }
    }
}

impl McpToolHandler for SysprobeApp {
    fn server_info(&self) -> McpServerInfo {
        McpServerInfo {
            name: "ps5-sysprobed",
            version: VERSION,
            instructions: MCP_INSTRUCTIONS,
            tools_json: MCP_TOOLS_JSON,
        }
    }

    fn call_tool<W: HttpWriter>(
        &mut self,
        name: &str,
        _arguments_json: &str,
        id_raw: &str,
        writer: &mut W,
    ) {
        match name {
            "ps5_sys_info" => {
                let mut os_buf = [0u8; 64];
                let os_len = unsafe {
                    ps5_sysprobe_osrelease(os_buf.as_mut_ptr().cast(), os_buf.len() as u32)
                } as usize;
                let os_str = core::str::from_utf8(&os_buf[..os_len.min(os_buf.len())])
                    .unwrap_or("Prospero");
                let snap = SysInfoSnapshot {
                    fw: self.firmware_str(),
                    os_release: os_str,
                    cpu_count: unsafe { ps5_sysprobe_cpu_count() },
                    uptime_sec: unsafe { ps5_sysprobe_uptime_sec() },
                    cpu_temp_c: unsafe { ps5_sysprobe_cpu_temp() },
                    soc_temp_c: unsafe { ps5_sysprobe_soc_temp() },
                    pid: unsafe { ps5_sysprobe_pid() },
                    uid: unsafe { ps5_sysprobe_uid() },
                };
                send_streaming_tool_text_fn(writer, id_raw, false, |out| {
                    write_sys_info_json(&snap, out)
                });
            }
            "ps5_sys_memory_caps" => {
                let mut mem = ps5_sys::MemoryInfo::default();
                let rc = unsafe { ps5_sys::ps5_memory_info_query(&mut mem) };
                send_streaming_tool_text_fn(writer, id_raw, false, |out| {
                    write!(
                        out,
                        "{{\"ok\":true,\"query_rc\":{},\"direct_total\":{},\"direct_free\":{},\"direct_largest\":{},\"direct_ranges\":{},\"flexible_configured\":{},\"flexible_available\":{}}}",
                        rc,
                        mem.direct_total,
                        mem.direct_free,
                        mem.direct_largest,
                        mem.direct_ranges,
                        mem.flexible_configured,
                        mem.flexible_available,
                    )
                });
            }
            "ps5_sys_storage" => {
                const MOUNTS: &[(&str, &core::ffi::CStr)] = &[
                    ("/data", c"/data"),
                    ("/user", c"/user"),
                    ("/mnt/usb0", c"/mnt/usb0"),
                    ("/mnt/usb1", c"/mnt/usb1"),
                    ("/mnt/usb2", c"/mnt/usb2"),
                    ("/mnt/usb3", c"/mnt/usb3"),
                    ("/system_ex", c"/system_ex"),
                ];
                let mut entries = [StorageEntry::default(); 7];
                for (i, (_, cpath)) in MOUNTS.iter().enumerate() {
                    let mut st = Ps5StorageStat::default();
                    unsafe { ps5_sysprobe_statvfs(cpath.as_ptr(), &mut st) };
                    entries[i] = StorageEntry {
                        mounted: st.mounted != 0,
                        state: MountState::from_c(st.state),
                        error_errno: st.error_errno,
                        total_bytes: st.total_bytes,
                        free_bytes: st.free_bytes,
                    };
                }
                send_streaming_tool_text_fn(writer, id_raw, false, |out| {
                    out.write_str("{\"ok\":true,\"mounts\":[")?;
                    for (i, (label, _)) in MOUNTS.iter().enumerate() {
                        if i > 0 {
                            out.write_str(",")?;
                        }
                        write_storage_entry_json(label, &entries[i], out)?;
                    }
                    out.write_str("]}")
                });
            }
            "ps5_sys_video_mode" => {
                let mut vm = Ps5VideoMode::default();
                unsafe { ps5_sysprobe_video_mode(&mut vm) };
                let fw = self.firmware_str();
                send_streaming_tool_text_fn(writer, id_raw, false, |out| {
                    out.write_str("{\"ok\":true,\"fw\":\"")?;
                    write_json_escaped(out, fw)?;
                    write!(
                        out,
                        "\",\"available\":{},\"stage\":\"{}\",\"loaded_on_demand\":{},\"error_code\":{},\"error_code_hex\":\"0x{:08x}\",\"width\":{},\"height\":{},\"refresh_hz\":{},\"flags\":{}}}",
                        vm.available != 0,
                        video_stage_str(vm.stage),
                        vm.loaded_on_demand != 0,
                        vm.error_code,
                        vm.error_code as u32,
                        vm.width,
                        vm.height,
                        vm.refresh_hz,
                        vm.flags,
                    )
                });
            }
            "ps5_sys_loaded_modules" => {
                const PROBES: &[(&str, &core::ffi::CStr, &core::ffi::CStr)] = &[
                    ("libkernel", c"libkernel_sys.sprx", c"sceKernelGetDirectMemorySize"),
                    ("libSceSysmodule", c"libSceSysmodule.sprx", c"sceSysmoduleLoadModule"),
                    ("libSceVideoOut", c"libSceVideoOut.sprx", c"sceVideoOutOpen"),
                    ("libSceAudioIn", c"libSceAudioIn.sprx", c"sceAudioInOpen"),
                    ("libSceAudioOut", c"libSceAudioOut.sprx", c"sceAudioOutOpen"),
                    ("libSceAvcap2", c"libSceAvcap2.sprx", c"sceAvcap2Initialize"),
                    ("libScePad", c"libScePad.sprx", c"scePadInit"),
                    ("libSceUserService", c"libSceUserService.sprx", c"sceUserServiceInitialize"),
                ];
                let proc_count = unsafe { ps5_sysprobe_proc_count() };
                let mut loaded = [false; 8];
                for (i, (_, soname, sym)) in PROBES.iter().enumerate() {
                    loaded[i] = unsafe {
                        ps5_sysprobe_is_module_loaded(soname.as_ptr(), sym.as_ptr())
                    } != 0;
                }
                send_streaming_tool_text_fn(writer, id_raw, false, |out| {
                    write!(out, "{{\"ok\":true,\"side_effect_free\":true,\"process_count\":{},\"modules\":[", proc_count)?;
                    for (i, (mname, _, _)) in PROBES.iter().enumerate() {
                        if i > 0 {
                            out.write_str(",")?;
                        }
                        write!(out, "{{\"name\":\"{}\",\"loaded\":{},\"available\":{}}}", mname, loaded[i], loaded[i])?;
                    }
                    out.write_str("]}")
                });
            }
            _ => send_tool_text(writer, id_raw, "Unknown tool", true),
        }
    }
}

impl Ps5McpApp for SysprobeApp {
    fn on_start(&mut self, fw: &str) {
        self.fw.set(fw);
    }

    fn firmware_str(&self) -> &str {
        self.fw.as_str()
    }

    fn status_json(&mut self, fw: &str, out: &mut StackBuf<512>) {
        let _ = (|| -> core::fmt::Result {
            out.write_str("{\"ok\":true,\"name\":\"ps5-sysprobed\",\"version\":\"")?;
            write_json_escaped(out, VERSION)?;
            out.write_str("\",\"fw\":\"")?;
            write_json_escaped(out, fw)?;
            write!(
                out,
                "\",\"cpu_count\":{},\"uptime_sec\":{}}}",
                unsafe { ps5_sysprobe_cpu_count() },
                unsafe { ps5_sysprobe_uptime_sec() }
            )
        })();
    }

    fn web_ui_html(&self) -> Option<&'static str> {
        Some(WEB_UI_HTML)
    }
}

const CONFIG: DaemonConfig = DaemonConfig {
    app_name: "ps5-sysprobed",
    version: VERSION,
    comm_prefix: c"ps5-sysprobed",
    data_dir: c"/data/ps5-sysprobe-mcp",
    pin_path: c"/data/ps5-sysprobe-mcp/pin.txt",
    quiet_path: c"/data/ps5-sysprobe-mcp/quiet",
    default_port: DEFAULT_PORT,
};

#[cfg(not(test))]
#[no_mangle]
pub extern "C" fn main(
    argc: c_int,
    argv: *const *const c_char,
    _envp: *const *const c_char,
) -> c_int {
    let mut app = SysprobeApp::new();
    run_daemon(argc, argv, &CONFIG, &mut app)
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    extern "C" {
        fn abort() -> !;
    }
    unsafe { abort() }
}
