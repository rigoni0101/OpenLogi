//! Listen on `openlogi-ring-callback.sock` for `RingToAgent` messages
//! from the `openlogi-ring` binary. Each `Selected` carries the bound
//! `Action`; we dispatch via `openlogi_inject::execute`.

#![cfg(unix)]

use std::io::{BufRead, Read};
use std::os::unix::net::UnixListener;

use anyhow::{Context, Result};
use openlogi_core::binding::Action;
use openlogi_core::paths::ring_callback_socket_path;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RingToAgent {
    Selected { index: u8, action: Action },
    Closed,
}

pub fn spawn() -> Result<()> {
    let path = ring_callback_socket_path().context("ring callback socket path")?;
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).ok();
    }
    if path.exists() {
        std::fs::remove_file(&path).ok();
    }
    let listener = UnixListener::bind(&path)
        .with_context(|| format!("bind {}", path.display()))?;
    info!(path = %path.display(), "ring callback listener up");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            std::thread::spawn(move || {
                if let Err(e) = handle(stream) {
                    warn!(error = %e, "ring callback handle failed");
                }
            });
        }
    });
    Ok(())
}

fn handle(stream: std::os::unix::net::UnixStream) -> Result<()> {
    let mut reader = std::io::BufReader::new(stream.try_clone()?);
    let mut len_line = String::new();
    reader.read_line(&mut len_line)?;
    let len: usize = len_line.trim().parse().context("invalid length prefix")?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let msg: RingToAgent = serde_json::from_slice(&body)?;
    match msg {
        RingToAgent::Selected { index, action } => {
            info!(index, action = %action.label(), "ring slot selected → executing");
            openlogi_inject::execute(&action);
        }
        RingToAgent::Closed => {
            info!("ring closed");
        }
    }
    Ok(())
}