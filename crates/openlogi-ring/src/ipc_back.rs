//! IPC back-channel: send `RingSelect` and `Closed` to the agent over a
//! short-lived Unix-domain socket connection. The agent listens on
//! `openlogi-ring-callback.sock` (see `crate::ring_callback::spawn`).

#![cfg(target_os = "macos")]

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use openlogi_core::binding::Action;
use openlogi_core::paths::ring_callback_socket_path;
use openlogi_core::ring::{RingSlot, RingSlotKind};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RingToAgent {
    Selected { index: u8, action: Action },
    Closed,
}

pub fn send(message: RingToAgent) {
    let path = match ring_callback_socket_path() {
        Ok(p) => p,
        Err(e) => {
            tracing::debug!(error = %e, "no callback socket path; dropping ring reply");
            return;
        }
    };
    let stream = match UnixStream::connect(&path) {
        Ok(s) => s,
        Err(e) => {
            tracing::debug!(path = %path.display(), error = %e, "no callback listener; dropping");
            return;
        }
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let body = match serde_json::to_vec(&message) {
        Ok(b) => b,
        Err(_) => return,
    };
    let mut stream = stream;
    let _ = writeln!(stream, "{}", body.len());
    let _ = stream.write_all(&body);
}

pub fn send_select(index: usize, slot: RingSlot) {
    if let RingSlotKind::Action(action) = slot.kind {
        send(RingToAgent::Selected { index: index as u8, action });
    }
    // Folder clicks are routed by Task 11; V1 here only handles actions.
}

pub fn send_cancel() {
    send(RingToAgent::Closed);
}