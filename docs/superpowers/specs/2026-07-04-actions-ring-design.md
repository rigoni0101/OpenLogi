# OpenLogi Actions Ring (V1) — Design

Date: 2026-07-04
Scope: macOS first. Cross-platform notes documented but not implemented in V1 unless the codebase already carries the support (`openlogi-inject` is cross-platform, so the dispatch side stays free).

## Summary

Add to OpenLogi an Actions Ring equivalent to Logitech Options+ for the MX Master line: when the user presses a physical button bound to `Action::OpenActionsRing("primary")`, a borderless, always-on-top, transparent floating window opens, centered on the cursor, with up to 8 circular slots arranged like a compass (N, NE, E, …) and a central "×" cancel button. Each slot is either a `Folder` (opens the sub-ring — up to 8 sub-slots) or an `Action` (executes one of the existing 41 actions, including `CustomShortcut`). Clicking a slot fires / opens it; clicking the ×, pressing ESC, or re-pressing the trigger button closes it. Slot label defaults to `action.label()`, overridable per slot; slot icon defaults to the action's icon, overridable per slot (PNG path, emoji, lucide glyph name, or text — broken/scaled into the slot circle when no icon is provided).

## Process topology

```
   [physical button]
        │
        ▼  CGEventTap
  ┌──────────────────┐                ┌──────────────────────┐
  │  openlogi-agent  │   tarpc RPC    │  openlogi-gui       │
  │  (resident)      │ ◄─────────────►│  (on-demand)        │
  │                  │                │  - mouse model      │
  │  hook_runtime.rs │                │  - action picker    │
  │                  │  new socket    │  - ring editor tab  │
  │  dispatch_action │ ─────────►     │                      │
  └────────┬─────────┘                └──────────────────────┘
           │  Unix-domain socket (openlogi-ring.sock)
           ▼
  ┌──────────────────┐
  │ openlogi-ring    │  NSWindow borderless, always-on-top, transparent
  │ (new binary)     │  8 slots + central ×, AppKit/objc2
  └──────────────────┘
```

## Crates

| Crate | Change |
|-------|--------|
| `openlogi-core` | New module `ring.rs` (`Ring`, `RingSlot`, `RingSlotKind`, `IconSource`) + new variant `Action::OpenActionsRing(String)` (frozen name; `String` because `Action` is serde-untagged and the existing `Binding`/`RawDeviceConfig`/`RoundtripWrapper` wrappers all carry `Action` by value — a borrowed `&'static str` payload would force `Deserialize<'static>` and break every wrapper) + helper `geometry::slot_centers(radius, n=8)` reused by Core / Ring binary / GUI. `Config` gains `action_rings: BTreeMap<String, Ring>` per `DeviceIdentity`. |
| `openlogi-agent-core` | `dispatch_action` recognises `OpenActionsRing` → writes to the ring-binary socket. `MouseEvent::Button` carries cursor coordinates on macOS (read from `CGEvent.location` in `translate`). |
| `openlogi-agent` (macOS) | New `ring_client` module (socket client + LaunchServices spawn helper). |
| `openlogi-gui` | New `DetailTab::Ring` (always visible for mouse devices), `ring_editor` view + slot editor + first-bind modal. |
| `openlogi-ring` **(new binary)** | AppKit/objc2 binary. Unix-socket listener + NSWindow + custom NSView. Estimated ~600–900 lines. |

## TOML schema

```toml
schema_version = 2

[devices.2b042]

# Button binding — Action serializes untagged, so OpenActionsRing becomes a table
[devices.2b042.bindings]
Back = { OpenActionsRing = "primary" }
GestureButton = "VolumeUp"

# Ring — id is fixed as "primary" in V1
[devices.2b042.action_rings.primary]

[[devices.2b042.action_rings.primary.slots]]
kind = "Action"
action = "Copy"
label = "Copiar"             # optional
icon  = "text:Copy"          # optional: text: | emoji: | lucide:name | /path | ~/path

[[devices.2b042.action_rings.primary.slots]]
kind = "Action"
action = "Paste"
icon  = "/Users/me/icons/paste.png"

[[devices.2b042.action_rings.primary.slots]]
kind = "Folder"
label = "Mídia"
icon  = "emoji:🎵"

[[devices.2b042.action_rings.primary.subslots]]
parent = 2                   # 0-based index of the parent slot in `slots`
[[devices.2b042.action_rings.primary.subslots.slots]]
kind = "Action"
action = "PlayPause"
icon  = "emoji:⏯"

# ... up to 5 sub-slots per folder; up to 8 slots in the main ring
```

