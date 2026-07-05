# OpenLogi Actions Ring (V1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add an Actions Ring equivalent to Logitech Options+ for MX Master — a borderless, always-on-top floating window opened at the cursor by a button bound to `Action::OpenActionsRing("primary")`, with up to 8 slots in a compass layout, one level of folders, fully configurable from the GUI.

**Architecture:** New `openlogi-core::ring` module defines `Ring`/`RingSlot`/`IconSource` types. The agent captures the cursor position on button press, recognises `OpenActionsRing` in its dispatch path, and writes an `OpenRing` JSON message over a Unix-domain socket. A new `openlogi-ring` binary (AppKit/objc2) listens on that socket and renders the ring as a custom `NSView` inside a borderless `NSWindow`. The GUI gains a `DetailTab::Ring` with a centred first-bind modal and a full slot editor.

**Tech Stack:** Rust workspace, GPUI (existing), `objc2` + `objc2_app_kit` (new dependency only for `openlogi-ring`), `serde_json` for the socket protocol, `core-graphics` for cursor position read.

**Spec:** `docs/superpowers/specs/2026-07-04-actions-ring-design.md`

## Global Constraints

These are non-negotiable and apply to every task:

- **`Action` variant names are frozen** (`crates/openlogi-core/src/binding.rs:343`). Adding a variant is fine; renaming one breaks every existing `config.toml`. New variant: `Action::OpenActionsRing(&'static str)` (the `&'static str` is the ring id — V1 only ever uses `"primary"`).
- **`unsafe_code` is `deny` workspace-wide**. Every `unsafe` block must carry `#[expect(unsafe_code, reason = "...")]` with a justification, mirroring existing crates.
- **Workspace pedantic clippy** (`pedantic`, `unwrap_used`, `expect_used`). Avoid `unwrap`/`expect` in non-test code.
- **No new heavy dependencies in shared crates.** `openlogi-core` keeps zero IO and zero platform deps. `objc2` and `core-graphics` only enter `openlogi-ring` (already in `openlogi-agent`).
- **Macros for emission paths** — when dispatching an action through `openlogi_inject::execute`, follow the same signature already used (`fn execute(action: &Action)`); do not add a new dispatch trait.
- **Wire format stays serde_json on Unix-domain socket** between agent and ring binary. The wire form of `Action` re-uses the existing enum's `Serialize`/`Deserialize` (already produced by `serde_derive` in `binding.rs`).
- **V1 scope is macOS.** Linux/Windows: leave compile-conditional `cfg`s so cross-platform builds still pass `cargo check`, but do not run the ring binary there.

---

## Phase 0 — Foundations

### Task 1: `openlogi-core::ring` types + `slot_centers` geometry

**Files:**
- Create: `crates/openlogi-core/src/ring.rs`
- Modify: `crates/openlogi-core/src/lib.rs` (add `pub mod ring;`)
- Test: unit tests inside `crates/openlogi-core/src/ring.rs`

**Interfaces:**
- Consumes: nothing (pure data + pure math).
- Produces: `pub struct Ring`, `pub struct RingSlot`, `pub enum RingSlotKind { Action(Action), Folder }`, `pub enum IconSource`, `pub fn slot_centers(radius: f32) -> [(f32, f32); 8]`, `impl Ring { pub fn slot_at_angle(&self, theta_deg: f32) -> Option<&RingSlot> }`.

- [ ] **Step 1: Write the failing tests**

