//! `ps5-sysprobe-core` — Zero-allocation `#![no_std]` PS5 hardware probe,
//! VideoOut, storage, and multi-FW diagnostics catalog.
//!
//! SPDX-License-Identifier: GPL-3.0-only
#![cfg_attr(not(feature = "std"), no_std)]

use core::fmt::Write;
use ps5_mcp_core::buf::{write_json_escaped, StackBuf};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_PORT: u16 = 9104;

pub const MCP_INSTRUCTIONS: &str = "Native no_std Rust PS5 hardware capability probe & multi-firmware diagnostics MCP server. Use ps5_sys_info for firmware/CPU/uptime/temps, ps5_sys_memory_caps for real direct and flexible memory limits (via ps5_memory_info_query), ps5_sys_storage for /data, /user, and /mnt/usb0 mount capacities, ps5_sys_video_mode for VideoOut resolution/refresh/HDR probing, and ps5_sys_loaded_modules to probe key PS5 system libraries and active processes.";

pub const MCP_TOOLS_JSON: &str = r#"[
{"name":"ps5_sys_info","description":"Returns exact PS5 firmware version, CPU count, kernel uptime, CPU/SoC temperatures, OS release, and process UID/PID.","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}},
{"name":"ps5_sys_memory_caps","description":"Queries real direct and flexible memory pools using PS5_PayloadSDK ps5_memory_info_query (total, free, largest contiguous free range, and range count).","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}},
{"name":"ps5_sys_storage","description":"Probes key PS5 filesystems (/data, /user, /mnt/usb0, /mnt/usb1, /system_ex) returning mount state, total bytes, free bytes, and usage percentage.","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}},
{"name":"ps5_sys_video_mode","description":"Probes libSceVideoOut resolution/refresh status via dynamic symbol resolution (with guaranteed immediate handle close).","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}},
{"name":"ps5_sys_loaded_modules","description":"Probes availability of key PS5 system modules (libkernel, libSceSysmodule, libSceVideoOut, libSceAudioIn, libSceAudioOut, libSceAvcap2, libScePad, libSceUserService) and total active process count.","annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false},"inputSchema":{"type":"object","properties":{}}}
]"#;

#[derive(Debug, Clone, Copy, Default)]
pub struct StorageEntry {
    pub mounted: bool,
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

pub fn write_storage_entry_json<const N: usize>(
    path: &str,
    entry: &StorageEntry,
    out: &mut StackBuf<N>,
) {
    let _ = out.write_str("{\"path\":\"");
    write_json_escaped(out, path);
    let _ = write!(
        out,
        "\",\"mounted\":{},\"total_bytes\":{},\"free_bytes\":{},\"used_bytes\":{},\"used_pct\":{}}}",
        entry.mounted,
        entry.total_bytes,
        entry.free_bytes,
        entry.used_bytes(),
        entry.used_pct()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_entry_pct_and_json() {
        let e = StorageEntry {
            mounted: true,
            total_bytes: 1_000_000,
            free_bytes: 250_000,
        };
        assert_eq!(e.used_bytes(), 750_000);
        assert_eq!(e.used_pct(), 75);
        let mut buf = StackBuf::<256>::new();
        write_storage_entry_json("/data", &e, &mut buf);
        assert!(buf.as_str().contains("\"used_pct\":75"));
    }
}
