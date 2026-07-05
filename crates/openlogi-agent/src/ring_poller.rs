//! Drains `RingReceiver` and forwards each request to the `openlogi-ring`
//! binary over its Unix-domain socket. If the binary isn't running, spawns
//! it via LaunchServices (handled by `ring_client::try_open`'s retry loop).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use openlogi_agent_core::RingReceiver;
use openlogi_agent_core::orchestrator::Orchestrator;
use openlogi_core::ring::OpenRing;
use tokio::sync::Mutex;
use tokio::time::sleep;
use tracing::{debug, error, info, warn};

use crate::ring_client::{spawn_ring_binary_if_needed, try_open, try_send_close};

pub fn spawn(mut rx: RingReceiver, orchestrator: Arc<Mutex<Orchestrator>>, ring_open: Arc<AtomicBool>) {
    tokio::spawn(async move {
        loop {
            let req = match rx.recv().await {
                Some(r) => r,
                None => {
                    debug!("ring channel closed — poller exiting");
                    return;
                }
            };
            match req {
                openlogi_agent_core::RingRequest::Open { device_key, x, y, .. } => {
                    let ring = {
                        let orch = orchestrator.lock().await;
                        match orch.action_rings_for(&device_key) {
                            Some(r) => r.clone(),
                            None => {
                                warn!(%device_key, "ring requested but device has no ring configured");
                                ring_open.store(false, Ordering::Release);
                                continue;
                            }
                        }
                    };
                    if ring.slots.is_empty() {
                        debug!(%device_key, "ring has zero slots — skipping");
                        ring_open.store(false, Ordering::Release);
                        continue;
                    }
                    let open_req = OpenRing {
                        slots: ring.slots,
                        sub: ring.sub,
                        x,
                        y,
                    };
                    let mut ok = false;
                    for attempt in 0..3u8 {
                        match try_open(open_req.clone()) {
                            Ok(()) => {
                                info!(%device_key, x, y, "ring opened");
                                ok = true;
                                break;
                            }
                            Err(e) => {
                                if attempt == 0
                                    && let Err(e) = spawn_ring_binary_if_needed()
                                {
                                    error!(error = %e, "could not spawn openlogi-ring");
                                }
                                warn!(attempt, error = %e, "ring open failed; retrying");
                                sleep(Duration::from_millis(200 * u64::from(attempt + 1))).await;
                            }
                        }
                    }
                    if !ok {
                        // All retries failed — clear the flag so the next
                        // press tries fresh.
                        ring_open.store(false, Ordering::Release);
                    }
                }
                openlogi_agent_core::RingRequest::Close => {
                    info!("ring close requested");
                    // The ring binary listens on the socket; just send a
                    // length-prefixed JSON close.
                    try_send_close();
                    // 5-second safety: if the binary died before acking, the
                    // hook's `swap(true)` next time will still send Close —
                    // that's the desired double-press behaviour. We also
                    // clear the flag here so a future watch-dog reset isn't
                    // needed unless the binary truly never responds.
                    let ring_open = ring_open.clone();
                    tokio::spawn(async move {
                        sleep(Duration::from_secs(5)).await;
                        ring_open.store(false, Ordering::Release);
                    });
                }
            }
        }
    });
}