//! `openlogi-ring` — the Actions Ring overlay window. Listens on the
//! `openlogi-ring.sock` Unix-domain socket for `OpenRing` requests from the
//! agent and (in Task 9+) opens a borderless always-on-top NSWindow at the
//! cursor.

#[cfg(unix)]
use std::io::{BufRead, Read, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};

#[cfg(unix)]
use anyhow::Context;
use anyhow::Result;
#[cfg(unix)]
use openlogi_core::paths::ring_socket_path;
#[cfg(unix)]
use openlogi_core::ring::OpenRing;
#[cfg(unix)]
use tracing::{info, warn};

#[cfg(target_os = "macos")]
mod geometry;
#[cfg(target_os = "macos")]
mod ipc_back;
#[cfg(target_os = "macos")]
mod view;
#[cfg(target_os = "macos")]
mod window;

fn main() -> Result<()> {
    init_tracing();
    #[cfg(unix)]
    {
        let path = ring_socket_path()?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        if path.exists() {
            std::fs::remove_file(&path).ok();
        }
        let listener = UnixListener::bind(&path)
            .with_context(|| format!("bind {}", path.display()))?;
        info!(path = %path.display(), "openlogi-ring listening");

        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    std::thread::spawn(move || {
                        if let Err(e) = handle_connection(stream) {
                            warn!(error = %e, "ring connection failed");
                        }
                    });
                }
                Err(e) => warn!(error = %e, "accept failed"),
            }
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        anyhow::bail!("openlogi-ring requires Unix in V1 (Windows port is post-V1)")
    }
}

/// Tagged command parsed off the agent → ring socket. Mirrors
/// `openlogi-agent/src/ring_client::RingCommand`.
#[cfg(unix)]
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum RingCommand {
    Open(OpenRing),
    /// Re-press of the trigger. V1 acknowledges but does not actively close
    /// the existing window — the 1-second sleep on the Open path drops the
    /// window before the next press lands. This message is logged + acked so
    /// the agent's `ring_open` flag clears correctly via the 5-second
    /// watchdog in the poller.
    Close,
}

#[cfg(unix)]
fn handle_connection(mut stream: UnixStream) -> Result<()> {
    let mut reader = std::io::BufReader::new(stream.try_clone()?);
    let mut len_line = String::new();
    reader.read_line(&mut len_line)?;
    let len: usize = len_line.trim().parse().context("invalid length prefix")?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let cmd: RingCommand = serde_json::from_slice(&body)?;
    match cmd {
        RingCommand::Open(open) => {
            info!(slots = open.slots.len(), x = open.x, y = open.y, "ring open requested");
            #[cfg(target_os = "macos")]
            {
                let x = open.x as f64;
                let y = open.y as f64;
                let _window = window::show_ring_window(open, x, y)
                    .context("show ring window")?;
                // Brief sleep so the window has time to draw before we drop it.
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = open;
            }
        }
        RingCommand::Close => {
            // ponytail: V1 closes by window drop on the Open path's 1s
            // sleep — re-pressing therefore opens a fresh ring rather than
            // dismissing the current one. The flag toggling on the agent
            // side is correct; the visual close-while-open lands when the
            // ring binary adopts a real NSApp.run() loop in a follow-up.
            info!("ring close requested — V1 no-op (ring window self-drops after Open's 1s sleep)");
        }
    }
    writeln!(stream, "ok")?;
    Ok(())
}

fn init_tracing() {
    use tracing_subscriber::EnvFilter;
    let _ = tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            EnvFilter::try_from_env("OPENLOGI_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .try_init();
}