**Schema rules:**

- `slots` accepts up to 8 entries; 9+ → warning logged, extras ignored.
- `subslots` is keyed by `parent` (0-based). `parent` must point at a `kind = "Folder"` slot. Folders do not nest further.
- `icon` forms:
  - `text:LABEL` — plain text, word-broken and scaled into the slot circle
  - `emoji:G` — unicode glyph (rendered in the system emoji font)
  - `lucide:name` — one of the existing `action-icons/*.svg` names
  - `/abs/path.png` or `~/...` — PNG loaded via `NSImage(contentsOfFile:)`
  - absent — falls back to `action_icon_path()` for `Action`, or the slot `label` (text) for `Folder`.
- `label` optional. Default = `action.label()` for `Action`, `"Folder"` otherwise.
- The new `OpenActionsRing` variant is **frozen** alongside every other `Action` variant (the stability contract in `binding.rs:343`). Future per-app support (V2) does **not** require migration: it adds a separate `per_app_action_rings` table without changing this base.

## Rust structure (`openlogi-core/src/ring.rs`)

```rust
pub struct Ring { pub slots: Vec<RingSlot>, pub sub: BTreeMap<u8, Vec<RingSlot>> }
pub struct RingSlot { pub kind: RingSlotKind, pub label: Option<String>, pub icon: Option<IconSource> }
pub enum RingSlotKind { Action(Action), Folder }
pub enum IconSource { Text(String), Emoji(String), Lucide(String), File(PathBuf) }

/// 0 = north, clockwise in 45° steps. Always returns 8 slots.
pub fn slot_centers(radius: f32) -> [(f32, f32); 8] { /* ... */ }

impl Ring {
    pub fn slot_at_angle(&self, theta_deg: f32) -> Option<&RingSlot> {
        let idx = (((theta_deg + 22.5).rem_euclid(360.0)) / 45.0) as usize;
        self.slots.get(idx)
    }
}
```

`openlogi-core` continues to add **no new dependencies** — only `serde`, `toml`, std types. All IO lives in `openlogi-ring` (PNG loading) and the GUI (asset path resolution).

## Trigger flow

1. **Hook**: `MouseEvent::Button { id, pressed }` gains an optional `cursor: (f64, f64)` field (read from `CGEvent.location` in `translate`, macOS-only). Cost: two `objc_msgSend` calls per press — acceptable.
2. **Hook callback**: if `id` is rebindable and `pressed`, resolve the action via the existing `hook_runtime` path. If the action is `Action::OpenActionsRing(id)`, **do not** call `dispatch_action`; instead, enqueue a `RingRequest { device_key, ring_id, x, y }` on a `crossbeam::channel` (or `Arc<Mutex<VecDeque<RingRequest>>>`). The CGEventTap callback stays lock-light — that is the freeze-hazard rule already documented in `macos.rs:519`.
3. **Poller in the agent**: a `tokio::spawn` task drains the channel and writes to the ring socket. If the socket is missing, spawn `openlogi-ring` via LaunchServices (`open -g -n /Applications/OpenLogi.app/Contents/MacOS/openlogi-ring`) and retry the connect 3× with 200 ms backoff. Final failure logs and silently no-ops — bind still works as "do nothing", but no dangling triggers.

## Ring window (`openlogi-ring` binary)

**Client (openlogi-agent):**

```rust
// crates/openlogi-agent/src/ring_client.rs
pub struct RingClient { /* socket stream + serializer */ }
impl RingClient {
    pub async fn open(&self, req: RingRequest) -> Result<(), RingError>;
}
```

**Server (openlogi-ring):**

```rust
// crates/openlogi-ring/src/main.rs
fn main() -> Result<()> {
    let listener = UnixListener::bind(socket_path())?;
    loop {
        let (stream, _) = listener.accept()?;
        spawn(handle_client(stream));   // receive OpenRing, open NSWindow, process clicks, close
    }
}
```

