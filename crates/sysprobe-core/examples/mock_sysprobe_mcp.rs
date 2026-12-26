//! Host mock MCP server for E2E validation of `ps5-sysprobe-mcp` against the official MCP SDK.
use std::env;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::{Duration, Instant};

use ps5_mcp_core::auth::{AuthGuard, AuthOutcome};
use ps5_mcp_core::buf::StackBuf;
use ps5_mcp_core::http::{
    parse_content_length_header, parse_http_request_line, parse_pin_header, send_auth_failure,
    send_cors_preflight, send_pin_required, HttpMethod, HttpWriter,
};
use ps5_mcp_core::mcp::{handle_mcp_http, send_tool_text, McpServerInfo, McpToolHandler};
use ps5_sysprobe_core::{
    write_storage_entry_json, write_sys_info_json, MountState, StorageEntry, SysInfoSnapshot,
    MCP_INSTRUCTIONS, MCP_TOOLS_JSON, VERSION,
};

struct MockSysprobe {
    calls: u32,
}

impl McpToolHandler for MockSysprobe {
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
                self.calls += 1;
                let mut b = StackBuf::<512>::new();
                let snap = SysInfoSnapshot {
                    fw: "FW13.60",
                    os_release: "11.00-PS5",
                    cpu_count: 16,
                    uptime_sec: 3600,
                    cpu_temp_c: 52,
                    soc_temp_c: if (self.calls & 1) == 1 { -1 } else { 49 },
                    pid: 111,
                    uid: 0,
                };
                write_sys_info_json(&snap, &mut b).unwrap();
                send_tool_text(writer, id_raw, b.as_str(), false);
            }
            "ps5_sys_memory_caps" => send_tool_text(
                writer,
                id_raw,
                r#"{"ok":true,"direct_total":0,"direct_free":58556416,"direct_largest":56623104,"direct_ranges":2,"flexible_configured":8589934592,"flexible_available":8100000000}"#,
                false,
            ),
            "ps5_sys_storage" => {
                let mut b = StackBuf::<1024>::new();
                core::fmt::Write::write_str(&mut b, "{\"ok\":true,\"mounts\":[").unwrap();
                write_storage_entry_json(
                    "/data",
                    &StorageEntry {
                        mounted: true,
                        state: MountState::Mounted,
                        error_errno: 0,
                        total_bytes: 600_000_000_000,
                        free_bytes: 300_000_000_000,
                    },
                    &mut b,
                )
                .unwrap();
                for usb in ["/mnt/usb0", "/mnt/usb1", "/mnt/usb2", "/mnt/usb3"] {
                    core::fmt::Write::write_str(&mut b, ",").unwrap();
                    write_storage_entry_json(
                        usb,
                        &StorageEntry {
                            mounted: false,
                            state: MountState::Unmounted,
                            error_errno: 0,
                            total_bytes: 0,
                            free_bytes: 0,
                        },
                        &mut b,
                    )
                    .unwrap();
                }
                core::fmt::Write::write_str(&mut b, "]}").unwrap();
                send_tool_text(writer, id_raw, b.as_str(), false);
            }
            "ps5_sys_video_mode" => send_tool_text(
                writer,
                id_raw,
                r#"{"ok":true,"available":true,"width":3840,"height":2160,"refresh_hz":60,"hdr":false}"#,
                false,
            ),
            "ps5_sys_loaded_modules" => send_tool_text(
                writer,
                id_raw,
                r#"{"ok":true,"process_count":48,"modules":[{"name":"libkernel","available":true},{"name":"libSceVideoOut","available":true}]}"#,
                false,
            ),
            _ => send_tool_text(writer, id_raw, "Unknown tool", true),
        }
    }
}

fn main() {
    let pin = env::args().nth(1).unwrap_or_else(|| "910400".into());
    let mut arr = [0u8; 6];
    arr.copy_from_slice(&pin.as_bytes()[..6]);
    let mut guard = AuthGuard::new(arr);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    println!("READY {port}");
    let _ = std::io::stdout().flush();
    let start = Instant::now();
    let mut handler = MockSysprobe { calls: 0 };

    for stream in listener.incoming().flatten() {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let Ok(mut writer) = stream.try_clone() else { continue };
        let mut reader = BufReader::new(stream);
        let mut first = String::new();
        if reader.read_line(&mut first).unwrap_or(0) == 0 {
            continue;
        }
        let Some(req) = parse_http_request_line(&first) else { continue };
        let mut pin_hdr = String::new();
        let mut cl = 0usize;
        loop {
            let mut h = String::new();
            let n = reader.read_line(&mut h).unwrap_or(0);
            if n == 0 || h == "\r\n" || h == "\n" {
                break;
            }
            if let Some(p) = parse_pin_header(&h) {
                pin_hdr = p.to_string();
            } else if let Some(c) = parse_content_length_header(&h) {
                cl = c;
            }
        }
        let mut body = vec![0u8; cl];
        if cl > 0 && reader.read_exact(&mut body).is_err() {
            continue;
        }
        if req.method == HttpMethod::Options {
            send_cors_preflight(&mut writer);
        } else if req.path == "/mcp" {
            if req.method == HttpMethod::Get || req.method == HttpMethod::Delete {
                handle_mcp_http(req.method, "", &mut handler, &mut writer);
                continue;
            }
            if pin_hdr.is_empty() {
                send_pin_required(&mut writer);
                continue;
            }
            match guard.verify(pin_hdr.as_bytes(), start.elapsed().as_millis() as u64) {
                AuthOutcome::Accepted => {
                    handle_mcp_http(req.method, &String::from_utf8_lossy(&body), &mut handler, &mut writer);
                }
                other => send_auth_failure(&mut writer, other),
            }
        }
    }
}
