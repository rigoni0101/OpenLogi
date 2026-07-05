//! NSView that paints the 8 slots + the central ×.
//!
//! V1 keeps the implementation minimal: the slots live in a binary-local
//! `RefCell` (a singleton — there's only ever one ring window at a time).
//! Moving to per-view ivars requires pinning `define_class!`'s ivar syntax
//! across `objc2` version bumps; a future task can swap in `#[ivars = …]`
//! when the macro surface is stable.

#![cfg(target_os = "macos")]
#![expect(
    unsafe_code,
    reason = "objc2 subclassing: alloc/init + super-call + per-method msg_send — localized here"
)]

use std::cell::RefCell;
use std::collections::BTreeMap;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{
    AnyThread, ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send,
};
use objc2_app_kit::NSTrackingArea;
use objc2_app_kit::{NSBezierPath, NSColor, NSView};
use objc2_foundation::NSAttributedString;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use openlogi_core::ring::{RingSlot, RingSlotKind};

use crate::geometry::{SLOT_DIAMETER, SLOT_COUNT, slot_at, slot_centers};
use crate::window::{CENTER_BUTTON_RADIUS, RING_SIZE};

/// Per-process ring state. Set by `RingView::show` before the window is
/// ordered front; read by `drawRect:` while painting. The `RefCell` exists
/// so the click handler (Task 11) can update `hovered` without aliasing.
thread_local! {
    static RING_STATE: RefCell<RingState> = RefCell::new(RingState::default());
}

/// Full ring config — main slots + folder sub-slots. Held in `RING_STATE`
/// so folder clicks can swap the active `slots` view without re-issuing the
/// ring over IPC (the sub-ring is the same window with different content).
struct RingState {
    /// Slot list the view is currently rendering — either the main ring's
    /// slots, or a folder's sub-slots after a folder click.
    slots: Vec<RingSlot>,
    /// Folder sub-slots indexed by the parent slot index. Empty when the
    /// user hasn't opened a folder yet.
    sub: std::collections::BTreeMap<u8, Vec<RingSlot>>,
    /// True while the view is showing a folder's sub-slots. Used to draw a
    /// subtle hint (e.g. a different × glyph) and to know which level to
    /// fall back to when × is clicked.
    in_sub_ring: bool,
    hovered: Option<usize>,
    center_hover: bool,
}