**NSWindow configuration:**

- `styleMask = .borderless`
- `level = .floating` — above all docks/menus/bars, below only system overlays
- `isOpaque = false`
- `backgroundColor = .clear()`
- `ignoresMouseEvents = false`
- `hasShadow = false`
- `collectionBehavior = [.fullScreenAuxiliary, .stationary, .moveToActiveSpace]`
- Size: fixed 320×320 pt (outer radius 158 pt; slot circle inner radius 88 pt; central × 36 pt)

**Layout of the 8 slots:** North = 12 o'clock, NE = 1:30, E = 3 o'clock, … clockwise in 45° steps. Each slot is a circular subview 56 pt diameter; slot fill = `colorWithAlpha:0.85` dark gray (light mode) / white-15 (dark mode); hover → 2 pt accent-blue border + 1.06× scale.

**Text rendering:** system font 11 pt (small caps for label mode) or emoji glyph 28 pt centered for `IconSource::Emoji`. `NSAttributedString` measured inside the slot — if the text is wider than the slot, scale down with `min(1, slotW / textW)`. Word-break before truncating with `…`.

**Icons:** `NSImage(contentsOfFile:)` for `IconSource::File`. Failed decode (invalid path, unsupported format) → automatic fallback to `text:<label>`. Logged at debug level, not warning.

**Central ×:** circular 36 pt subview with `×` (glyph U+00D7) at 20 pt centered. Hover → accent-red + 1.10× scale. Click → `dismiss(reason: .cancel)`.

**Tooltip:** appears on `mouseEntered` to a slot, with a 250 ms delay via the `NSTrackingArea` option `.delay_mouseEntered` plus `.activeInKeyWindow, .mouseEnteredAndExited, .mouseMoved`. A subview with the label text is shown on enter and removed on exit. We do not use `NSWindow.toolTip` — its styling is too limited.

## Hit-test and click flow

`NSView.mouseDown:` computes `(x, y)` in view-local coordinates, then:

1. If `distance from center ≤ 18 pt` → central × → close.
2. Otherwise compute `θ = atan2(dy, dx)` → degrees in [0, 360) where north = 0 and angles grow clockwise. Slot = `((θ + 22.5) mod 360) / 45 → 0..7`.
3. If the slot is a `Folder` → animate the inner ring expanding: parent slot fades out, sub-slots fade in staggered by 30 ms each. The main ring stays open behind.
4. If the slot is an `Action` → send `RingSelect { index, action }` back to the agent over the socket, then close the ring.

`mouseMoved:` updates `hoveredIndex` (redraws). Clicks outside the window are **not** intercepted — with a borderless transparent Cocoa window, clicks that miss the window go straight through to whatever app is behind. Closing therefore happens via central ×, ESC, or a re-press of the trigger button (re-press is caught by the agent and routed as `RingRequest::Close`, since the ring window does not own the hook).

`keyDown:` ESC → `dismiss(reason: .cancel)`.

## Edge-of-screen handling

On `windowDidBecomeKey`, look up the screen that contains the cursor (`NSScreen.screens` + `mouseLocation`). Compute the ring rect centred at `(x, y)` with the fixed 320×320 size. If it overflows the screen on any axis, **shift the centre** so the entire ring fits inside the screen, keeping the size. No resize, no angle inversion — the cursor may end up off-centre inside the ring; this matches Logitech's behaviour. `setFrameOrigin` before `orderFront`.

## Closure

- Reasons tracked: `Selected | SubOpened | Cancelled`. Logged in the ring binary; `Closed {}` ack sent back to the agent (no payload — just a coordination ack so the agent can flush its request queue).
- After `Closed`, the binary calls `NSApp.terminate(nil)` **after 800 ms** of idle (idle timer), so a double-tap of the trigger button does not require a respawn.

## IPC messages (serde_json on the Unix socket)

- `OpenRing { slots: Vec<RingSlotWire>, sub: BTreeMap<u8, Vec<RingSlotWire>>, x: f64, y: f64 }`
- `RingSelect { index: usize, action: Action }` (ring → agent)
- `Closed {}` (cleanup ack)

