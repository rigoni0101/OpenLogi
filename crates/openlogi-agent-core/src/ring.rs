use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq)]
pub enum RingRequest {
    /// Show the ring at `(x, y)`.
    Open {
        device_key: String,
        ring_id: String,
        x: f32,
        y: f32,
    },
    /// A second press of the trigger while a ring is already on screen —
    /// the ring binary should close its window.
    Close,
}

/// Sender half. Cheap to clone. The hook callback calls `send` (sync,
/// non-blocking on an unbounded channel — never returns `Full`, only
/// `Closed` when the receiver has dropped) so the CGEventTap callback stays
/// lock-light.
pub type RingChannel = mpsc::UnboundedSender<RingRequest>;
/// Receiver half. Owned by the poller in Task 7.
pub type RingReceiver = mpsc::UnboundedReceiver<RingRequest>;

pub fn channel() -> (RingChannel, RingReceiver) {
    mpsc::unbounded_channel()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_request_carries_device_key_and_cursor() {
        let (tx, mut rx) = channel();
        tx.send(RingRequest::Open {
            device_key: "2b042".into(),
            ring_id: "primary".into(),
            x: 100.0,
            y: 200.0,
        })
        .expect("send");
        let got = rx.try_recv().expect("recv");
        match got {
            RingRequest::Open { device_key, ring_id, x, y } => {
                assert_eq!(device_key, "2b042");
                assert_eq!(ring_id, "primary");
                assert_eq!(x, 100.0);
                assert_eq!(y, 200.0);
            }
            _ => panic!("expected Open"),
        }
    }

    #[test]
    fn close_request_carries_no_payload() {
        let (tx, mut rx) = channel();
        tx.send(RingRequest::Close).expect("send");
        let got = rx.try_recv().expect("recv");
        assert_eq!(got, RingRequest::Close);
    }

    #[test]
    fn hook_callback_path_does_not_block_when_receiver_drops() {
        let (tx, rx) = channel();
        drop(rx);
        let r = tx.send(RingRequest::Open {
            device_key: "k".into(),
            ring_id: "primary".into(),
            x: 0.0,
            y: 0.0,
        });
        assert!(r.is_err(), "send must error when receiver dropped");
    }
}