//! Slot layout math for the 8-slot ring.

use crate::window::{CENTER_BUTTON_RADIUS, RING_SIZE};

/// Distance from the ring centre to each slot's centre.
pub const SLOT_RING_RADIUS: f64 = 100.0;
/// Diameter of each slot circle.
pub const SLOT_DIAMETER: f64 = 56.0;
/// Number of slots around the ring.
pub const SLOT_COUNT: usize = 8;

/// View-local positions of the 8 slot centres. 0 = north, clockwise.
/// Coordinates assume y-down (NSView default).
pub fn slot_centers() -> [(f64, f64); SLOT_COUNT] {
    let mut out = [(0.0, 0.0); SLOT_COUNT];
    for (i, item) in out.iter_mut().enumerate() {
        let theta = (i as f64) * std::f64::consts::FRAC_PI_4;
        let dx = SLOT_RING_RADIUS * theta.sin();
        let dy = -SLOT_RING_RADIUS * theta.cos();
        item.0 = RING_SIZE / 2.0 + dx;
        item.1 = RING_SIZE / 2.0 + dy;
    }
    out
}

/// Map view-local `(x, y)` to a slot index. `None` if the point is in the
/// centre dead-zone or outside the slot annulus.
pub fn slot_at(x: f64, y: f64) -> Option<usize> {
    let cx = RING_SIZE / 2.0;
    let cy = RING_SIZE / 2.0;
    let dx = x - cx;
    let dy = y - cy;
    let d2 = dx * dx + dy * dy;
    if d2 <= CENTER_BUTTON_RADIUS * CENTER_BUTTON_RADIUS {
        return None;
    }
    let dist = d2.sqrt();
    let min = SLOT_RING_RADIUS - SLOT_DIAMETER / 2.0;
    let max = SLOT_RING_RADIUS + SLOT_DIAMETER / 2.0;
    if !(min..=max).contains(&dist) {
        return None;
    }
    // atan2(dx, -dy): clockwise from north. -dy flips y axis (y-down view).
    let theta = dx.atan2(-dy).to_degrees().rem_euclid(360.0);
    let idx = ((theta + 22.5) / 45.0) as usize;
    Some(idx.min(SLOT_COUNT - 1))
}