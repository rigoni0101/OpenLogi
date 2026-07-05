use tokio::sync::mpsc;

#[derive(Debug, Clone, PartialEq)]
pub struct RingRequest {
    pub device_key: String,
    pub ring_id: String,
    pub x: f32,
    pub y: f32,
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
    fn request_roundtrips_through_channel() {
        let (tx, mut rx) = channel();
        tx.send(RingRequest {
            device_key: "2b042".into(),
            ring_id: "primary".into(),
            x: 100.0,
            y: 200.0,
        })
        .expect("send");
        let got = rx.try_recv().expect("recv");
        assert_eq!(got.device_key, "2b042");
        assert_eq!(got.ring_id, "primary");
        assert_eq!(got.x, 100.0);
    }

    #[test]
    fn hook_callback_path_does_not_block_when_receiver_drops() {
        let (tx, rx) = channel();
        drop(rx);
        let result = tx.send(RingRequest {
            device_key: "k".into(),
            ring_id: "primary".into(),
            x: 0.0,
            y: 0.0,
        });
        assert!(result.is_err(), "send must error when receiver dropped");
    }
}