"""E2E test validating ps5-sysprobe-mcp against the official MCP Python SDK."""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path

import httpx
import pytest
from mcp import ClientSession
from mcp.client.streamable_http import streamable_http_client

REPO_ROOT = Path(__file__).resolve().parents[1]


def _find_cargo() -> str:
    found = shutil.which("cargo")
    if found:
        return found
    return str(Path.home() / ".cargo" / "bin" / ("cargo.exe" if os.name == "nt" else "cargo"))


@pytest.mark.asyncio
async def test_ps5_sysprobe_mcp_e2e() -> None:
    cargo = _find_cargo()
    build = subprocess.run(
        [cargo, "build", "--example", "mock_sysprobe_mcp", "-p", "ps5-sysprobe-core"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
        check=False,
    )
    assert build.returncode == 0, build.stderr

    bin_name = "mock_sysprobe_mcp.exe" if os.name == "nt" else "mock_sysprobe_mcp"
    exe = REPO_ROOT / "target" / "debug" / "examples" / bin_name
    proc = subprocess.Popen([str(exe), "910400"], cwd=REPO_ROOT, stdout=subprocess.PIPE, text=True)
    try:
        assert proc.stdout is not None
        ready = proc.stdout.readline().strip()
        port = int(ready.split()[1])
        url = f"http://127.0.0.1:{port}/mcp"

        async with httpx.AsyncClient(headers={"Authorization": "Bearer 910400"}) as hc:
            async with streamable_http_client(url, http_client=hc) as (r, w):
                async with ClientSession(r, w) as s:
                    init = await s.initialize()
                    assert init.server_info.name == "ps5-sysprobed"
                    tools = await s.list_tools()
                    assert len(tools.tools) == 5

                    info = json.loads((await s.call_tool("ps5_sys_info", {})).content[0].text)
                    assert info["ok"] is True
                    assert info["fw"] == "FW13.60"
                    assert info["os_release"] == "11.00-PS5"
                    assert info["cpu_count"] == 16
                    assert info["cpu_temp_c"] == 52
                    assert info["soc_temp_c"] is None

                    info2 = json.loads((await s.call_tool("ps5_sys_info", {})).content[0].text)
                    assert info2["soc_temp_c"] == 49

                    mem = json.loads((await s.call_tool("ps5_sys_memory_caps", {})).content[0].text)
                    assert mem["direct_free"] > 0

                    sto = json.loads((await s.call_tool("ps5_sys_storage", {})).content[0].text)
                    assert sto["mounts"][0]["path"] == "/data"
                    assert sto["mounts"][0]["status"] == "mounted"
                    usb_paths = [m["path"] for m in sto["mounts"] if m["path"].startswith("/mnt/usb")]
                    assert usb_paths == ["/mnt/usb0", "/mnt/usb1", "/mnt/usb2", "/mnt/usb3"]
                    assert all(m["mounted"] is False and m["status"] == "unmounted" for m in sto["mounts"] if m["path"].startswith("/mnt/usb"))

                    vm = json.loads((await s.call_tool("ps5_sys_video_mode", {})).content[0].text)
                    assert vm["ok"] is True

                    mods = json.loads((await s.call_tool("ps5_sys_loaded_modules", {})).content[0].text)
                    assert mods["ok"] is True
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()
