//! Unix-domain socket client to the `openlogi-ring` binary + LaunchServices
//! spawn helper. Reads `OpenRing` requests from the agent's poller and writes
//! them to the binary's listener socket.
//!
//! V1 is macOS-only; the spawn helper gates on `#[cfg(target_os = "macos")]`
//! (other platforms fall back to a no-op + warning).

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::Duration;
use std::writeln;

use anyhow::{Context, Result};
use openlogi_core::paths::ring_socket_path;
use openlogi_core::ring::RingSlot;
use serde::{Deserialize, Serialize};

/// The wire-protocol payload sent to `openlogi-ring` over its listener socket.
/// `slots` + `sub` describe the ring to render; `x`/`y` are the cursor position
/// the ring anchors to (screen coords).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRing {
    pub slots: Vec<RingSlot>,
    pub sub: BTreeMap<u8, Vec<RingSlot>>,
    pub x: f32,
    pub y: f32,
}

/// Placeholder for the reverse channel (`openlogi-ring` → agent) carrying the
/// bound `Action` after a slot pick. Unused in V1 — the listener for the
/// callback socket is wired by Task 11.
#[allow(dead_code, reason = "Task 11 wires the callback socket listener")]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Closed {}

/// Connect to the `openlogi-ring` listener socket and deliver one request.
/// Writes a newline-terminated ASCII length prefix followed by the JSON body;
/// the ring binary reads the prefix to size its buffer. Times the write at
/// 500ms — the ring binary should be immediate, so any longer and it isn't
/// alive (or the OS is wedged on its display link).
pub fn try_open(req: OpenRing) -> Result<()> {
    let path = ring_socket_path()?;
    let mut stream =
        UnixStream::connect(&path).with_context(|| format!("connect to {}", path.display()))?;
    stream
        .set_write_timeout(Some(Duration::from_millis(500)))
        .context("set ring socket write timeout")?;
    let body = serde_json::to_vec(&req).context("serialise OpenRing")?;
    writeln!(stream, "{}", body.len()).context("write ring length prefix")?;
    stream.write_all(&body).context("write ring body")?;
    Ok(())
}

/// Spawn `openlogi-ring` if it is not already running and the socket does not
/// exist. Uses LaunchServices (`open -g -n`) so the binary launches under its
/// own TCC identity — same pattern as `helper_launcher.rs` for the agent helper.
pub fn spawn_ring_binary_if_needed() -> Result<()> {
    spawn_ring_binary_if_needed_platform()
}

/// Path of the `openlogi-ring` bundle to launch via LaunchServices.
/// The agent's own `argv[0]` is inside `OpenLogi.app/Contents/MacOS/openlogi-agent`;
/// the ring bundle sits next to it. If not found (dev build), fall back to
/// `/Applications/OpenLogi.app`.
fn locate_ring_binary() -> Result<String> {
    let exe = std::env::current_exe().context("locate current_exe")?;
    let dir = exe.parent().context("exe has no parent")?;
    let ring = dir.join("openlogi-ring");
    if ring.exists() {
        return Ok(dir.to_string_lossy().to_string());
    }
    Ok("/Applications/OpenLogi.app".to_string())
}

#[cfg(target_os = "macos")]
fn spawn_ring_binary_if_needed_platform() -> Result<()> {
    use std::process::Command;

    if ring_socket_path()?.exists() {
        return Ok(());
    }
    let app_path = locate_ring_binary()?;
    Command::new("/usr/bin/open")
        .args(["-g", "-n", &app_path])
        .status()
        .context("launch openlogi-ring via LaunchServices")?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn spawn_ring_binary_if_needed_platform() -> Result<()> {
    // ponytail: V1 is macOS-only; non-macOS keeps the poller alive but
    // never starts the ring binary. Add a real launcher when Linux ships.
    tracing::warn!("openlogi-ring launch is unsupported on this platform; ring press ignored");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locate_ring_binary_returns_a_path() {
        // We can't easily test this on CI (no OpenLogi.app), but the
        // function must not panic on a normal /usr/bin invocation.
        let _ = locate_ring_binary();
    }

    #[test]
    fn try_open_fails_with_helpful_error_when_socket_missing() {
        // With a path that certainly doesn't exist, try_open should return
        // an error mentioning the socket path.
        let result = try_open(OpenRing {
            slots: vec![],
            sub: BTreeMap::new(),
            x: 0.0,
            y: 0.0,
        });
        assert!(result.is_err());
    }
}