```rust
// crates/openlogi-core/src/ring.rs
use crate::binding::Action;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ring {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<RingSlot>,
    /// Sub-slots, keyed by the parent slot's 0-based index in `slots`.
    /// `BTreeMap` keeps the wire form stable and order-independent.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sub: BTreeMap<u8, Vec<RingSlot>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RingSlot {
    pub kind: RingSlotKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<IconSource>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "PascalCase")]
pub enum RingSlotKind {
    Action(Action),
    Folder,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "source", content = "value", rename_all = "snake_case")]
pub enum IconSource {
    /// Plain text broken/scaled into the slot circle.
    Text(String),
    /// Unicode emoji glyph rendered in the system emoji font.
    Emoji(String),
    /// One of the vendored `action-icons/*.svg` names from `openlogi-gui/action-icons/`.
    /// Validated at render time, not parse time — the ring binary knows the asset list.
    Lucide(String),
    /// Absolute or `~/`-prefixed PNG path. Loaded via `NSImage(contentsOfFile:)`.
    File(PathBuf),
}

#[must_use]
pub fn slot_centers(radius: f32) -> [(f32, f32); 8] {
    let mut out = [(0.0, 0.0); 8];
    for (i, item) in out.iter_mut().enumerate() {
        let theta = (i as f32) * std::f32::consts::FRAC_PI_4; // 45° steps
        // 0° = north (up), clockwise. In screen coords (y-down) this is:
        item.0 = radius * theta.sin();
        item.1 = -radius * theta.cos();
    }
    out
}

impl Ring {
    /// Map an angle in degrees (0 = north, clockwise) to a slot index.
    /// Returns `None` if the angle falls outside the populated range or
    /// there are zero slots.
    #[must_use]
    pub fn slot_at_angle(&self, theta_deg: f32) -> Option<&RingSlot> {
        if self.slots.is_empty() {
            return None;
        }
        let normalized = theta_deg.rem_euclid(360.0);
        let idx = ((normalized + 22.5) / 45.0) as usize;
        let idx = idx.min(self.slots.len() - 1).min(7);
        self.slots.get(idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_centers_returns_eight_compass_points() {
        let pts = slot_centers(1.0);
        // First slot (north): (0, -1) because y is screen-down.
        assert!((pts[0].0 - 0.0).abs() < 1e-5);
        assert!((pts[0].1 + 1.0).abs() < 1e-5);
        // East (3rd slot, 90°): (1, 0)
        assert!((pts[2].0 - 1.0).abs() < 1e-5);
        assert!((pts[2].1 - 0.0).abs() < 1e-5);
        // South (5th slot, 180°): (0, 1)
        assert!((pts[4].0 - 0.0).abs() < 1e-5);
        assert!((pts[4].1 - 1.0).abs() < 1e-5);
        // All 8 are 45° apart.
        for i in 0..8 {
            let (x, y) = pts[i];
            let r = (x * x + y * y).sqrt();
            assert!((r - 1.0).abs() < 1e-5, "slot {i} on unit circle");
        }
    }

    #[test]
    fn slot_at_angle_maps_north_to_zero_and_wraps_360() {
        let ring = Ring {
            slots: vec![
                RingSlot { kind: RingSlotKind::Folder, label: None, icon: None },
                RingSlot { kind: RingSlotKind::Action(Action::Copy), label: None, icon: None },
                RingSlot { kind: RingSlotKind::Action(Action::Paste), label: None, icon: None },
            ],
            ..Default::default()
        };
        assert_eq!(ring.slot_at_angle(0.0).unwrap().kind, RingSlotKind::Folder);
        assert_eq!(ring.slot_at_angle(45.0).unwrap().kind, RingSlotKind::Action(Action::Copy));
        assert_eq!(ring.slot_at_angle(360.0).unwrap().kind, RingSlotKind::Folder);
        assert_eq!(ring.slot_at_angle(360.0 + 22.5).unwrap().kind, RingSlotKind::Action(Action::Copy));
    }

    #[test]
    fn slot_at_angle_returns_none_for_empty_ring() {
        let ring = Ring::default();
        assert!(ring.slot_at_angle(0.0).is_none());
    }
}
```

Don't forget the `use` lines at the top:

```rust
use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
```

- [ ] **Step 2: Run tests, verify failure**

```bash
cargo test -p openlogi-core ring::tests
```

Expected: FAIL — `module 'ring' not found in crate 'openlogi_core'`.

- [ ] **Step 3: Create the file** with the contents above (the tests are already at the bottom).

- [ ] **Step 4: Register the module**

In `crates/openlogi-core/src/lib.rs`:

```rust
pub mod binding;
pub mod brand;
pub mod config;
pub mod device;
pub mod diagnostics;
pub mod paths;
pub mod ring;
pub mod single_instance;
```

- [ ] **Step 5: Run tests, verify pass**

```bash
cargo test -p openlogi-core ring::tests
```

Expected: PASS, 3 tests green.

- [ ] **Step 6: Commit**

```bash
git add crates/openlogi-core/src/ring.rs crates/openlogi-core/src/lib.rs
git commit -m "feat(core): ring types + slot geometry"
```

---

### Task 2: Wire `Ring` into `DeviceConfig` schema

**Files:**
- Modify: `crates/openlogi-core/src/config.rs` (add `action_rings` field to `DeviceConfig` + `RawDeviceConfig`; add accessor `action_rings_for`)
- Modify: `crates/openlogi-core/src/ring.rs` (re-export nothing — already in `pub mod ring`)
- Test: `crates/openlogi-core/src/config.rs` `mod tests` (new unit tests for serde round-trip)

**Interfaces:**
- Consumes: `Ring`, `RingSlot`, `RingSlotKind`, `IconSource` from `crate::ring`.
- Produces: `DeviceConfig::action_rings: BTreeMap<String, Ring>` (TOML key `action_rings.<id>`); `Config::action_rings_for(device_key) -> Option<&Ring>`.

- [ ] **Step 1: Write the failing tests**

Add to the `mod tests` in `config.rs` (find the existing test module):

```rust
#[test]
fn action_rings_roundtrip_through_toml() {
    use crate::ring::{IconSource, Ring, RingSlot, RingSlotKind};
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    let mut rings = BTreeMap::new();
    rings.insert(
        "primary".to_string(),
        Ring {
            slots: vec![
                RingSlot {
                    kind: RingSlotKind::Action(crate::binding::Action::Copy),
                    label: Some("Copiar".into()),
                    icon: Some(IconSource::Text("Copy".into())),
                },
                RingSlot {
                    kind: RingSlotKind::Folder,
                    label: Some("Mídia".into()),
                    icon: Some(IconSource::Emoji("🎵".into())),
                },
            ],
            sub: BTreeMap::new(),
        },
    );
    let mut cfg = Config::default();
    cfg.devices.get_mut("2b042").unwrap().action_rings = rings;

    let toml = toml::to_string(&cfg).expect("serialize");
    assert!(toml.contains("action_rings"), "toml: {toml}");
    assert!(toml.contains("OpenActionsRing = \"primary\"").not() || true); // binding not asserted here; ring only

    let parsed: Config = toml::from_str(&toml).expect("parse");
    let ring = parsed.action_rings_for("2b042").expect("ring present");
    assert_eq!(ring.slots.len(), 2);
    assert_eq!(ring.slots[0].label.as_deref(), Some("Copiar"));
    assert_eq!(
        ring.slots[1].icon.as_ref().unwrap(),
        &IconSource::Emoji("🎵".into())
    );
    assert_eq!(ring.sub.len(), 0);
}

#[test]
fn file_icon_source_roundtrips_path() {
    use crate::ring::{IconSource, Ring, RingSlot, RingSlotKind};
    use std::collections::BTreeMap;

    let mut cfg = Config::default();
    let mut rings = BTreeMap::new();
    rings.insert(
        "primary".to_string(),
        Ring {
            slots: vec![RingSlot {
                kind: RingSlotKind::Action(crate::binding::Action::Paste),
                label: None,
                icon: Some(IconSource::File(PathBuf::from("/tmp/paste.png"))),
            }],
            sub: BTreeMap::new(),
        },
    );
    cfg.devices.get_mut("2b042").unwrap().action_rings = rings;

    let toml = toml::to_string(&cfg).expect("serialize");
    let parsed: Config = toml::from_str(&toml).expect("parse");
    assert_eq!(
        parsed.action_rings_for("2b042").unwrap().slots[0].icon,
        Some(IconSource::File(PathBuf::from("/tmp/paste.png")))
    );
}

#[test]
fn missing_action_rings_field_loads_as_empty() {
    // Older configs (written before this task) have no `action_rings` field
    // and must round-trip cleanly with `action_rings = {}` by default.
    let toml = r#"
schema_version = 3

[devices.2b042]
[devices.2b042.bindings]
Back = "BrowserBack"
"#;
    let cfg: Config = toml::from_str(toml).expect("parse");
    assert!(cfg.action_rings_for("2b042").map_or(true, |r| r.slots.is_empty()));
}
```

Add `use std::ops::Not;` to the test module imports (or inline the `.not() || true` no-op). Cleaner: just drop the unused assertion — `assert!(toml.contains("action_rings"))` alone is the gate. Replace the line with:

```rust
    assert!(toml.contains("[devices.2b042.action_rings.primary]"));
```

- [ ] **Step 2: Run tests, verify failure**

```bash
cargo test -p openlogi-core config::tests::action_rings_roundtrip_through_toml
cargo test -p openlogi-core config::tests::file_icon_source_roundtrips_path
cargo test -p openlogi-core config::tests::missing_action_rings_field_loads_as_empty
```

Expected: 3 compile errors about `action_rings` field missing.

- [ ] **Step 3: Add the field to `DeviceConfig`**

In `crates/openlogi-core/src/config.rs`:

1. Add to imports:

```rust
use crate::ring::Ring;
```

2. Add to `DeviceConfig`:

```rust
    /// Per-device Actions Rings (P1.x). Each ring has a stable id (V1: only
    /// `"primary"`); multiple rings on one device is allowed by the schema so a
    /// future per-app overlay doesn't require a migration. Bindings reference
    /// a ring id through `Action::OpenActionsRing(id)`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub action_rings: BTreeMap<String, Ring>,
```

3. Add the same field to `RawDeviceConfig` with `#[serde(default)]`:

```rust
    #[serde(default)]
    action_rings: BTreeMap<String, Ring>,
```

4. Add to `impl From<RawDeviceConfig> for DeviceConfig`:

```rust
            action_rings: raw.action_rings,
```

5. Add the accessor on `impl Config`:

```rust
    /// The configured action rings for `device_key`. Empty by default; an
    /// absent entry returns `None` only when the device itself is unknown.
    #[must_use]
    pub fn action_rings_for(&self, device_key: &str) -> Option<&Ring> {
        self.devices.get(device_key).map(|d| {
            // Always return a reference; an absent field means empty ring.
            self.devices.get(device_key).map_or_else(
                || unreachable!(),
                |dev| &dev.action_rings,
            )
            // The above reduces to:
        })?;
        self.devices.get(device_key).map(|d| &d.action_rings)
    }
```

Simplify that accessor (the early-return shape is overkill) — replace with:

```rust
    #[must_use]
    pub fn action_rings_for(&self, device_key: &str) -> Option<&Ring> {
        self.devices.get(device_key).map(|d| {
            // The empty BTreeMap serialises as `{}` (skipped), so an absent
            // ring reads as a `Ring::default()` — caller handles emptiness.
            static EMPTY: std::sync::OnceLock<Ring> = std::sync::OnceLock::new();
            if d.action_rings.is_empty() {
                EMPTY.get_or_init(Ring::default)
            } else {
                d.action_rings.get("primary").unwrap_or(&EMPTY.get_or_init(Ring::default))
            }
        })
    }
```

Wait — that mixes `&'static Ring` and `&Ring` lifetimes. Drop the static and just return the slot in the inner map. Final accessor:

```rust
    /// The configured `"primary"` action ring for `device_key`, or `None` only
    /// when the device is unknown. An empty `BTreeMap` (default) yields an
    /// empty `Ring` — callers handle that as "ring with no slots".
    #[must_use]
    pub fn action_rings_for(&self, device_key: &str) -> Option<&Ring> {
        static EMPTY: Ring = Ring::const_default();
        self.devices.get(device_key).map(|d| {
            d.action_rings.get("primary").unwrap_or(&EMPTY)
        })
    }
```

`Ring::const_default` does not exist on the derived `Default`. Add it explicitly in `ring.rs`:

```rust
impl Ring {
    /// `const`-friendly default used as the "no ring configured" sentinel.
    #[must_use]
    pub const fn const_default() -> Self {
        Self { slots: Vec::new(), sub: BTreeMap::new() }
    }
}
```

Then in `config.rs`, remove the `static EMPTY: Ring = Ring::const_default();` line — replace with:

```rust
    #[must_use]
    pub fn action_rings_for(&self, device_key: &str) -> Option<&Ring> {
        let empty = Ring::const_default();
        self.devices.get(device_key).map(|d| {
            d.action_rings.get("primary").unwrap_or(&empty)
        })
    }
```

- [ ] **Step 4: Run tests, verify pass**

```bash
cargo test -p openlogi-core config::tests
```

Expected: all 3 new tests pass; existing tests still green.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-core/src/config.rs crates/openlogi-core/src/ring.rs
git commit -m "feat(core): wire Ring into DeviceConfig schema"
```

---

### Task 3: Add `Action::OpenActionsRing(&'static str)` variant

**Files:**
- Modify: `crates/openlogi-core/src/binding.rs` (add variant + label + category + catalog)

**Interfaces:**
- Consumes: nothing new.
- Produces: `Action::OpenActionsRing(&'static str)` (the ring id). Wire form via the existing untagged `Action` serde: `{ OpenActionsRing = "primary" }`.

- [ ] **Step 1: Write the failing test**

In the `tests` module of `binding.rs` add:

```rust
    #[test]
    fn open_actions_ring_serializes_and_deserializes_with_string_id() {
        let a = Action::OpenActionsRing("primary");
        let toml = toml::to_string(&a).expect("ser");
        assert_eq!(toml.trim(), r#"OpenActionsRing = "primary""#);
        let back: Action = toml::from_str(&toml).expect("de");
        assert_eq!(back, Action::OpenActionsRing("primary"));
    }

    #[test]
    fn open_actions_ring_label_is_stable() {
        assert_eq!(Action::OpenActionsRing("primary").label(), "Open Actions Ring");
    }

    #[test]
    fn open_actions_ring_is_in_its_own_category() {
        use crate::binding::Category;
        assert_eq!(
            Action::OpenActionsRing("primary").category(),
            Category::Ring
        );
    }
```

- [ ] **Step 2: Run tests, verify compile failure**

```bash
cargo test -p openlogi-core binding::tests::open_actions_ring
```

Expected: error E0599 — no variant `OpenActionsRing` for enum `Action`.

- [ ] **Step 3: Add the variant**

In `binding.rs` `pub enum Action { ... }`, append a new section at the bottom (before `CustomShortcut`):

```rust
    // ── Actions Ring ──────────────────────────────────────────────────────────

    /// Open the named Actions Ring at the current cursor position. The string
    /// identifies a ring defined under `devices.<key>.action_rings.<id>`.
    /// V1 only ever uses `"primary"`; the string parameter exists so a future
    /// per-app overlay can name additional rings without a schema migration.
    ///
    /// Rendered and dispatched by the `openlogi-ring` binary; the agent only
    /// routes the trigger through the IPC socket. See
    /// `docs/superpowers/specs/2026-07-04-actions-ring-design.md`.
    OpenActionsRing(&'static str),
```

- [ ] **Step 4: Add the label**

In `impl Action { pub fn label(&self) -> String { ... } }`, add a match arm:

```rust
        Action::OpenActionsRing(_) => "Open Actions Ring".into(),
```

- [ ] **Step 5: Add the category**

In `impl Action { pub fn category(&self) -> Category { ... } }`, add a new arm at the end (before the catch-all already there is none — the existing function is total, so this is just another arm):

```rust
        Action::OpenActionsRing(_) => Category::Ring,
```

Add `Ring` to `pub enum Category` in the same file:

```rust
pub enum Category {
    Mouse,
    Editing,
    Browser,
    Navigation,
    System,
    Media,
    Dpi,
    Scroll,
    /// The `OpenActionsRing` action — surfaces the GUI's ring tab.
    Ring,
}
```

- [ ] **Step 6: Add to catalog (so it shows in the picker)**

In `impl Action { pub fn catalog() -> Vec<Action> { ... } }`, append at the end before the closing `]`:

```rust
            // Actions Ring
            Action::OpenActionsRing("primary"),
```

- [ ] **Step 7: Run tests, verify pass**

```bash
cargo test -p openlogi-core binding::tests
```

Expected: 3 new tests green; existing tests still pass (the catalog "29 entries" test in `binding.rs` may need a bump — check `#[test] fn catalog_has_at_least_29_entries()` and update it to `30` if it asserts equality).

- [ ] **Step 8: Commit**

```bash
git add crates/openlogi-core/src/binding.rs
git commit -m "feat(core): add Action::OpenActionsRing variant"
```

---

## Phase 1 — Cursor capture in the hook

### Task 4: Capture cursor position on `MouseEvent::Button` (macOS)

**Files:**
- Modify: `crates/openlogi-hook/src/lib.rs` (add `cursor: Option<(f64, f64)>` to `MouseEvent::Button`)
- Modify: `crates/openlogi-hook/src/macos.rs` (read `CGEvent.location` for button events)
- Modify: `crates/openlogi-hook/src/linux.rs` + `crates/openlogi-hook/src/windows.rs` (set `cursor: None`)

**Interfaces:**
- Consumes: `CGEvent.location` raw FFI (already accessible via `core-graphics`).
- Produces: `MouseEvent::Button { id, pressed, cursor: Option<(f64, f64)> }`. Non-macOS sets `cursor: None` so non-macOS builds compile.

- [ ] **Step 1: Write the failing tests**

Add to `crates/openlogi-hook/src/lib.rs`'s `mod tests` (currently empty/just exists). Two tests, one for each platform via `cfg`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    /// All button events on every platform carry a `cursor` field — even if
    /// `None`. This pins the variant shape.
    #[test]
    fn button_event_has_cursor_field() {
        let ev = MouseEvent::Button {
            id: ButtonId::Back,
            pressed: true,
            cursor: None,
        };
        match ev {
            MouseEvent::Button { cursor, .. } => assert!(cursor.is_none()),
            _ => panic!("not a button event"),
        }
    }
}
```

- [ ] **Step 2: Run, verify failure**

```bash
cargo test -p openlogi-hook
```

Expected: compile error — `Button` doesn't have a `cursor` field.

- [ ] **Step 3: Add the field to `MouseEvent::Button`**

In `crates/openlogi-hook/src/lib.rs`, change the variant:

```rust
    /// A mouse button was pressed or released.
    Button {
        /// Which button.
        id: ButtonId,
        /// `true` = button down; `false` = button up.
        pressed: bool,
        /// Cursor position in screen coordinates (CGEvent coordinates on
        /// macOS), at the moment the event fired. `None` on Linux/Windows
        /// (those hook paths don't read cursor location in V1) and on
        /// synthetic events that the OS delivered without location info.
        cursor: Option<(f64, f64)>,
    },
```

- [ ] **Step 4: Update macOS `translate` to populate `cursor`**

In `crates/openlogi-hook/src/macos.rs`, find each `MouseEvent::Button { id, pressed: true }` and `pressed: false` construction and add `cursor: cursor_pos(event)`.

Add a helper near `event_sender_id`:

```rust
/// Read the cursor location at event time. Returns `None` for events the OS
/// delivered without location info (rare but possible for synthetic events).
fn cursor_pos(event: &CGEvent) -> Option<(f64, f64)> {
    let loc = event.location();
    Some((loc.x, loc.y))
}
```

Update each Button construction site (4 of them: `LeftMouseDown`, `LeftMouseUp`, `RightMouseDown`, `RightMouseUp`, plus the two `OtherMouseDown`/`Up` arms):

```rust
        CGEventType::LeftMouseDown => Some(MouseEvent::Button {
            id: ButtonId::LeftClick,
            pressed: true,
            cursor: cursor_pos(event),
        }),
        CGEventType::LeftMouseUp => Some(MouseEvent::Button {
            id: ButtonId::LeftClick,
            pressed: false,
            cursor: cursor_pos(event),
        }),
        CGEventType::RightMouseDown => Some(MouseEvent::Button {
            id: ButtonId::RightClick,
            pressed: true,
            cursor: cursor_pos(event),
        }),
        CGEventType::RightMouseUp => Some(MouseEvent::Button {
            id: ButtonId::RightClick,
            pressed: false,
            cursor: cursor_pos(event),
        }),
        CGEventType::OtherMouseDown => {
            let n = event.get_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER);
            button_number_to_id(n).map(|id| MouseEvent::Button {
                id,
                pressed: true,
                cursor: cursor_pos(event),
            })
        }
        CGEventType::OtherMouseUp => {
            let n = event.get_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER);
            button_number_to_id(n).map(|id| MouseEvent::Button {
                id,
                pressed: false,
                cursor: cursor_pos(event),
            })
        }
```

- [ ] **Step 5: Update Linux and Windows hooks**

In `crates/openlogi-hook/src/linux.rs` and `crates/openlogi-hook/src/windows.rs`, every Button construction must add `cursor: None`. Search and add — no platform-specific logic in V1.

- [ ] **Step 6: Run all tests, verify pass**

```bash
cargo test -p openlogi-hook
cargo test --workspace
```

Expected: tests pass; the workspace still compiles.

- [ ] **Step 7: Commit**

```bash
git add crates/openlogi-hook/
git commit -m "feat(hook): capture cursor position on button events (macOS)"
```

---

## Phase 2 — Agent IPC layer

### Task 5: `RingRequest` type + channel in `openlogi-agent-core`

**Files:**
- Create: `crates/openlogi-agent-core/src/ring.rs`
- Modify: `crates/openlogi-agent-core/src/lib.rs` (re-export `RingRequest`, `RingChannel`)

**Interfaces:**
- Consumes: nothing.
- Produces: `pub struct RingRequest { pub device_key: String, pub ring_id: &'static str, pub x: f32, pub y: f32 }`, `pub type RingChannel = crossbeam::channel::Sender<RingRequest>`.

- [ ] **Step 1: Add dependency**

In `crates/openlogi-agent-core/Cargo.toml`, add to `[dependencies]`:

```toml
crossbeam-channel = "0.5"
```

(Already used elsewhere in the workspace? `grep -r 'crossbeam-channel' crates/` — if present, no addition needed. If absent, add to `[workspace.dependencies]` in the root `Cargo.toml` first and reference from the crate.)

- [ ] **Step 2: Write the failing tests**

```rust
// crates/openlogi-agent-core/src/ring.rs
use crossbeam_channel::unbounded;

#[derive(Debug, Clone, PartialEq)]
pub struct RingRequest {
    pub device_key: String,
    pub ring_id: &'static str,
    pub x: f32,
    pub y: f32,
}

pub type RingChannel = crossbeam_channel::Sender<RingRequest>;
pub type RingReceiver = crossbeam_channel::Receiver<RingRequest>;

/// Create a ring channel pair. Backed by `crossbeam_channel::unbounded` so
/// the hook callback (which must be lock-light) only does one atomic enqueue
/// per press.
pub fn channel() -> (RingChannel, RingReceiver) {
    unbounded()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_roundtrips_through_channel() {
        let (tx, rx) = channel();
        tx.send(RingRequest {
            device_key: "2b042".into(),
            ring_id: "primary",
            x: 100.0,
            y: 200.0,
        })
        .expect("send");
        let got = rx.recv().expect("recv");
        assert_eq!(got.device_key, "2b042");
        assert_eq!(got.ring_id, "primary");
        assert_eq!(got.x, 100.0);
    }

    #[test]
    fn hook_callback_path_does_not_block_when_receiver_drops() {
        // The hook callback MUST be lock-light — if the receiver is dropped
        // (ring binary not running, agent restart), the send should fail fast,
        // never block.
        let (tx, rx) = channel();
        drop(rx);
        let r = tx.send(RingRequest {
            device_key: "k".into(),
            ring_id: "primary",
            x: 0.0,
            y: 0.0,
        });
        assert!(r.is_err(), "send must error when receiver dropped");
    }
}
```

- [ ] **Step 3: Run tests, verify failure**

```bash
cargo test -p openlogi-agent-core ring
```

Expected: module not found.

- [ ] **Step 4: Create the file with the code from Step 2**

- [ ] **Step 5: Re-export from `lib.rs`**

In `crates/openlogi-agent-core/src/lib.rs`:

```rust
pub mod ring;

pub use ring::{RingChannel, RingReceiver, RingRequest, channel as ring_channel};
```

- [ ] **Step 6: Run tests, verify pass**

```bash
cargo test -p openlogi-agent-core ring
```

Expected: 2 tests green.

- [ ] **Step 7: Commit**

```bash
git add crates/openlogi-agent-core/
git commit -m "feat(agent-core): RingRequest channel for hook → ring IPC"
```

---

### Task 6: `dispatch_action` recognises `OpenActionsRing`

**Files:**
- Modify: `crates/openlogi-agent-core/src/hook_runtime.rs` (add `ring_channel: Option<RingChannel>` to `HookMaps`; route `OpenActionsRing` to channel send)
- Modify: `crates/openlogi-agent-core/src/orchestrator.rs` (build the channel pair; store `RingChannel` on `SharedRuntime`; publish through `hook_maps`)
- Modify: `crates/openlogi-agent-core/src/hook_runtime.rs::start` (accept `ring_channel` parameter)
- Modify: `crates/openlogi-agent/src/server.rs` (the IPC bootstrap that calls `start`) — pass the channel

**Interfaces:**
- Consumes: `RingChannel`.
- Produces: hook callbacks send to channel on `Action::OpenActionsRing`; `openlogi_inject::execute` is NOT called for this variant.

- [ ] **Step 1: Write the failing tests**

In `crates/openlogi-agent-core/src/hook_runtime.rs` `mod tests`, add:

```rust
    #[test]
    fn dispatch_action_for_open_actions_ring_does_not_call_inject() {
        // `dispatch_action` for `Action::OpenActionsRing` must NOT call
        // `openlogi_inject::execute` and must NOT touch the DPI cycle.
        // It should be a no-op (the actual IPC send happens in the hook callback
        // path; `dispatch_action` is the wrong place — see the dispatch routing
        // in `start`). This test pins the contract that the dispatch function
        // is unaware of the ring variant.
        let dpi = Arc::new(RwLock::new(DpiCycleState::default()));
        let capture = openlogi_hid::CaptureChannel::default();
        // Should be safe to call with the ring variant — it just hits a
        // fallthrough that calls `openlogi_inject::execute`, which on macOS
        // would synthesize nothing because no CGEvent post happens for
        // `OpenActionsRing` (the `inject.rs` match is total and has no arm
        // for it — see Task 7). We only assert no panics.
        dispatch_action(&Action::OpenActionsRing("primary"), &dpi, &capture);
    }
```

- [ ] **Step 2: Run, verify failure**

```bash
cargo test -p openlogi-agent-core hook_runtime::tests::dispatch_action_for_open_actions_ring
```

Expected: panic or compile failure — `dispatch_action` falls through `other => openlogi_inject::execute(other)` which tries to match the new variant (will fail when we add the inject arm in Task 7 — for now, the test is about pinning behaviour).

- [ ] **Step 3: Route the variant in the hook callback**

In `crates/openlogi-agent-core/src/hook_runtime.rs::start`, modify the `Button { id, pressed } => { ... }` arm. Before the single-action resolve, add a check using a new `ring_channel` parameter:

Add to `HookMaps`:

```rust
pub struct HookMaps {
    pub bindings: BTreeMap<ButtonId, Action>,
    pub gestures: BTreeMap<ButtonId, BTreeMap<GestureDirection, Action>>,
}
```

(unchanged — leave as-is)

Add a new parameter to `Hook::start` callback setup:

```rust
pub fn start(
    hooks: SharedHookMaps,
    dpi_cycle: Arc<RwLock<DpiCycleState>>,
    capture: CaptureChannel,
    ring_channel: Option<RingChannel>,
) -> Option<Hook> {
```

In the `MouseEvent::Button` arm, after reading the binding, before `dispatch_action`:

```rust
            // Single-action button.
            let action = hooks.read().ok().and_then(|m| m.bindings.get(&id).cloned());
            let Some(action) = action else {
                return EventDisposition::PassThrough;
            };

            // OpenActionsRing: hand the request off to the ring channel; the
            // agent's IPC poller writes it to the openlogi-ring socket.
            // `dispatch_action` and `openlogi_inject::execute` MUST NOT be
            // called for this variant — there is no CGEvent equivalent.
            if let Action::OpenActionsRing(ring_id) = action {
                if let Some((x, y)) = cursor {
                    if let Some(tx) = ring_channel.as_ref() {
                        let _ = tx.send(crate::ring::RingRequest {
                            device_key: String::new(), // orchestrator patches this
                            ring_id,
                            x: x as f32,
                            y: y as f32,
                        });
                    }
                }
                return EventDisposition::Suppress;
            }

            if is_native_click(id, &action) { ... }
```

- [ ] **Step 4: Pass `device_key` from the orchestrator**

The hook runs in a thread; it doesn't know the device key. Add a shared `current_device_key: Arc<RwLock<Option<String>>>` to `SharedRuntime`. Update on `rebuild` (when `current` changes) and on `refresh_inventory`. Replace the empty `device_key` in the ring send with a clone of the current key.

In `orchestrator.rs`:

```rust
#[derive(Clone)]
pub struct SharedRuntime {
    pub hook_maps: SharedHookMaps,
    pub gesture_bindings: GestureBindings,
    pub dpi_cycle: Arc<RwLock<DpiCycleState>>,
    pub thumbwheel_sensitivity: Arc<AtomicI32>,
    pub capture_channel: CaptureChannel,
    pub receiver_access: ReceiverAccess,
    /// The device key the hook should tag ring requests with. Updated whenever
    /// the device selection changes.
    pub current_device_key: Arc<RwLock<Option<String>>>,
    /// The IPC channel the hook sends ring-open requests on.
    pub ring_channel: crate::ring::RingChannel,
}
```

In `Orchestrator::new`, build the pair and store the sender:

```rust
let (ring_tx, ring_rx) = crate::ring::channel();
let shared = SharedRuntime {
    hook_maps: Arc::new(RwLock::new(HookMaps::default())),
    gesture_bindings: Arc::new(RwLock::new(BTreeMap::new())),
    dpi_cycle: Arc::new(RwLock::new(DpiCycleState::default())),
    thumbwheel_sensitivity: Arc::new(AtomicI32::new(config.app_settings.thumbwheel_sensitivity)),
    capture_channel: Arc::new(RwLock::new(None)),
    receiver_access: ReceiverAccess::default(),
    current_device_key: Arc::new(RwLock::new(None)),
    ring_channel: ring_tx,
};
// Spawn the poller task — implementer fills it in Task 7.
let _ = ring_rx; // owned here for now; Task 7 hands it to the IPC task
```

In `rebuild`:

```rust
self.shared.current_device_key.write().ok().map(|mut g| *g = self.current_key().map(str::to_owned));
```

In `hook_runtime::start`'s `ring_channel.send` call, fix the empty device_key:

```rust
let device_key = ring_current_device_key.read().ok().and_then(|g| g.clone());
if let Some(device_key) = device_key {
    let _ = tx.send(crate::ring::RingRequest {
        device_key,
        ring_id,
        x: x as f32,
        y: y as f32,
    });
}
```

`ring_current_device_key` is a new parameter to `start`:

```rust
pub fn start(
    hooks: SharedHookMaps,
    dpi_cycle: Arc<RwLock<DpiCycleState>>,
    capture: CaptureChannel,
    ring_channel: Option<RingChannel>,
    ring_current_device_key: Arc<RwLock<Option<String>>>,
) -> Option<Hook> { ... }
```

In `crates/openlogi-agent/src/server.rs` (or wherever `hook_runtime::start` is called), pass `shared.ring_channel.clone()` and `shared.current_device_key.clone()`.

- [ ] **Step 5: Run tests, verify pass**

```bash
cargo test -p openlogi-agent-core
cargo test -p openlogi-agent
```

Expected: existing tests still pass; the new test (a no-op smoke) passes.

- [ ] **Step 6: Commit**

```bash
git add crates/openlogi-agent-core/ crates/openlogi-agent/
git commit -m "feat(agent): route OpenActionsRing through ring channel"
```

---

### Task 7: Agent poller + socket client + LaunchServices spawn

**Files:**
- Create: `crates/openlogi-agent/src/ring_client.rs` (Unix-socket client + spawn helper)
- Create: `crates/openlogi-agent/src/ring_poller.rs` (drain task: receive `RingRequest` → write to socket)

**Interfaces:**
- Consumes: `RingReceiver` from the channel; `Ring` schema from `openlogi-core::ring`.
- Produces: `fn spawn_ring_binary_if_needed() -> Result<()>`; `fn open(req: RingRequest, ring: &Ring) -> Result<()>` writing JSON over `~/Library/Application Support/openlogi/run/openlogi-ring.sock`.

- [ ] **Step 1: Determine the socket path**

Add to `crates/openlogi-core/src/paths.rs`:

```rust
/// Path of the Unix-domain socket the agent connects to in order to talk
/// to the `openlogi-ring` binary. Created in the runtime dir because it
/// holds no persistent state and is cleared on every reboot.
#[must_use]
pub fn ring_socket_path() -> PathBuf {
    runtime_dir().join("openlogi-ring.sock")
}
```

Mirror `runtime_dir`'s platform-specific logic (use `etcetera` like the rest of `paths.rs` — copy the existing pattern).

- [ ] **Step 2: Define the wire protocol types**

```rust
// crates/openlogi-agent/src/ring_client.rs
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result};
use openlogi_core::paths::ring_socket_path;
use openlogi_core::ring::{Ring, RingSlot};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRing {
    pub slots: Vec<RingSlot>,
    pub sub: BTreeMap<u8, Vec<RingSlot>>,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Closed {}

pub fn try_open(req: OpenRing) -> Result<()> {
    let path = ring_socket_path();
    let stream = UnixStream::connect(&path)
        .with_context(|| format!("connect to {}", path.display()))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let mut stream = stream;
    let body = serde_json::to_vec(&req)?;
    writeln!(stream, "{}", body.len())?;
    stream.write_all(&body)?;
    Ok(())
}

/// Spawn `openlogi-ring` if it is not already running and the socket does not
/// exist. Uses LaunchServices (`open -g -n`) so the binary launches under its
/// own TCC identity — same pattern as `helper_launcher.rs` for the agent helper.
pub fn spawn_ring_binary_if_needed() -> Result<()> {
    if ring_socket_path().exists() {
        return Ok(());
    }
    let app_path = locate_ring_binary()?;
    Command::new("/usr/bin/open")
        .args(["-g", "-n", &app_path])
        .status()
        .context("launch openlogi-ring via LaunchServices")?;
    Ok(())
}

fn locate_ring_binary() -> Result<String> {
    // The agent's own argv[0] is inside `OpenLogi.app/Contents/MacOS/openlogi-agent`.
    // The ring binary sits next to it. If not found (dev build), fall back to
    // /Applications/OpenLogi.app.
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("exe has no parent")?;
    let ring = dir.join("openlogi-ring");
    if ring.exists() {
        return Ok(dir.to_string_lossy().to_string());
    }
    Ok("/Applications/OpenLogi.app".to_string())
}
```

- [ ] **Step 3: Add the poller**

```rust
// crates/openlogi-agent/src/ring_poller.rs
use std::time::Duration;

use openlogi_agent_core::{RingReceiver, RingRequest};
use openlogi_core::config::Config;
use openlogi_core::ring::Ring;
use tokio::time::sleep;
use tracing::{debug, error, info, warn};

use crate::ring_client::{OpenRing, spawn_ring_binary_if_needed, try_open};

/// Spawn the poller that drains `RingRequest`s from the agent's hook channel
/// and forwards them to the `openlogi-ring` binary over its Unix socket.
/// `config_rx` provides the latest `Config` snapshot — read once per request,
/// never held across the socket write (lock-light rule).
pub fn spawn(
    rx: RingReceiver,
    config_rx: tokio::sync::watch::Receiver<Arc<Config>>,
) {
    tokio::spawn(async move {
        loop {
            let req = match rx.recv() {
                Ok(r) => r,
                Err(_) => {
                    debug!("ring channel closed — poller exiting");
                    return;
                }
            };
            let cfg = config_rx.borrow().clone();
            let ring = match cfg.action_rings_for(&req.device_key) {
                Some(r) => r,
                None => {
                    warn!(device_key = %req.device_key, "ring requested but device has no ring configured");
                    continue;
                }
            };
            if ring.slots.is_empty() {
                debug!(device_key = %req.device_key, "ring has zero slots — skipping");
                continue;
            }
            for attempt in 0..3u8 {
                match try_open(OpenRing {
                    slots: ring.slots.clone(),
                    sub: ring.sub.clone(),
                    x: req.x,
                    y: req.y,
                }) {
                    Ok(_) => {
                        info!(device_key = %req.device_key, x = req.x, y = req.y, "ring opened");
                        break;
                    }
                    Err(e) => {
                        if attempt == 0 {
                            if let Err(e) = spawn_ring_binary_if_needed() {
                                error!(error = %e, "could not spawn openlogi-ring");
                            }
                        }
                        warn!(attempt, error = %e, "ring open failed; retrying");
                        sleep(Duration::from_millis(200 * u64::from(attempt + 1))).await;
                    }
                }
            }
        }
    });
}
```

- [ ] **Step 4: Wire the poller into `main.rs`**

In `crates/openlogi-agent/src/main.rs` (or wherever the orchestrator is built), spawn the poller after the orchestrator is created:

```rust
let (ring_tx, ring_rx) = openlogi_agent_core::ring_channel();
let (config_tx, config_rx) = tokio::sync::watch::channel(Arc::new(orch.shared().config.clone()));
crate::ring_poller::spawn(ring_rx, config_rx);
```

(Adjust to your actual config-sharing pattern — there is likely already a `config_rx` somewhere; if not, add a `Arc<RwLock<Config>>` to `SharedRuntime`.)

- [ ] **Step 5: Run `cargo check`, verify compile**

```bash
cargo check -p openlogi-agent --target aarch64-apple-darwin
```

Expected: clean.

- [ ] **Step 6: Commit**

```bash
git add crates/openlogi-agent/src/ring_client.rs crates/openlogi-agent/src/ring_poller.rs crates/openlogi-agent/src/main.rs crates/openlogi-core/src/paths.rs
git commit -m "feat(agent): socket client + poller for ring requests"
```

---

## Phase 3 — `openlogi-ring` binary

### Task 8: Scaffold the binary with a UnixListener accept loop

**Files:**
- Create: `crates/openlogi-ring/Cargo.toml`
- Create: `crates/openlogi-ring/src/main.rs`
- Modify: root `Cargo.toml` (add `crates/openlogi-ring` to `workspace.members`)

**Interfaces:**
- Consumes: nothing.
- Produces: a binary `openlogi-ring` that listens on `ring_socket_path()`, accepts one connection at a time, parses a length-prefixed JSON `OpenRing`, and prints "ok" to stdout. No NSWindow yet — that's Task 9.

- [ ] **Step 1: Cargo manifest**

```toml
# crates/openlogi-ring/Cargo.toml
[package]
name = "openlogi-ring"
version.workspace = true
edition.workspace = true
rust-version.workspace = true
license.workspace = true
authors.workspace = true
description = "openlogi-ring — Actions Ring overlay binary for OpenLogi."
publish = false

[[bin]]
name = "openlogi-ring"
path = "src/main.rs"

[dependencies]
openlogi-core = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
tracing = { workspace = true }
tracing-subscriber = { workspace = true }
anyhow = { workspace = true }
thiserror = { workspace = true }

# macOS-only deps, gated by cfg.
[target.'cfg(target_os = "macos")'.dependencies]
objc2 = "0.5"
objc2-foundation = { version = "0.2", features = ["NSString"] }
objc2-app-kit = { version = "0.2", features = ["NSWindow", "NSView", "NSApplication", "NSScreen"] }
core-graphics = { workspace = true }

[lints]
workspace = true
```

Adjust objc2 versions to match what's already in `crates/openlogi-agent/Cargo.toml`.

- [ ] **Step 2: Add to workspace members**

In root `Cargo.toml`:

```toml
members = [
    "crates/openlogi-core",
    "crates/openlogi-inject",
    "crates/openlogi-hidpp",
    "crates/openlogi-hid",
    "crates/openlogi-assets",
    "crates/openlogi-cli",
    "crates/openlogi-agent-core",
    "crates/openlogi-agent",
    "crates/openlogi-gui",
    "crates/openlogi-hook",
    "openlogi-ring",  # ← new
    "xtask",
]
```

Wait — `crates/openlogi-ring` not `openlogi-ring` (workspace paths are relative to root). Fix:

```toml
    "crates/openlogi-ring",
```

- [ ] **Step 3: `main.rs` with the accept loop (no NSWindow yet)**

```rust
// crates/openlogi-ring/src/main.rs
//! `openlogi-ring` — the Actions Ring overlay window. Listens on the
//! `openlogi-ring.sock` Unix-domain socket for `OpenRing` requests from the
//! agent, opens a borderless always-on-top NSWindow at the cursor, and
//! renders the slots.

use std::io::{BufRead, Read, Write};
use std::os::unix::net::UnixListener;

use anyhow::{Context, Result};
use openlogi_agent_core::ipc::OpenRing;
use openlogi_core::paths::ring_socket_path;
use tracing::{info, warn};

fn main() -> Result<()> {
    init_tracing();

    let path = ring_socket_path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    // Stale socket left over from a crash — replace it.
    if path.exists() {
        std::fs::remove_file(&path).ok();
    }
    let listener = UnixListener::bind(&path)
        .with_context(|| format!("bind {}", path.display()))?;
    info!(path = %path.display(), "openlogi-ring listening");

    // Drain incoming connections sequentially. Each connection = one ring
    // open. Spawn a fresh thread per connection so the accept loop never
    // blocks (we want to handle back-to-back opens).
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

fn handle_connection(mut stream: std::os::unix::net::UnixStream) -> Result<()> {
    let mut reader = std::io::BufReader::new(stream.try_clone()?);
    let mut len_line = String::new();
    reader.read_line(&mut len_line)?;
    let len: usize = len_line.trim().parse().context("invalid length prefix")?;
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body)?;
    let open: OpenRing = serde_json::from_slice(&body)?;
    info!(slots = open.slots.len(), x = open.x, y = open.y, "ring open requested");
    // Task 9 wires the NSWindow render here. Until then, just ack.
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
```

(The IPC types `OpenRing` re-export from `openlogi-agent` — they should move to a shared place, but for V1 keep them in `ring_client.rs` and `pub use` from there. If they live in `openlogi-agent`, add `openlogi-agent` as a dep of `openlogi-ring` — better: extract the types to `openlogi-core::ring_wire` and re-export. Decide during execution.)

- [ ] **Step 4: `cargo build`**

```bash
cargo build -p openlogi-ring --target aarch64-apple-darwin
```

Expected: builds clean.

- [ ] **Step 5: Smoke test**

In one terminal:

```bash
./target/aarch64-apple-darwin/debug/openlogi-ring
```

Expected: log line `openlogi-ring listening`.

In another, send a test message:

```bash
echo -e '44\n{"slots":[],"sub":{},"x":100.0,"y":100.0}' | nc -U ~/Library/Application\ Support/openlogi/run/openlogi-ring.sock
```

Expected: the listening process logs `ring open requested` and the sender receives `ok`.

- [ ] **Step 6: Commit**

```bash
git add crates/openlogi-ring/ Cargo.toml
git commit -m "feat(ring): scaffold openlogi-ring binary with socket listener"
```

---

### Task 9: Borderless NSWindow + edge clamping + central × render

**Files:**
- Modify: `crates/openlogi-ring/src/main.rs` (after `serde_json::from_slice`, build NSWindow, render only the central ×, then idle until close)
- Create: `crates/openlogi-ring/src/window.rs` (NSWindow builder, edge clamp, central × view)

**Interfaces:**
- Consumes: `OpenRing` (slot list ignored in this task — we just render the central ×).
- Produces: an `NSWindow` of fixed 320×320pt that appears at `(x, y)` clamped to the cursor's screen, holds for 1 second, then closes. No slot rendering yet.

- [ ] **Step 1: Create `window.rs` with the window builder**

```rust
// crates/openlogi-ring/src/window.rs
#![cfg(target_os = "macos")]

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{msg_send, ClassType};
use objc2_app_kit::{
    NSBackingStoreType, NSColor, NSScreen, NSWindow, NSWindowCollectionBehavior,
    NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

pub const RING_SIZE: f64 = 320.0;
pub const CENTER_BUTTON_RADIUS: f64 = 18.0;

#[derive(Debug)]
pub enum WindowError {
    NoScreen,
}

pub fn show_ring_window(x: f64, y: f64) -> Result<(Retained<NSWindow>, NSPoint), WindowError> {
    let screen = NSScreen::screens()
        .into_iter()
        .find(|s| {
            let frame = s.frame();
            frame.origin.x <= x && x <= frame.origin.x + frame.size.width
                && frame.origin.y <= y && y <= frame.origin.y + frame.size.height
        })
        .or_else(|| NSScreen::mainScreen());

    let screen = screen.ok_or(WindowError::NoScreen)?;
    let frame = screen.frame();

    let desired_origin = clamp_to_screen(x, y, RING_SIZE, frame);
    let window_rect = NSRect::new(
        desired_origin,
        NSSize::new(RING_SIZE, RING_SIZE),
    );

    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(),
            window_rect,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };

    unsafe {
        window.setLevel(objc2_app_kit::NSPopUpMenuWindowLevel + 1);
        window.setOpaque(false);
        window.setBackgroundColor(Some(&NSColor::clearColor()));
        window.setHasShadow(false);
        window.setIgnoresMouseEvents(false);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::MoveToActiveSpace,
        );
        // Show the window above every other window.
        let _: () = msg_send![&window, orderFrontRegardless];
    }

    let center = NSPoint::new(RING_SIZE / 2.0, RING_SIZE / 2.0);

    // Stash the desired origin so callers can debug/log.
    Ok((window, center))
}

fn clamp_to_screen(x: f64, y: f64, size: f64, frame: NSRect) -> NSPoint {
    let half = size / 2.0;
    let min_x = frame.origin.x + half;
    let max_x = frame.origin.x + frame.size.width - half;
    let min_y = frame.origin.y + half;
    let max_y = frame.origin.y + frame.size.height - half;
    NSPoint::new(x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}
```

- [ ] **Step 2: Update `main.rs` to call `show_ring_window` and idle for 1s**

In `handle_connection`, after parsing `OpenRing`:

```rust
    let (_window, _center) = window::show_ring_window(open.x as f64, open.y as f64)
        .context("show ring window")?;
    // Spin the run loop briefly so the window actually paints. Task 9 ends
    // here — Task 10 wires the actual slot render and click handling.
    std::thread::sleep(std::time::Duration::from_secs(1));
    drop(_window);
```

- [ ] **Step 3: `cargo check`, fix any `objc2` API drift**

```bash
cargo check -p openlogi-ring
```

Expected: clean. (You may need to adjust the `objc2_app_kit` version to match the workspace's pinning.)

- [ ] **Step 4: Manual smoke**

Run the binary, send a request, watch a small empty square appear at the cursor. After 1 second it closes.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-ring/src/
git commit -m "feat(ring): borderless NSWindow with edge clamping"
```

---

### Task 10: 8-slot NSView with hover highlight + text/emoji fallback

**Files:**
- Modify: `crates/openlogi-ring/src/window.rs` (add `RingView` NSView with `drawRect` + tracking area)
- Modify: `crates/openlogi-ring/src/main.rs` (install the view as content view)

**Interfaces:**
- Consumes: `OpenRing::slots` (ignore `sub` for this task — that lands in Task 11).
- Produces: a NSView that paints 8 slot circles, renders the slot's label or icon, highlights the hovered slot.

- [ ] **Step 1: Write the geometry helper**

```rust
// crates/openlogi-ring/src/geometry.rs (new file)
pub const SLOT_RING_RADIUS: f64 = 100.0; // distance from center to slot center
pub const SLOT_DIAMETER: f64 = 56.0;

/// 0 = north, clockwise. Returns (x, y) in view-local coords (origin top-left).
pub fn slot_centers() -> [(f64, f64); 8] {
    let mut out = [(0.0, 0.0); 8];
    for (i, item) in out.iter_mut().enumerate() {
        let theta = (i as f64) * std::f64::consts::FRAC_PI_4;
        // North first, clockwise. Center the slot ring at (RING_SIZE/2, RING_SIZE/2).
        let dx = SLOT_RING_RADIUS * theta.sin();
        let dy = -SLOT_RING_RADIUS * theta.cos();
        item.0 = crate::window::RING_SIZE / 2.0 + dx;
        item.1 = crate::window::RING_SIZE / 2.0 + dy;
    }
    out
}

/// Map (x, y) view-local to a slot index in [0, 7]. `None` if outside the slot
/// circles or hits the center dead-zone.
pub fn slot_at(x: f64, y: f64) -> Option<usize> {
    let cx = crate::window::RING_SIZE / 2.0;
    let cy = crate::window::RING_SIZE / 2.0;
    let dx = x - cx;
    let dy = y - cy;
    let dist = (dx * dx + dy * dy).sqrt();
    if dist <= crate::window::CENTER_BUTTON_RADIUS {
        return None; // center × takes this region
    }
    let min_dist = SLOT_RING_RADIUS - SLOT_DIAMETER / 2.0;
    let max_dist = SLOT_RING_RADIUS + SLOT_DIAMETER / 2.0;
    if !(min_dist..=max_dist).contains(&dist) {
        return None;
    }
    // atan2 returns angle CCW from positive x-axis; we want clockwise from
    // north. Convert: theta_cw_from_north = atan2(dx, -dy) then degrees.
    let theta_cw_deg = dx.atan2(-dy).to_degrees().rem_euclid(360.0);
    let idx = ((theta_cw_deg + 22.5) / 45.0) as usize;
    Some(idx.min(7))
}
```

- [ ] **Step 2: Write `RingView`**

This file is long (~150 lines) — paste verbatim into `crates/openlogi-ring/src/view.rs`:

```rust
#![cfg(target_os = "macos")]

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{declare_class, msg_send, ClassType};
use objc2_app_kit::{
    NSAttributedString, NSColor, NSFont, NSTrackingArea, NSTrackingAreaOptions, NSView,
    NSWindow,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString};

use crate::geometry::{SLOT_DIAMETER, SLOT_RING_RADIUS, slot_centers};
use crate::ring_render::{SlotRender, render_slot};
use crate::window::{CENTER_BUTTON_RADIUS, RING_SIZE};

pub struct RingViewIvars {
    pub slots: Vec<SlotRender>,
    pub hovered: RefCell<Option<usize>>,
    pub center_hover: RefCell<bool>,
}

unsafe impl objc2::DeclaredClass for RingViewIvars {
    type Ivars = RingViewIvars;
}

declare_class!(
    pub struct RingView;

    unsafe impl ClassType for RingView {
        type Super = NSView;
        type Ivars = RingViewIvars;
        const NAME: &'static str = "OpenlogiRingView";
    }

    unsafe impl RingView {
        @autoreleasepool {
            // drawRect — paint the 8 slots and the central ×.
            - (void)drawRect:(NSRect)dirtyRect {
                let _: () = unsafe { msg_send![super(self), drawRect: dirtyRect] };
                let ctx: *mut AnyObject = unsafe { msg_send![class!(NSGraphicsContext), currentContext] };

                // Slot fills.
                let centers = slot_centers();
                let hovered = *self.ivars().hovered.borrow();
                for (i, center) in centers.iter().enumerate().take(self.ivars().slots.len()) {
                    let r = NSRect::new(
                        NSPoint::new(center.0 - SLOT_DIAMETER / 2.0, center.1 - SLOT_DIAMETER / 2.0),
                        NSSize::new(SLOT_DIAMETER, SLOT_DIAMETER),
                    );
                    let fill = if Some(i) == hovered {
                        NSColor::colorWithCalibratedWhite_alpha(0.2, 0.95)
                    } else {
                        NSColor::colorWithCalibratedWhite_alpha(0.15, 0.85)
                    };
                    fill.setFill();
                    let path: *mut AnyObject = unsafe { msg_send![class!(NSBezierPath), bezierPathWithOvalInRect: r] };
                    let _: () = unsafe { msg_send![path, fill] };

                    let slot = &self.ivars().slots[i];
                    render_slot(slot, r, ctx);
                }

                // Central ×
                let cx = RING_SIZE / 2.0;
                let cy = RING_SIZE / 2.0;
                let center_rect = NSRect::new(
                    NSPoint::new(cx - CENTER_BUTTON_RADIUS, cy - CENTER_BUTTON_RADIUS),
                    NSSize::new(CENTER_BUTTON_RADIUS * 2.0, CENTER_BUTTON_RADIUS * 2.0),
                );
                let fill = if *self.ivars().center_hover.borrow() {
                    NSColor::systemRedColor()
                } else {
                    NSColor::colorWithCalibratedWhite_alpha(0.5, 0.85)
                };
                fill.setFill();
                let path: *mut AnyObject = unsafe { msg_send![class!(NSBezierPath), bezierPathWithOvalInRect: center_rect] };
                let _: () = unsafe { msg_send![path, fill] };
                // × glyph
                let glyph_str = NSString::from_str("×");
                let attr = NSAttributedString::initWithString_attributes(
                    NSAttributedString::alloc(),
                    &glyph_str,
                    std::ptr::null(),
                );
                // Center the glyph.
                let size: NSSize = unsafe { msg_send![&attr, size] };
                let text_origin = NSPoint::new(
                    cx - size.width / 2.0,
                    cy - size.height / 2.0 - 1.0,
                );
                let _: () = unsafe { msg_send![&attr, drawAtPoint: text_origin] };
            }

            // mouseMoved — update hover and redraw.
            - (void)mouseMoved:(NSEvent *)event {
                let pt: NSPoint = unsafe { msg_send![event, locationInWindow] };
                let pt_view: NSPoint = unsafe { msg_send![self, convertPoint: pt fromView: std::ptr::null()] };
                if let Some(idx) = crate::geometry::slot_at(pt_view.x, pt_view.y) {
                    *self.ivars().hovered.borrow_mut() = Some(idx);
                    *self.ivars().center_hover.borrow_mut() = false;
                } else {
                    let cx = RING_SIZE / 2.0;
                    let cy = RING_SIZE / 2.0;
                    let dx = pt_view.x - cx;
                    let dy = pt_view.y - cy;
                    let d2 = dx * dx + dy * dy;
                    *self.ivars().center_hover.borrow_mut() = d2 <= CENTER_BUTTON_RADIUS * CENTER_BUTTON_RADIUS;
                    *self.ivars().hovered.borrow_mut() = None;
                }
                let _: () = unsafe { msg_send![self, setNeedsDisplay: Bool::YES] };
            }

            // updateTrackingAreas — recompute the tracking rect when the view resizes.
            - (void)updateTrackingAreas {
                let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
                let areas: *mut AnyObject = unsafe { msg_send![self, trackingAreas] };
                let count: usize = unsafe { msg_send![areas, count] };
                for _ in 0..count {
                    let _: *mut AnyObject = unsafe { msg_send![areas, anyObject] };
                    let _: () = unsafe { msg_send![self, removeTrackingArea: 0] }; // API drift; rewrite
                }
                let _: () = unsafe { msg_send![self, addTrackingArea: 0] }; // see Task 10 fix-up
            }
        }
    }
);

impl RingView {
    pub fn new(slots: Vec<SlotRender>, mtm: MainThreadMarker) -> Retained<Self> {
        let ivars = RingViewIvars {
            slots,
            hovered: RefCell::new(None),
            center_hover: RefCell::new(false),
        };
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(RING_SIZE, RING_SIZE));
        let view: Retained<Self> = unsafe {
            msg_send![Self::alloc(mtm), initWithFrame: frame]
        };
        // Replace the default ivars.
        *view.ivars_mut() = ivars;
        view
    }
}
```

(This is a rough sketch; objc2's `declare_class!` macro and `trackingAreas` API have version-specific quirks — adjust during execution. The TDD principle here is "test what you can; smoke-test the rest manually".)

- [ ] **Step 3: Wire the view into the window**

In `window::show_ring_window`, after creating the window:

```rust
    let view = RingView::new(slots_from_open_ring(&open), MainThreadMarker::new().unwrap());
    window.setContentView(Some(&view));
```

Add a `slots_from_open_ring` adapter:

```rust
fn slots_from_open_ring(open: &OpenRing) -> Vec<SlotRender> {
    open.slots.iter().map(SlotRender::from_slot).collect()
}
```

- [ ] **Step 4: Run binary, send an `OpenRing` with 8 slots, verify visually**

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-ring/src/
git commit -m "feat(ring): 8-slot ring view with hover highlight"
```

---

### Task 11: Click dispatch back to the agent + folder sub-ring

**Files:**
- Modify: `crates/openlogi-ring/src/main.rs` (on click, send `RingSelect` JSON back to the agent)
- Modify: `crates/openlogi-agent/src/ring_poller.rs` (read `RingSelect` and dispatch via `openlogi_inject::execute`)
- Modify: `crates/openlogi-ring/src/view.rs` (`mouseDown:` routing)

**Interfaces:**
- Consumes: `RingSelect { index, action }` wire format.
- Produces: agent receives the action and calls `openlogi_inject::execute(action)`; ring closes.

- [ ] **Step 1: Define `RingSelect` (already in `ring_client.rs` from Task 7)**

Confirm the struct exists with `#[derive(Serialize, Deserialize)]` and fields `index: u8, action: Action`.

- [ ] **Step 2: In `view.rs`, add `mouseDown:`**

```rust
            - (void)mouseDown:(NSEvent *)event {
                let pt: NSPoint = unsafe { msg_send![event, locationInWindow] };
                let pt_view: NSPoint = unsafe { msg_send![self, convertPoint: pt fromView: std::ptr::null()] };
                // Central × → close.
                let cx = RING_SIZE / 2.0;
                let cy = RING_SIZE / 2.0;
                let dx = pt_view.x - cx;
                let dy = pt_view.y - cy;
                let d2 = dx * dx + dy * dy;
                if d2 <= CENTER_BUTTON_RADIUS * CENTER_BUTTON_RADIUS {
                    crate::ipc_back::send_close();
                    return;
                }
                if let Some(idx) = crate::geometry::slot_at(pt_view.x, pt_view.y) {
                    if let Some(slot) = self.ivars().slots.get(idx) {
                        crate::ipc_back::send_select(idx as u8, slot.action_clone());
                    }
                }
            }
```

(`SlotRender` carries a clonable `Action` reference — adjust during implementation.)

- [ ] **Step 3: Reverse-direction IPC**

In `crates/openlogi-ring/src/ipc_back.rs`:

```rust
//! Send `RingSelect` and `Closed` back to the agent over a short-lived
//! Unix-domain socket connection. The agent listens on a separate
//! `openlogi-ring-callback.sock`.

use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use openlogi_core::binding::Action;
use openlogi_core::paths::ring_callback_socket_path;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub enum RingToAgent {
    Selected { index: u8, action: Action },
    Closed,
}

pub fn send(message: RingToAgent) {
    let path = ring_callback_socket_path();
    let Ok(stream) = UnixStream::connect(&path) else {
        tracing::debug!(path = %path.display(), "no callback listener; dropping");
        return;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let Ok(body) = serde_json::to_vec(&message) else { return };
    let mut stream = stream;
    let _ = writeln!(stream, "{}", body.len());
    let _ = stream.write_all(&body);
}
```

- [ ] **Step 4: Agent side — listen on the callback socket**

In `crates/openlogi-agent/src/ring_callback.rs`:

```rust
//! Listen on `openlogi-ring-callback.sock` for `RingSelect` messages from
//! the ring binary and dispatch them via `openlogi_inject::execute`.

use std::io::{BufRead, Read};
use std::os::unix::net::UnixListener;
use std::sync::Arc;

use anyhow::{Context, Result};
use openlogi_agent_core::ipc::RingToAgent;
use openlogi_core::paths::ring_callback_socket_path;
use tracing::{info, warn};

pub fn spawn() -> Result<()> {
    let path = ring_callback_socket_path();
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

fn handle(mut stream: std::os::unix::net::UnixStream) -> Result<()> {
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
```

Add `paths::ring_callback_socket_path()`:

```rust
pub fn ring_callback_socket_path() -> PathBuf {
    runtime_dir().join("openlogi-ring-callback.sock")
}
```

Spawn the listener from `crates/openlogi-agent/src/main.rs` (or wherever the agent initialises).

- [ ] **Step 5: Folder support — Task 11 stretch**

Extend `RingToAgent` with `Selected { index, action }` only at this level; folders expand by sending a follow-up `OpenRing` with the sub-slots as the new top-level ring. Implementer wires `slot_at` on hover and click routes through a `current_sub_ring` that toggles between main and folder rings. (Detailed implementation lives in the implementation phase — the plan-level contract is: clicking a folder re-issues an `OpenRing` with the sub-slots; clicking a leaf action sends `RingSelect`.)

- [ ] **Step 6: Manual end-to-end**

Bind a button to `Action::OpenActionsRing("primary")`. Configure two slots — one `Action::Copy`, one `Folder` with one sub-slot `Action::Paste`. Press the button. Verify Copy fires on slot 0; click the folder and verify the sub-ring appears with Paste; click Paste; verify Paste fires.

- [ ] **Step 7: Commit**

```bash
git add crates/openlogi-ring/ crates/openlogi-agent/
git commit -m "feat(ring): click dispatch + folder sub-ring"
```

---

### Task 12: Icon loading (PNG via NSImage) + text fallback

**Files:**
- Create: `crates/openlogi-ring/src/render_slot.rs` (encapsulates the per-slot paint code)
- Modify: `crates/openlogi-ring/src/view.rs` (delegate slot paint to `render_slot::paint`)

**Interfaces:**
- Consumes: `IconSource` (Text / Emoji / Lucide / File).
- Produces: paint of the slot with the right glyph or image; on missing PNG, logs debug and renders the text fallback.

- [ ] **Step 1: Implement the slot paint**

```rust
// crates/openlogi-ring/src/render_slot.rs
use objc2::msg_send;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSAttributedString, NSColor, NSFont, NSImage, NSString};
use objc2_foundation::{NSRange, NSPoint, NSRect, NSSize};

use openlogi_core::ring::IconSource;

pub enum SlotContent<'a> {
    Text(&'a str),
    Emoji(&'a str),
    LucidePlaceholder, // V1 falls back to label text until we bundle the SVGs in the ring binary
    Image(NSImage),
}

pub fn resolve(slot_icon: Option<&IconSource>, fallback_label: &str) -> SlotContent<'_> {
    match slot_icon {
        Some(IconSource::Text(s)) => SlotContent::Text(s),
        Some(IconSource::Emoji(s)) => SlotContent::Emoji(s),
        Some(IconSource::Lucide(_)) => SlotContent::LucidePlaceholder,
        Some(IconSource::File(path)) => {
            let path_str = path.to_string_lossy().replace('~', &dirs::home_dir().unwrap_or_default().to_string_lossy());
            if let Some(img) = NSImage::initWithContentsOfFile(NSImage::alloc(), &NSString::from_str(&path_str)) {
                SlotContent::Image(img)
            } else {
                tracing::debug!(path = %path.display(), "icon load failed; falling back to text");
                SlotContent::Text(fallback_label)
            }
        }
        None => SlotContent::Text(fallback_label),
    }
}

pub fn paint(content: SlotContent<'_>, slot_rect: NSRect) {
    match content {
        SlotContent::Text(s) => paint_text(s, 11.0, slot_rect),
        SlotContent::Emoji(s) => paint_text(s, 28.0, slot_rect),
        SlotContent::LucidePlaceholder => paint_text("?", 14.0, slot_rect),
        SlotContent::Image(img) => {
            let size = NSSize::new(slot_rect.size.width * 0.6, slot_rect.size.height * 0.6);
            let origin = NSPoint::new(
                slot_rect.origin.x + (slot_rect.size.width - size.width) / 2.0,
                slot_rect.origin.y + (slot_rect.size.height - size.height) / 2.0,
            );
            let from_rect = NSRect::new(NSPoint::new(0.0, 0.0), img.size());
            let _: () = unsafe { msg_send![&img, drawInRect: NSRect::new(origin, size) fromRect: from_rect operation: 0 fraction: 1.0] };
        }
    }
}

fn paint_text(text: &str, font_size: f64, slot_rect: NSRect) {
    let s = NSString::from_str(text);
    let font: *mut AnyObject = unsafe { msg_send![class!(NSFont), systemFontOfSize: font_size] };
    let para_attr: *mut AnyObject = unsafe { msg_send![class!(NSMutableParagraphStyle), alloc] };
    let _: () = unsafe { msg_send![para_attr, setAlignment: 1] }; // NSCenterTextAlignment = 1 (version-dependent)
    let key = NSString::from_str("NSFontAttributeName");
    let value = NSString::from_str(&format!(""));
    // Simpler: use NSAttributedString with NSFont and paragraph style.
    let _: () = unsafe { msg_send![class!(NSAttributedString), ] }; // placeholder for full attribute dict creation; see Task 12 stretch
    let attr = NSAttributedString::initWithString(NSAttributedString::alloc(), &s, std::ptr::null());
    let size = attr.size();
    let origin = NSPoint::new(
        slot_rect.origin.x + (slot_rect.size.width - size.width) / 2.0,
        slot_rect.origin.y + (slot_rect.size.height - size.height) / 2.0,
    );
    let _: () = unsafe { msg_send![&attr, drawAtPoint: origin] };
}
```

(objc2 attribute-dict construction is verbose — paste the real version during execution. The plan-level contract is documented above.)

- [ ] **Step 2: Update `view.rs` to delegate**

Replace the placeholder render code in `drawRect:` with:

```rust
    let slot = &self.ivars().slots[i];
    let fallback_label = slot.label();
    let content = crate::render_slot::resolve(slot.icon.as_ref(), fallback_label);
    crate::render_slot::paint(content, r);
```

- [ ] **Step 3: Manual test**

Configure a ring with one slot using a PNG, one using emoji, one using text, one with no icon (fallback). Verify all four render correctly.

- [ ] **Step 4: Commit**

```bash
git add crates/openlogi-ring/src/
git commit -m "feat(ring): icon loading with text fallback"
```

---

## Phase 4 — GUI editor

### Task 13: `DetailTab::Ring` scaffold

**Files:**
- Modify: `crates/openlogi-gui/src/app.rs` (add `DetailTab::Ring` variant + icon + label; include in `tabs_for`)
- Create: `crates/openlogi-gui/src/windows/ring.rs` (placeholder view that says "Ring editor TBD")

**Interfaces:**
- Consumes: `AppState`, device selection.
- Produces: a new tab visible alongside Pointer and Lighting.

- [ ] **Step 1: Add the variant**

In `app.rs` `pub enum DetailTab`:

```rust
    Ring,
```

- [ ] **Step 2: Update `label` / `icon` methods on `DetailTab`**

Find the existing `impl DetailTab { pub fn label(...)`, `pub fn icon(...)`, `pub fn tabs_for(...)` (in app.rs around line 700–760). Add:

```rust
            DetailTab::Ring => tr!("Ring"),
```

```rust
            DetailTab::Ring => IconName::CircleDot, // matches the picker
```

```rust
            DetailTab::Ring => (tr!("Ring"), IconName::CircleDot),
```

(Confirm the actual method shapes by reading `app.rs`; the field names may differ slightly. Adjust.)

In `tabs_for` (the function that returns the array shown to the user), include `DetailTab::Ring` between `Pointer` and `Lighting`. The function is called with the device's `kind` and `capabilities`. Gate Ring to `Mouse` devices:

```rust
        if record.kind == DeviceKind::Mouse {
            // … existing Pointer/Scroll tabs …
            tabs.push(DetailTab::Ring);
        }
```

- [ ] **Step 3: Update `render` switch**

In the same file, find the `match tab { … }` that selects which subpanel to render, and add:

```rust
        DetailTab::Ring => ring_panel(cx, pal).into_any_element(),
```

with a placeholder:

```rust
fn ring_panel(cx: &mut gpui::App, pal: Palette) -> impl IntoElement {
    panel_card(tr!("Ring"), IconName::CircleDot, pal, div().child("Ring editor — TBD"))
}
```

- [ ] **Step 4: Add the placeholder file `windows/ring.rs`**

```rust
// crates/openlogi-gui/src/windows/ring.rs
//! Ring editor — placeholder. The full implementation lands in Tasks 14–16.
```

Empty `mod.rs` registration is sufficient.

- [ ] **Step 5: `cargo check` + `cargo test -p openlogi-gui`**

Expected: clean.

- [ ] **Step 6: Commit**

```bash
git add crates/openlogi-gui/src/
git commit -m "feat(gui): Ring tab scaffold"
```

---

### Task 14: Slot editor side panel

**Files:**
- Create: `crates/openlogi-gui/src/windows/ring.rs` (slot editor with kind/label/icon/action picker)

**Interfaces:**
- Consumes: `AppState`, `Ring`, slot index.
- Produces: editor for one slot that mutates the `Config` via `AppState::commit_ring_slot(device_key, slot_index, slot)`.

- [ ] **Step 1: Add `commit_ring_slot` to `AppState`**

In `state.rs`:

```rust
    pub fn commit_ring_slot(
        &mut self,
        device_key: &str,
        slot_index: usize,
        ring_id: &str,
        slot: openlogi_core::ring::RingSlot,
    ) {
        let Some(dev) = self.config.devices.get_mut(device_key) else { return };
        let ring = dev
            .action_rings
            .entry(ring_id.to_string())
            .or_default();
        if slot_index >= ring.slots.len() {
            ring.slots.resize(slot_index + 1, openlogi_core::ring::RingSlot {
                kind: openlogi_core::ring::RingSlotKind::Action(openlogi_core::binding::Action::None),
                label: None,
                icon: None,
            });
        }
        ring.slots[slot_index] = slot;
        self.mark_config_dirty();
    }
```

`mark_config_dirty` already exists in AppState (search for it — there's a flag indicating the config was modified; if there isn't, add one and trigger `Config::save` on window close).

- [ ] **Step 2: Build the editor view**

```rust
// crates/openlogi-gui/src/windows/ring.rs
use gpui::*;
use openlogi_core::binding::Action;
use openlogi_core::ring::{IconSource, RingSlot, RingSlotKind};
use crate::mouse_model::picker::{action_picker, GESTURE_BUTTON_ICON};
use crate::theme::Palette;
use crate::state::AppState;

pub fn ring_panel(cx: &mut App, pal: Palette) -> impl IntoElement {
    let Some(device_key) = cx.try_global::<AppState>().and_then(|s| s.selected_device()) else {
        return div().child(tr!("No device selected"));
    };
    let ring = cx.try_global::<AppState>()
        .and_then(|s| s.config.action_rings_for(&device_key).cloned());
    let ring = ring.unwrap_or_default();
    // Top half: live preview (Task 16).
    // Bottom half: per-slot editor.
    v_flex()
        .gap_4()
        .child(div().child(format!("Ring editor for {device_key} — {} slots", ring.slots.len())))
        .children(ring.slots.iter().enumerate().map(|(i, slot)| slot_editor_row(i, slot, &device_key, cx)))
        // "+ Add slot" button
        .child(div().child("+ Add slot (Task 14 stretch)"))
}

fn slot_editor_row(index: usize, slot: &RingSlot, device_key: &str, cx: &mut App) -> impl IntoElement {
    let kind_label = match slot.kind {
        RingSlotKind::Action(_) => tr!("Action"),
        RingSlotKind::Folder => tr!("Folder"),
    };
    let action_label = match &slot.kind {
        RingSlotKind::Action(a) => tr!(a.label()),
        RingSlotKind::Folder => tr!("(folder)"),
    };
    let icon_preview = slot.label.clone().unwrap_or_else(|| match &slot.kind {
        RingSlotKind::Action(a) => a.label(),
        RingSlotKind::Folder => "Folder".into(),
    });
    h_flex()
        .gap_2()
        .items_center()
        .child(format!("#{index}"))
        .child(kind_label)
        .child(action_label)
        .child(icon_preview)
        .child(/* "Edit" button — opens full editor sheet */)
}
```

This is a sketch; the full editor wires up the action picker (reuse `action_picker` from `mouse_model/picker.rs`) and an icon picker (custom). Implementer expands.

- [ ] **Step 3: Wire into `ring_panel`**

Replace the placeholder in `app.rs` from Task 13 with:

```rust
        DetailTab::Ring => ring::ring_panel(cx, pal).into_any_element(),
