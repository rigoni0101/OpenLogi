//! Drains `RingReceiver` and forwards each request to the `openlogi-ring`
//! binary over its Unix-domain socket. If the binary isn't running, spawns
//! it via LaunchServices (handled by `ring_client::try_open`'s retry loop).

use std::sync::Arc;
use std::time::Duration;

use openlogi_agent_core::RingReceiver;
use openlogi_agent_core::orchestrator::Orchestrator;
use tokio::sync::Mutex;
use tokio::time::sleep;
use tracing::{debug, error, info, warn};

use crate::ring_client::{spawn_ring_binary_if_needed, try_open};
use openlogi_core::ring::OpenRing;

pub fn spawn(mut rx: RingReceiver, orchestrator: Arc<Mutex<Orchestrator>>) {
    tokio::spawn(async move {
        loop {
            let req = match rx.recv().await {
                Some(r) => r,
                None => {
                    debug!("ring channel closed — poller exiting");
                    return;
                }
            };
            // Snapshot the ring under the orchestrator lock; release before
            // any blocking socket write.
            let ring = {
                let orch = orchestrator.lock().await;
                match orch.action_rings_for(&req.device_key) {
                    Some(r) => r.clone(),
                    None => {
                        warn!(device_key = %req.device_key, "ring requested but device has no ring configured");
                        continue;
                    }
                }
            };
            if ring.slots.is_empty() {
                debug!(device_key = %req.device_key, "ring has zero slots — skipping");
                continue;
            }
            let open_req = OpenRing {
                slots: ring.slots.clone(),
                sub: ring.sub.clone(),
                x: req.x,
                y: req.y,
            };
            for attempt in 0..3u8 {
                match try_open(open_req.clone()) {
                    Ok(()) => {
                        info!(device_key = %req.device_key, x = req.x, y = req.y, "ring opened");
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
        }
    });
}
