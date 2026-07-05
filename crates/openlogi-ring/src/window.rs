//! Build the borderless NSWindow that hosts the ring, with edge clamping
//! so the 320×320 window never spills past the screen the cursor is on.

#![cfg(target_os = "macos")]

use anyhow::{Context, Result};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSScreen, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use openlogi_core::ring::OpenRing;

use crate::view::RingView;

/// Side length of the ring window in points (square).
pub const RING_SIZE: f64 = 320.0;
/// Half-side — used by both the edge-clamp math and the slot layout.
pub const HALF: f64 = RING_SIZE / 2.0;
/// Radius of the central "×" cancel button.
pub const CENTER_BUTTON_RADIUS: f64 = 18.0;

/// Show the ring window centred at `(x, y)`, clamped to the cursor's screen,
/// with `slots` painted by an `RingView` content view. Returns the window
/// (caller drops it to close).
pub fn show_ring_window(
    open: OpenRing,
    x: f64,
    y: f64,
) -> Result<Retained<NSWindow>> {
    let mtm = MainThreadMarker::new().context("ring window must be created on the main thread")?;
    let screen = NSScreen::screens(mtm)
        .into_iter()
        .find(|s| {
            let f = s.frame();
            f.origin.x <= x && x <= f.origin.x + f.size.width
                && f.origin.y <= y && y <= f.origin.y + f.size.height
        })
        .or_else(|| NSScreen::mainScreen(mtm))
        .context("no screen found for cursor")?;
    let frame = screen.frame();

    let origin = clamp_to_screen(x, y, frame);
    let rect = NSRect::new(origin, NSSize::new(RING_SIZE, RING_SIZE));

    #[expect(unsafe_code, reason = "NSWindow's init is the documented entry point")]
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };

    // NSStatusWindowLevel = 5, NSPopUpMenuWindowLevel = 101 — we sit
    // just above pop-up menus so the ring can cover the dock and menu bar.
    window.setLevel(102);
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    window.setIgnoresMouseEvents(false);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary,
    );

    // Install the ring's content view (Task 10).
    RingView::clear_state();
    let view = RingView::show(open.slots, open.sub, mtm);
    window.setContentView(Some(&view));
    window.setInitialFirstResponder(Some(&view));

    window.orderFrontRegardless();

    Ok(window)
}

/// Shift the desired centre so the entire RING_SIZE square fits inside
/// the screen frame. The size stays fixed; the cursor may end up slightly
/// off-centre inside the ring when near an edge.
fn clamp_to_screen(x: f64, y: f64, frame: NSRect) -> NSPoint {
    let cx = x.clamp(frame.origin.x + HALF, frame.origin.x + frame.size.width - HALF);
    let cy = y.clamp(frame.origin.y + HALF, frame.origin.y + frame.size.height - HALF);
    NSPoint::new(cx - HALF, cy - HALF)
}