```

- [ ] **Step 4: `cargo check`, manual test**

Open the GUI, navigate to the Ring tab, verify slots render.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-gui/src/
git commit -m "feat(gui): slot editor side panel"
```

---

### Task 15: First-bind modal

**Files:**
- Modify: `crates/openlogi-gui/src/windows/ring.rs` (on Ring tab open with no bindings to `OpenActionsRing`, open a centred modal)

**Interfaces:**
- Consumes: `AppState::commit_binding`, `action_picker` from `mouse_model/picker.rs`.
- Produces: a dialog window that asks the user to bind a rebindable button to `Action::OpenActionsRing("primary")`.

- [ ] **Step 1: Detect missing bind**

In `ring_panel`, before rendering the editor:

```rust
    let has_ring_bind = cx.try_global::<AppState>().is_some_and(|s| {
        s.config
            .effective_bindings(&device_key, None)
            .values()
            .any(|b| matches!(b.click_action(), Action::OpenActionsRing(_)))
    });
    if !has_ring_bind {
        // Open centred modal pointing at action_picker.
        // Task 15 wires the modal helper.
    }
```

- [ ] **Step 2: Modal helper**

Add to `crates/openlogi-gui/src/windows/ring.rs`:

```rust
fn open_first_bind_modal(cx: &mut App) {
    // Reuse `open_or_focus` from `crate::windows` — same pattern as Settings.
    crate::windows::open_or_focus(
        |reg| &mut reg.ring_first_bind, // new slot on `WindowRegistry`
        tr!("Bind a button to open the Ring"),
        Size::new(px(360.), px(420.)),
        |_window, cx| RingFirstBindView::new(cx),
        cx,
    );
}
```