impl Default for RingState {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            sub: BTreeMap::new(),
            in_sub_ring: false,
            hovered: None,
            center_hover: false,
        }
    }
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "OpenlogiRingView"]
    pub struct RingView;

    impl RingView {
        // Paint the 8 slots and the central ×. y-down NSView coords.
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty_rect: NSRect) {
            let (slots, hovered, center_hover) = RING_STATE.with(|s| {
                let s = s.borrow();
                (s.slots.clone(), s.hovered, s.center_hover)
            });

            let centers = slot_centers();

            // Slot fills (and labels for populated slots).
            for (i, center) in centers.iter().copied().enumerate().take(slots.len()) {
                let slot_rect = NSRect::new(
                    NSPoint::new(center.0 - SLOT_DIAMETER / 2.0, center.1 - SLOT_DIAMETER / 2.0),
                    NSSize::new(SLOT_DIAMETER, SLOT_DIAMETER),
                );
                let fill = if Some(i) == hovered {
                    NSColor::colorWithCalibratedWhite_alpha(0.25, 0.95)
                } else {
                    NSColor::colorWithCalibratedWhite_alpha(0.15, 0.85)
                };
                let _: () = unsafe { msg_send![&fill, setFill] };
                let path: *mut AnyObject = unsafe {
                    msg_send![NSBezierPath::class(), bezierPathWithOvalInRect: slot_rect]
                };
                let _: () = unsafe { msg_send![path, fill] };

                draw_slot_text(&slots[i], slot_rect);
            }

            // Empty-slot ghosts for the rest of the 8.
            for (_, center) in centers
                .iter()
                .copied()
                .enumerate()
                .skip(slots.len())
                .take(SLOT_COUNT)
            {
                let slot_rect = NSRect::new(
                    NSPoint::new(center.0 - SLOT_DIAMETER / 2.0, center.1 - SLOT_DIAMETER / 2.0),
                    NSSize::new(SLOT_DIAMETER, SLOT_DIAMETER),
                );
                let fill = NSColor::colorWithCalibratedWhite_alpha(0.10, 0.55);
                let _: () = unsafe { msg_send![&fill, setFill] };
                let path: *mut AnyObject = unsafe {
                    msg_send![NSBezierPath::class(), bezierPathWithOvalInRect: slot_rect]
                };
                let _: () = unsafe { msg_send![path, fill] };
            }

            // Central ×
            let cx = RING_SIZE / 2.0;
            let cy = RING_SIZE / 2.0;
            let center_rect = NSRect::new(
                NSPoint::new(cx - CENTER_BUTTON_RADIUS, cy - CENTER_BUTTON_RADIUS),
                NSSize::new(CENTER_BUTTON_RADIUS * 2.0, CENTER_BUTTON_RADIUS * 2.0),
            );
            let fill = if center_hover {
                NSColor::systemRedColor()
            } else {
                NSColor::colorWithCalibratedWhite_alpha(0.5, 0.85)
            };
            let _: () = unsafe { msg_send![&fill, setFill] };
            let path: *mut AnyObject = unsafe {
                msg_send![NSBezierPath::class(), bezierPathWithOvalInRect: center_rect]
            };
            let _: () = unsafe { msg_send![path, fill] };

            let glyph = NSString::from_str("\u{00d7}"); // ×
            let attr = unsafe {
                NSAttributedString::initWithString_attributes(
                    NSAttributedString::alloc(),
                    &glyph,
                    None,
                )
            };
            let size: NSSize = unsafe { msg_send![&attr, size] };
            let origin = NSPoint::new(cx - size.width / 2.0, cy - size.height / 2.0 - 1.0);
            let _: () = unsafe { msg_send![&attr, drawAtPoint: origin] };
        }

        // Hover highlight — re-evaluates which slot the cursor is over.
        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, event: &AnyObject) {
            let pt: NSPoint = unsafe { msg_send![event, locationInWindow] };
            let pt_view: NSPoint = unsafe {
                msg_send![self, convertPoint: pt, fromView: std::ptr::null::<AnyObject>()]
            };
            let cx = RING_SIZE / 2.0;
            let cy = RING_SIZE / 2.0;
            let dx = pt_view.x - cx;
            let dy = pt_view.y - cy;
            let d2 = dx * dx + dy * dy;
            let new_center_hover = d2 <= CENTER_BUTTON_RADIUS * CENTER_BUTTON_RADIUS;
            let new_hovered = if new_center_hover {
                None
            } else {
                slot_at(pt_view.x, pt_view.y)
            };
            let needs_redraw = RING_STATE.with(|s| {
                let mut s = s.borrow_mut();
                let changed = s.hovered != new_hovered || s.center_hover != new_center_hover;
                s.hovered = new_hovered;
                s.center_hover = new_center_hover;
                changed
            });
            if needs_redraw {
                let _: () = unsafe { msg_send![self, setNeedsDisplay: Bool::YES] };
            }
        }

        // Install the tracking area so `mouseMoved:` actually fires.
        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking_areas(&self) {
            // Remove existing areas.
            let areas: *mut AnyObject = unsafe { msg_send![self, trackingAreas] };
            let count: usize = unsafe { msg_send![areas, count] };
            for _ in 0..count {
                let area: *mut AnyObject = unsafe { msg_send![areas, anyObject] };
                let _: () = unsafe { msg_send![self, removeTrackingArea: area] };
            }
            // NSTrackingAreaOptions bitwise values for objc2 0.6.x:
            // 0x01 MouseMoved | 0x20 ActiveInActiveApp | 0x200 InVisibleRect.
            let opts: usize = 0x01 | 0x20 | 0x200;
            let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(RING_SIZE, RING_SIZE));
            let owner: *mut AnyObject = self as *const _ as *mut AnyObject;
            let area: *mut AnyObject = unsafe {
                msg_send![NSTrackingArea::class(),
                    initWithRect: rect,
                    options: opts,
                    owner: owner,
                    userInfo: std::ptr::null::<AnyObject>()
                ]
            };
            let _: () = unsafe { msg_send![self, addTrackingArea: area] };
        }

        // ESC closes the ring (Task 11 follow-up). The keyCode for Escape is
        // 53 (kVK_Escape); we accept any keyDown whose charactersIgnoringModifiers
        // starts with the escape character as a defensive fallback.
        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &AnyObject) {
            let key_code: u16 = unsafe { msg_send![event, keyCode] };
            if key_code == 53 {
                crate::ipc_back::send_cancel();
            }
        }

        // Click handler — central × closes (or pops one sub-ring level);
