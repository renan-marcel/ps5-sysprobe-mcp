//! `ps5-sysprobe-core` — Zero-allocation `#![no_std]` PS5 hardware probe,
//! VideoOut, storage, and multi-FW diagnostics catalog.
//!
//! SPDX-License-Identifier: GPL-3.0-only
#![cfg_attr(not(feature = "std"), no_std)]

use core::fmt::{self, Write};
use ps5_mcp_core::buf::write_json_escaped;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_PORT: u16 = 9104;

pub const MCP_INSTRUCTIONS: &str = "Native no_std Rust PS5 hardware capability probe & multi-firmware diagnostics MCP server. Use ps5_sys_info for firmware/CPU/uptime/temps (unavailable temperature sensors are returned as JSON null; os_release is kept separate from fw), ps5_sys_memory_caps for real direct and flexible memory limits (via ps5_memory_info_query), ps5_sys_storage for /data, /user, /mnt/usb0..3, and /system_ex mount capacities, ps5_sys_video_mode for VideoOut resolution/refresh/HDR probing, and ps5_sys_loaded_modules to inspect already-loaded PS5 system libraries and active processes without side effects.";

pub const MCP_TOOLS_JSON: &str = r#"[
{"name":"ps5_sys_info","description":"Returns exact PS5 firmware version (fw, initialized on daemon start), separate OS release (os_release), CPU count, kernel uptime, CPU/SoC temperatures in C (null when sensor is unavailable), and process UID/PID.","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}},
{"name":"ps5_sys_memory_caps","description":"Queries real direct and flexible memory pools using PS5_PayloadSDK ps5_memory_info_query (total, free, largest contiguous free range, and range count).","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}},
{"name":"ps5_sys_storage","description":"Probes key PS5 filesystems (/data, /user, /mnt/usb0..usb3, /system_ex). USB paths compare st_dev against /mnt to distinguish empty mountpoints (unmounted), mounted volumes, stat errors, and capacity read failures.","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}},
{"name":"ps5_sys_video_mode","description":"Probes libSceVideoOut resolution/refresh status via dynamic symbol resolution (with guaranteed immediate handle close).","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}},
{"name":"ps5_sys_loaded_modules","description":"Probes availability of key PS5 system modules (libkernel, libSceSysmodule, libSceVideoOut, libSceAudioIn, libSceAudioOut, libSceAvcap2, libScePad, libSceUserService) and total active process count.","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}}
]"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MountState {
    #[default]
    Unmounted,
    Mounted,
    CapacityError,
    StatError,
}

impl MountState {
    pub const fn from_c(code: i32) -> Self {
        match code {
            0 => Self::Unmounted,
            1 => Self::Mounted,
            2 => Self::CapacityError,
            _ => Self::StatError,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unmounted => "unmounted",
            Self::Mounted => "mounted",
            Self::CapacityError => "capacity_error",
            Self::StatError => "stat_error",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct StorageEntry {
    pub mounted: bool,
    pub state: MountState,
    pub error_errno: i32,
    pub total_bytes: u64,
    pub free_bytes: u64,
}

impl StorageEntry {
    pub fn used_bytes(&self) -> u64 {
        self.total_bytes.saturating_sub(self.free_bytes)
    }

    pub fn used_pct(&self) -> u32 {
        if self.total_bytes == 0 {
            return 0;
        }
        ((self.used_bytes().saturating_mul(100)) / self.total_bytes) as u32
    }
}

/// Write a temperature sensor reading as a JSON integer when `temp_c >= 0` or `null` when unavailable.
pub fn write_nullable_temp_c<W: Write + ?Sized>(out: &mut W, temp_c: i32) -> fmt::Result {
    if temp_c >= 0 {
        write!(out, "{}", temp_c)
    } else {
        out.write_str("null")
    }
}

pub struct SysInfoSnapshot<'a> {
    pub fw: &'a str,
    pub os_release: &'a str,
    pub cpu_count: u32,
    pub uptime_sec: u64,
    pub cpu_temp_c: i32,
    pub soc_temp_c: i32,
    pub pid: i32,
    pub uid: u32,
}

pub fn write_sys_info_json<W: Write + ?Sized>(
    info: &SysInfoSnapshot<'_>,
    out: &mut W,
) -> fmt::Result {
    out.write_str("{\"ok\":true,\"fw\":\"")?;
    write_json_escaped(out, info.fw)?;
    out.write_str("\",\"os_release\":\"")?;
    write_json_escaped(out, info.os_release)?;
    write!(
        out,
        "\",\"cpu_count\":{},\"uptime_sec\":{},\"cpu_temp_c\":",
        info.cpu_count, info.uptime_sec
    )?;
    write_nullable_temp_c(out, info.cpu_temp_c)?;
    out.write_str(",\"soc_temp_c\":")?;
    write_nullable_temp_c(out, info.soc_temp_c)?;
    write!(out, ",\"pid\":{},\"uid\":{}}}", info.pid, info.uid)
}

pub fn write_storage_entry_json<W: Write + ?Sized>(
    path: &str,
    entry: &StorageEntry,
    out: &mut W,
) -> fmt::Result {
    out.write_str("{\"path\":\"")?;
    write_json_escaped(out, path)?;
    write!(
        out,
        "\",\"mounted\":{},\"status\":\"{}\",\"error_errno\":{},\"total_bytes\":{},\"free_bytes\":{},\"used_bytes\":{},\"used_pct\":{}}}",
        entry.mounted,
        entry.state.as_str(),
        entry.error_errno,
        entry.total_bytes,
        entry.free_bytes,
        entry.used_bytes(),
        entry.used_pct()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ps5_mcp_core::buf::StackBuf;

    #[test]
    fn storage_entry_pct_and_json() {
        let e = StorageEntry {
            mounted: true,
            state: MountState::Mounted,
            error_errno: 0,
            total_bytes: 1_000_000,
            free_bytes: 250_000,
        };
        assert_eq!(e.used_bytes(), 750_000);
        assert_eq!(e.used_pct(), 75);
        let mut buf = StackBuf::<256>::new();
        write_storage_entry_json("/data", &e, &mut buf).unwrap();
        assert!(buf.as_str().contains("\"used_pct\":75"));
        assert!(buf.as_str().contains("\"status\":\"mounted\""));

        buf.clear();
        let u = StorageEntry {
            mounted: false,
            state: MountState::Unmounted,
            error_errno: 0,
            total_bytes: 0,
            free_bytes: 0,
        };
        write_storage_entry_json("/mnt/usb0", &u, &mut buf).unwrap();
        assert!(buf.as_str().contains("\"mounted\":false,\"status\":\"unmounted\""));

        buf.clear();
        let cap_err = StorageEntry {
            mounted: true,
            state: MountState::CapacityError,
            error_errno: 5,
            total_bytes: 0,
            free_bytes: 0,
        };
        write_storage_entry_json("/mnt/usb1", &cap_err, &mut buf).unwrap();
        assert!(buf.as_str().contains("\"mounted\":true,\"status\":\"capacity_error\",\"error_errno\":5"));
    }

    #[test]
    fn sys_info_emits_null_for_unavailable_soc_temp_and_preserves_valid_values() {
        let mut buf = StackBuf::<512>::new();
        let snap = SysInfoSnapshot {
            fw: "FW13.60",
            os_release: "11.00-PS5",
            cpu_count: 16,
            uptime_sec: 1200,
            cpu_temp_c: 45,
            soc_temp_c: -1,
            pid: 111,
            uid: 0,
        };
        write_sys_info_json(&snap, &mut buf).unwrap();
        assert!(buf.as_str().contains(r#""fw":"FW13.60","os_release":"11.00-PS5""#));
        assert!(buf.as_str().contains(r#""cpu_temp_c":45,"soc_temp_c":null"#));

        buf.clear();
        let snap2 = SysInfoSnapshot {
            soc_temp_c: 51,
            ..snap
        };
        write_sys_info_json(&snap2, &mut buf).unwrap();
        assert!(buf.as_str().contains(r#""cpu_temp_c":45,"soc_temp_c":51"#));
    }
}