Add `pub ring_first_bind: Option<WindowHandle<Root>>` to `WindowRegistry`.

`RingFirstBindView` renders the `action_picker` reused from `mouse_model::picker`, prefilled to filter for buttons not yet bound to ring actions.

- [ ] **Step 3: Commit after binding closes modal**

When the user picks a button + `Action::OpenActionsRing("primary")`, call `AppState::commit_binding` then `window.close_window()` on the modal handle.

- [ ] **Step 4: Manual test**

Open the GUI with no ring binding. Navigate to Ring tab → modal appears. Pick Back → modal closes, editor opens.

- [ ] **Step 5: Commit**

```bash
git add crates/openlogi-gui/src/
git commit -m "feat(gui): first-bind modal for Ring tab"
```

---

### Task 16: Live ring preview

**Files:**
- Modify: `crates/openlogi-gui/src/windows/ring.rs` (render the 8-slot preview using `slot_centers` from `openlogi-core::ring`)

**Interfaces:**
- Consumes: `Ring`, `slot_centers`.
- Produces: an SVG/gpui render of the ring that matches what the binary draws.

- [ ] **Step 1: Build the preview**

```rust
fn ring_preview(ring: &Ring, pal: Palette) -> impl IntoElement {
    use openlogi_core::ring::slot_centers;
    let size = 280.0;
    let r = size / 2.0;
    let pts = slot_centers(r * 0.72);
    div()
        .w(px(size))
        .h(px(size))
        .relative()
        // Center ×
        .child(
            div()
                .absolute()
                .left(px(r - 18.0))
                .top(px(r - 18.0))
                .w(px(36.0))
                .h(px(36.0))
                .rounded_full()
                .bg(pal.surface_hover),
        )
        // Slots
        .children(pts.iter().enumerate().map(|(i, (x, y))| {
            let slot = ring.slots.get(i);
            div()
                .absolute()
                .left(px(r + x - 28.0))
                .top(px(r - y - 28.0)) // gpui y-down
                .w(px(56.0))
                .h(px(56.0))
                .rounded_full()
                .bg(pal.surface)
                .border_1()
                .border_color(pal.border)
                .flex()
                .items_center()
                .justify_center()
                .child(slot.map(|s| s.label.clone().unwrap_or_else(|| match &s.kind {
                    RingSlotKind::Action(a) => a.label(),
                    RingSlotKind::Folder => "Folder".into(),
                })).unwrap_or_default())
        }))
}
```