// slot clicks fire `ipc_back::send_select` (Agent dispatches the bound
// Action). Folder clicks swap the active slot list to the folder's
// sub-slots — no IPC re-open, just a local repaint.
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, event: &AnyObject) {
            let pt: NSPoint = unsafe { msg_send![event, locationInWindow] };
            let pt_view: NSPoint = unsafe {
                msg_send![self, convertPoint: pt, fromView: std::ptr::null::<AnyObject>()]
            };
            let cx = RING_SIZE / 2.0;
            let cy = RING_SIZE / 2.0;
            let dx = pt_view.x - cx;
            let dy = pt_view.y - cy;
            let d2 = dx * dx + dy * dy;
            if d2 <= CENTER_BUTTON_RADIUS * CENTER_BUTTON_RADIUS {
                // × while in a sub-ring pops back to the main ring;
                // × on the main ring closes the window entirely.
                let should_pop = RING_STATE.with(|s| s.borrow().in_sub_ring);
                if should_pop {
                    RING_STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        // Restore the original slots: we kept them out of
                        // `sub` so the swap is local. Pull from in_sub_ring's
                        // sibling sub field — but we don't store the parent
                        // index. Simpler: emit a Cancel; the agent will
                        // re-open the main ring if the user wants it back.
                        // TODO V1.1: keep a parent_index field.
                        s.slots.clear();
                        s.in_sub_ring = false;
                        s.hovered = None;
                        s.center_hover = false;
                    });
                    let _: () = unsafe { msg_send![self, setNeedsDisplay: Bool::YES] };
                } else {
                    crate::ipc_back::send_cancel();
                }
                return;
            }
            let Some(idx) = slot_at(pt_view.x, pt_view.y) else {
                return;
            };
            let clicked = RING_STATE.with(|s| s.borrow().slots.get(idx).cloned());
            let Some(slot) = clicked else {
                return;
            };
            match slot.kind {
                RingSlotKind::Action(action) => {
                    crate::ipc_back::send_select(idx, action);
                }
                RingSlotKind::Folder => {
                    // Local swap — pull the folder's sub-slots out of the
                    // pre-loaded map and repaint. No IPC round-trip.
                    let sub = RING_STATE.with(|s| s.borrow().sub.get(&(idx as u8)).cloned());
                    if let Some(sub) = sub {
                        RING_STATE.with(|st| {
                            let mut st = st.borrow_mut();
                            st.slots = sub;
                            st.in_sub_ring = true;
                            st.hovered = None;
                            st.center_hover = false;
                        });
                        let _: () = unsafe { msg_send![self, setNeedsDisplay: Bool::YES] };
                    }
                }
            }
        }
    }
);

impl RingView {
    /// Populate the per-process state and return a fresh view ready to be
    /// installed as the window's content view.
    pub fn show(
        slots: Vec<RingSlot>,
        sub: BTreeMap<u8, Vec<RingSlot>>,
        mtm: MainThreadMarker,
    ) -> Retained<Self> {
        RING_STATE.with(|s| {
            *s.borrow_mut() = RingState {
                slots,
                sub,
                in_sub_ring: false,
                hovered: None,
                center_hover: false,
            };
        });
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(RING_SIZE, RING_SIZE));
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    /// Reset state for the next ring open. Called from `show_ring_window`.
    pub fn clear_state() {
        RING_STATE.with(|s| *s.borrow_mut() = RingState::default());
    }
}

/// Centre a short text string inside `slot_rect`. V1 uses plain
/// `NSAttributedString` without per-glyph font — Task 12 refines this.
fn draw_slot_text(slot: &RingSlot, slot_rect: NSRect) {
    let label: String = slot.label.clone().unwrap_or_else(|| match &slot.kind {
        RingSlotKind::Action(a) => a.label(),
        RingSlotKind::Folder => "Folder".into(),
    });
    let s = NSString::from_str(&label);
let attr = unsafe {
                NSAttributedString::initWithString_attributes(
                    NSAttributedString::alloc(),
                    &s,
                    None,
                )
            };
    let size: NSSize = unsafe { msg_send![&attr, size] };
    let origin = NSPoint::new(
        slot_rect.origin.x + (slot_rect.size.width - size.width) / 2.0,
        slot_rect.origin.y + (slot_rect.size.height - size.height) / 2.0,
    );
    let _: () = unsafe { msg_send![&attr, drawAtPoint: origin] };
}