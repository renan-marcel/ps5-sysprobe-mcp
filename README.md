# ps5-sysprobe-mcp

> **Native `#![no_std]` Rust PS5 Hardware Capability Probe, VideoOut & Multi-Firmware Diagnostics MCP Server (`ps5-sysprobed.elf`, FW 1.00–14.42).**
>
> Part of the **[PS5 MCP Suite](https://renan-marcel.github.io/ps5-mcp-suite/)** · Powered by [`renan-marcel/ps5-mcp-core`](https://github.com/renan-marcel/ps5-mcp-core) + [`renan-marcel/PS5_PayloadSDK`](https://github.com/renan-marcel/PS5_PayloadSDK).

## Features

- Runs **MCP Streamable HTTP (`2025-03-26`)** directly on the PS5 at `http://<PS5_IP>:9104/mcp` (zero PC proxy required) + Web UI at `http://<PS5_IP>:9104/`.
- **6-digit PIN** persisted at `/data/ps5-sysprobe-mcp/pin.txt` (`0600`) with 30s lockout after 5 wrong attempts.
- **5 MCP tools:**
  - `ps5_sys_info` — exact firmware, OS release, CPU count, kernel uptime, CPU/SoC temperatures, PID/UID.
  - `ps5_sys_memory_caps` — direct & flexible memory limits via `ps5_memory_info_query`.
  - `ps5_sys_storage` — mount state & free/total capacity for `/data`, `/user`, `/mnt/usb0`, `/mnt/usb1`, `/system_ex`.
  - `ps5_sys_video_mode` — `libSceVideoOut` resolution/refresh probing with guaranteed handle close.
  - `ps5_sys_loaded_modules` — availability probe of core PS5 system libraries + active process count.

## Build

```powershell
.\build.ps1
# Outputs out\ps5-sysprobed.elf
```

## License

[GPL-3.0-only](LICENSE.txt)