`Action` in `RingSelect` is re-serialised by the ring back to the agent, which already knows how to inject (`openlogi_inject::execute`). The ring binary therefore imports no platform-specific synthesis code — only sends the action back.

## GUI: ring picker

1. **New `DetailTab::Ring`** — always present, conditional on the selected device being a mouse (MX Master, MX Master 3S, MX Master 4, etc).
2. **If no button is bound to `OpenActionsRing`**: opening the tab shows a centred modal (`cx.open_window` with `WindowKind::Dialog`, modal = true, attached to the main window) holding the standard `action_picker` pointed at rebindable buttons. Submit closes the modal and updates `AppState::commit_binding(btn, Action::OpenActionsRing("primary"))`. After this the user lands on the full editor.
3. **If a binding already exists**: full editor with:
   - Circular preview in gpui (reuses `slot_centers` from `openlogi-core`), showing 8 slots + the central ×, drag-and-drop to reorder.
   - Side panel: editor for the hovered/selected slot (kind, label, icon, action picker).
   - "Add sub-slot" button visible only for `Folder` slots.
4. **Position:** `DetailTab::Ring` is an item in the `tabs_for()` array returned by `app.rs`, with `label = tr!("Ring")`, `icon = ring`. Sits between Pointer and Lighting.

## Validations / tests

**Unit tests in `openlogi-core::ring`:**

- `slot_centers(1.0)` returns 8 equidistant points, first = `(0, -1)` (north), step 45°.
- `slot_at_angle(0)` → index 0; `slot_at_angle(45)` → 1; `slot_at_angle(360)` → 0.
- Serde round-trip of `Ring` with a `Folder` + `sub_slots` + `IconSource::File`.

**In `openlogi-agent-core`:**

- `dispatch_action` on `Action::OpenActionsRing("primary")` enqueues the `RingRequest` and does **not** call `openlogi_inject::execute`.
- `ring_launcher` helper is a no-op if the socket already exists (no duplicate spawn).

**In `openlogi-ring`:**

- Manual smoke test: `cargo run --bin openlogi-ring -- --test` reads a TOML from stdin and prints the geometry of the slots. No NSWindow involved.

**Snapshot-style (no live GPUI):** `examples/ring_render.rs` in `openlogi-ring` renders to PNG via `core-graphics`, without NSWindow.

## Edge cases handled

- Cursor on a screen edge: ring centred on cursor, shifted so the whole ring fits inside (`clamp`).
- Empty folder: slot still renders; hover shows tooltip "Empty folder"; click is a no-op (no close).
- Ring with zero slots: log and close immediately.
- Invalid TOML (ring parse fails): `Config::load_or_default` swallows it as today; the ring stays absent, other bindings still work.
- Socket unavailable: ring binary spawns; if spawn fails (sandbox, code-signing), `NSAlert` appears via the GUI in the agent's error callback.

## Out of scope for V1

- Windows + Linux (cross-platform `openlogi_inject` already exists — porting the `ring` binary is the only remaining work).
- Per-app rings (schema already structured to extend in V2).
- Open / close animations beyond a 120 ms fade in/out.
- Custom key-combo to open the ring (already covered by `CustomShortcut` action).
- Drag-and-drop of files onto the icon picker (V1 is a simple file picker only).

## Definition of done

- [ ] `cargo build --workspace` clean, no new warnings.
- [ ] `./target/release/openlogi-ring` accepts `OpenRing` on the socket and opens the NSWindow.
- [ ] Sample TOML round-trips through `Config::save` and reloads identically.
- [ ] A physical button bound to `OpenActionsRing("primary")` opens the ring at the cursor.
- [ ] Clicking a slot fires `openlogi_inject::execute(action)`.
- [ ] Clicking × / pressing ESC / re-pressing the trigger button closes the ring.
- [ ] Clicking a `Folder` slot opens the sub-ring without closing the main ring behind.
- [ ] Cursor at `(100, 100)` (a corner): the ring clamps so its full 320×320 fits inside the screen with no visible cut-off.
- [ ] GUI Ring tab first-bind modal works and, after binding, lands in the full editor.
- [ ] Unit-test suite and smoke test pass.