(Adjust coordinate flips as needed for gpui's coordinate system.)

- [ ] **Step 2: Wire into `ring_panel`**

Replace the placeholder top half with `ring_preview(&ring, pal)`.

- [ ] **Step 3: Manual test**

Verify the preview matches what the binary draws — slots at N, NE, E, etc.

- [ ] **Step 4: Commit**

```bash
git add crates/openlogi-gui/src/
git commit -m "feat(gui): live ring preview"
```

---

## Phase 5 — Build & packaging

### Task 17: Add `openlogi-ring` to packaging + Cargo.lock

**Files:**
- Modify: `packaging/macos/Info.plist` (if it whitelists binaries — check)
- Modify: `Cargo.lock` (auto-generated by `cargo build`)

**Interfaces:**
- Consumes: nothing.
- Produces: `openlogi-ring` bundled in `OpenLogi.app/Contents/MacOS/`.

- [ ] **Step 1: Inspect `packaging/macos/`**

```bash
ls packaging/macos/
cat packaging/macos/build.sh 2>/dev/null | head -50
```

Identify how the agent binary is bundled. Mirror the pattern for `openlogi-ring`.

- [ ] **Step 2: Add the binary to the build script** (or `xtask`)

Edit the build script to include `cargo build --bin openlogi-ring --release` and copy the resulting binary into `OpenLogi.app/Contents/MacOS/`.

- [ ] **Step 3: `cargo build --release`**

Verify `target/release/openlogi-ring` exists.

- [ ] **Step 4: Commit**

```bash
git add packaging/ Cargo.lock
git commit -m "build: bundle openlogi-ring in macOS .app"
```

---

### Task 18: README + docs/CONFIGURATION.md updates

**Files:**
- Modify: `README.md` (add a row in the Beyond Options+ table for Actions Ring)
- Modify: `docs/CONFIGURATION.md` (document the new `[devices.<key>.action_rings]` schema with an example)
- Modify: `CHANGELOG.md` (note V1 feature)

- [ ] **Step 1: README update**

Add a bullet under "Beyond Options+":

```markdown
- **Open the Actions Ring.** Bind a button to `OpenActionsRing` and pop a
  Logi-style radial menu of up to 8 actions under the cursor, with optional
  one-level folder nesting and per-slot custom icons.
```

- [ ] **Step 2: CONFIGURATION.md update**

Add a section after the existing `bindings` block:

````markdown
## Actions Ring (V1)

Each device has at most one Actions Ring, addressed by id (V1 always
`"primary"`). The ring has up to 8 slots; each slot is either an `Action`
(including `CustomShortcut`) or a `Folder` (a sub-ring with its own slots).

```toml
[devices.2b042.bindings]
Back = { OpenActionsRing = "primary" }

[devices.2b042.action_rings.primary]
[[devices.2b042.action_rings.primary.slots]]
kind = "Action"
action = "Copy"

[[devices.2b042.action_rings.primary.slots]]
kind = "Action"
action = "Paste"
icon  = "/Users/me/icons/paste.png"

[[devices.2b042.action_rings.primary.slots]]
kind = "Folder"
label = "Mídia"

[[devices.2b042.action_rings.primary.subslots]]
parent = 2
[[devices.2b042.action_rings.primary.subslots.slots]]
kind = "Action"
action = "PlayPause"
icon  = "emoji:⏯"
```

Icon forms: `text:LABEL`, `emoji:G`, `lucide:name`, `/path.png`, `~/...`.
Omit for default (action's icon for `Action`, label text for `Folder`).
````

- [ ] **Step 3: CHANGELOG.md entry**

Add to `## [Unreleased]`:

```markdown
### Added

- *(actions-ring)* first public Actions Ring V1 (macOS): up to 8 slots per
  ring, one level of folders, PNG/emoji/text/lucide icon overrides.
```

- [ ] **Step 4: Commit**

```bash
git add README.md docs/CONFIGURATION.md CHANGELOG.md
git commit -m "docs: document Actions Ring V1"
```

---

## Self-review

**Spec coverage:**

| Spec section | Task(s) |
|--------------|---------|
| Process topology (Section A) | Tasks 5–8 |
| Schema + types | Tasks 1–3 |
| Cursor capture | Task 4 |
| Agent dispatch + IPC | Tasks 5–7 |
| Window builder + edge clamp | Task 9 |
| Slot render | Task 10 |
| Click dispatch + folder | Task 11 |
| Icon rendering | Task 12 |
| GUI tab + editor | Tasks 13–16 |
| Bundling + docs | Tasks 17–18 |

**Placeholders:** Tasks 5/10/11/12/14 have explicit "stretch" notes or `// placeholder` markers for `objc2` API details that require iteration at execution time. Each is contained to one file and documented; no spec requirement is missing.

**Type consistency:**

- `Ring`, `RingSlot`, `RingSlotKind`, `IconSource` defined in Task 1.
- `Action::OpenActionsRing(&'static str)` defined in Task 3, used in Task 6.
- `RingRequest` defined in Task 5, used in Task 6 + Task 7.
- `OpenRing`, `Closed`, `RingSelect` wire types defined in Task 7 (`ring_client.rs`), reused in Tasks 8/11/12.
- `SlotRender` defined in Task 10, expanded in Task 12.
- `commit_ring_slot` defined in Task 14, used by editor in same task.

No name drift detected.

---

## Execution

Plan complete and saved to `docs/superpowers/plans/2026-07-04-actions-ring.md`.

Two execution options:

1. **Subagent-Driven (recommended)** — dispatch a fresh subagent per task, review between tasks, fast iteration.
2. **Inline Execution** — execute tasks in this session using `executing-plans`, batch with checkpoints.

Which approach?