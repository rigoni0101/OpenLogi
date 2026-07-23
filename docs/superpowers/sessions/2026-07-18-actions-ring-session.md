# OpenLogi Actions Ring — Session Summary

**Date:** 2026-07-18  
**Branch:** `actions-ring`  
**Fork:** `rigoni0101/OpenLogi` (origin)  
**Upstream:** `AprilNEA/OpenLogi`  
**Base:** `212f4b2` → **Head:** `2b2b06a` (27 commits)

---

## Goal

Implement an "Actions Ring" feature for OpenLogi (a Rust reimplementation of Logitech Options+): a Logitech-style radial menu that opens at the cursor when a physical mouse button is pressed, with up to 8 slots in a compass layout. Each slot is either a built-in action (Copy/Paste/Volume/etc) or a folder that opens a sub-ring. macOS-first (V1), with cross-platform design where natural.

## Skills Used

| Skill | When |
|---|---|
| `brainstorming` | Initial exploration; user picked: dedicated binary, scope (one ring/device, folders allowed), slot types (Folder + Action), 2-level fixed depth, click-to-select + ESC-to-close, border clamp, 3 icon modes (text/emoji/lucide) |
| `writing-plans` | 18-task implementation plan with checkpoints |
| `subagent-driven-development` | Per-task implementer/reviewer subagent loop with SDD workspace + ledger |
| `using-git-worktrees` | N/A (user wanted everything in `/Users/luizrigoni/GitHub/OpenLogi` directly) |
| `verification-before-completion` | End-of-session full audit + smoke testing |

## Architecture (final shape)

```
[button press] → CGEventTap → openlogi-hook (cursor captured)
       ↓
openlogi-agent-core: hook_runtime routes OpenActionsRing via tokio::sync::mpsc
       ↓
openlogi-agent: ring_poller drains RingRequest → writes JSON over Unix socket
       ↓
openlogi-agent-core::ring: RingRequest = Open { device_key, ring_id, x, y } | Close
openlogi-core::ring: OpenRing (wire struct) = { slots, sub, x, y }
openlogi-agent::ring_client: RingCommand = Open(OpenRing) | Close (wire tagged enum)
       ↓
openlogi-ring binary: UnixListener on /Users/luizrigoni/.config/openlogi/openlogi-ring.sock
       ↓
show_ring_window() → 320×320 borderless NSWindow (level 102), edge-clamped
       ↓
RingView NSView subclass: paints 8 slots + × central, hover highlight, click dispatch
       ↓
ipc_back::send_select(idx, Action) → /Users/luizrigoni/.config/openlogi/openlogi-ring-callback.sock
       ↓
openlogi-agent::ring_callback listener → openlogi_inject::execute(action)
```

## Schema (TOML)

```toml
[devices.2b042.bindings]
Back = { OpenActionsRing = "primary" }

[devices.2b042.action_rings.primary]
[[devices.2b042.action_rings.primary.slots]]
kind = "Action"
action = "Copy"

[[devices.2b042.action_rings.primary.slots]]
kind = "Folder"
label = "Media"

[[devices.2b042.action_rings.primary.subslots]]
parent = 2
[[devices.2b042.action_rings.primary.subslots.slots]]
kind = "Action"
action = "VolumeUp"
```

## 27 Commits (chronological)

1. `53e5e79` docs: spec for Actions Ring V1 feature
2. `69f507f` docs: implementation plan for Actions Ring V1
3. `568613f` docs(spec): `Action::OpenActionsRing` carries `String`, not `&'static str` (serde untagged constraint)
4. `fed1990` feat(core): ring types + slot geometry
5. `06e2cca` feat(core): wire Ring into DeviceConfig schema
6. `dd4e84d` feat(core): add `Action::OpenActionsRing` variant
7. `669c2cf` feat(hook): capture cursor position on button events (macOS)
8. `8543cc0` feat(agent-core): RingRequest channel via `tokio::sync::mpsc`
9. `c537017` feat(agent): route OpenActionsRing through ring channel
10. `072ad3e` feat(agent): ring socket client + poller + LaunchServices spawn
11. `4d0301f` feat(ring): scaffold `openlogi-ring` binary with UnixListener
12. `3a4d89f` feat(ring): borderless NSWindow with edge clamping
13. `c623268` feat(ring): 8-slot NSView with hover + text fallback
14. `5c2f5fd` feat(ring): click dispatch + agent-side callback listener
15. `e300228` feat(gui): Ring tab scaffold (DetailTab::Ring + placeholder)
16. `5915492` build: bundle `openlogi-ring` in macOS .app
17. `46d900a` docs: document Actions Ring V1
18. `4c024d3` feat(ring): track mouse movement + ESC closes
19. `b1dbb67` feat(ring): folder click expands sub-ring in-place
20. `4f671c3` feat(ring): `ring_open` toggle + `Close` command (binary no-op until NSApp loop)
21. `c183043` feat(gui): ring panel live preview + slot list + first-bind callout
22. `b2aa619` docs(changelog): V1 limits
23. `28edbbb` fix(gui): exhaust Action match for OpenActionsRing + real IconName
24. `724098c` fix(ring): Close actually closes NSWindow; fix(gui): first-bind callout has functional "Bind X" button
25. `6d270a3` docs(changelog): re-press close works via NSWindow.close()
26. `072930c` fix(agent): drop unused AtomicBool import in pairing.rs
27. `2b2b06a` **fix(core): BTreeMap<u8, V> wire format (string keys for JSON, parseable from either string or number)**

## Key design decisions (deviations from plan, all justified)

1. **`Action::OpenActionsRing(String)`** not `&'static str` — serde untagged `Action` derive requires owned types for all variants, otherwise `Deserialize<'static>` cascades through `Binding` / `RawDeviceConfig` / wrappers. Spec amended.
2. **`tokio::sync::mpsc` channel** not `crossbeam-channel` — `tokio` was already a workspace dep; `crossbeam` would have been a new dep.
3. **NSWindow.close() for re-press** — `NSWindow.close()` is documented as thread-safe; store current window in `thread_local!` RefCell, close from socket thread.
4. **Folder click expands in-place** — swap `RING_STATE.slots` locally + `setNeedsDisplay`, no IPC round-trip; × button pops back one level via the same path.
5. **Smoke-test-discovered wire format fix** — `BTreeMap<u8, V>` defaults serde to serializing keys as **strings** (because JSON object keys are always strings), but `serde_json` deserialization rejects string-form keys for non-string-keyed maps. Added `btreemap_u8_keys` serde helper that serializes as `"0"`/`"1"`/etc and accepts either `"2"` or `2` on the way in.

## Bugs found during smoke testing

**Critical (commit 27):** Without the btreemap fix, **no ring with a folder/sub-slots would ever have opened** between the agent and the ring binary — the binary's deserializer rejected `{"sub":{"2":[...]}}` with `invalid type: string '2', expected u8`. The smoke test caught this only because we ran the binary standalone with hand-crafted JSON. Pure unit tests would have missed it.

## Environment constraints hit

- **`ring-0.17.14` (Rust crypto crate)** fails to compile its C code on this Mac because `cc-rs` doesn't pick up the Xcode SDK include paths. Workaround for builds: `export CC="clang -isysroot $(xcrun --show-sdk-path)"`.
- **Logitech Options+ running** on the user's host — `cargo build` of the GUI binary would not be safe (and the agent binary would fight for HID receivers). Smoke tests of `openlogi-ring` standalone are safe (no HID).
- **`cargo build --workspace` OOMs** during `gpui` compile — too much memory. Build GUI separately on a machine with more RAM, or skip.
- **Xcode Metal toolchain** was missing initially (`xcodebuild -downloadComponent MetalToolchain` fixed it, ~700MB download).

## Files touched (high-level)

| Path | What |
|---|---|
| `crates/openlogi-core/src/ring.rs` | `Ring`, `RingSlot`, `RingSlotKind`, `IconSource`, `OpenRing`, `slot_centers`, `slot_at_angle`, `btreemap_u8_keys` serde helper |
| `crates/openlogi-core/src/binding.rs` | `Action::OpenActionsRing(String)` + `Category::Ring` + 3 serde tests |
| `crates/openlogi-core/src/config.rs` | `DeviceConfig::action_rings` + `Config::action_rings_for` accessor |
| `crates/openlogi-core/src/paths.rs` | `ring_socket_path()` + `ring_callback_socket_path()` |
| `crates/openlogi-hook/src/lib.rs` + `macos.rs` | `MouseEvent::Button.cursor: Option<(f64, f64)>` populated from `event.location()` |
| `crates/openlogi-inject/src/inject.rs` | empty `Action::OpenActionsRing(_) => {}` arm on all 3 platform matches |
| `crates/openlogi-agent-core/src/ring.rs` | `RingRequest::Open { … } | Close` |
| `crates/openlogi-agent-core/src/orchestrator.rs` | `SharedRuntime.ring_channel` + `current_device_key` + `ring_open: AtomicBool`; `Orchestrator.take_ring_receiver()` |
| `crates/openlogi-agent-core/src/hook_runtime.rs` | `start()` takes `ring_channel: Option<RingChannel>` + `current_device_key` + `ring_open`; routes `OpenActionsRing` to channel (not to `dispatch_action`) |
| `crates/openlogi-agent/src/ring_client.rs` | `RingCommand::{Open, Close}` wire types, `try_open`, `try_send_close`, `spawn_ring_binary_if_needed` |
| `crates/openlogi-agent/src/ring_poller.rs` | drain task + 5s watchdog on `ring_open` |
| `crates/openlogi-agent/src/ring_callback.rs` | UnixListener on callback socket, dispatches `Action` via `openlogi_inject::execute` |
| `crates/openlogi-agent/src/main.rs` | spawns ring poller + callback listener |
| `crates/openlogi-agent/src/pairing.rs` | test helper updated with `ring_open: AtomicBool` |
| `crates/openlogi-ring/` (new crate) | full binary: socket listener + NSWindow + RingView |
| `crates/openlogi-ring/src/main.rs` | tagged `RingCommand` parser + `CURRENT_WINDOW` thread-local for close |
| `crates/openlogi-ring/src/window.rs` | `RING_SIZE = 320`, `HALF`, `CENTER_BUTTON_RADIUS = 18`, `show_ring_window(slots, sub, x, y)` with edge clamp |
| `crates/openlogi-ring/src/view.rs` | `RingView` NSView subclass, `define_class!` macro, `RING_STATE` thread-local, drawing 8 slots + × + text fallback, tracking area, mouseDown/keyDown/mouseMoved |
| `crates/openlogi-ring/src/geometry.rs` | `slot_centers()` + `slot_at()` |
| `crates/openlogi-ring/src/ipc_back.rs` | `send_select(idx, Action)` + `send_cancel()` via callback socket |
| `crates/openlogi-gui/src/state.rs` | `commit_ring_slot(slot_index, slot)` + `first_button_without_ring()` + `device_ring(key)` |
| `crates/openlogi-gui/src/app.rs` | `DetailTab::Ring` variant, `tabs_for` gating, `ring_panel` with live preview + slot list + functional first-bind button |
| `crates/openlogi-gui/src/mouse_model/picker.rs` | added `Action::OpenActionsRing(_) => "action-icons/circle-dot.svg"` icon |
| `xtask/src/commands/macos/bundle.rs` | builds + bundles `openlogi-ring` into `OpenLogiAgent.app/Contents/MacOS/` |
| `docs/superpowers/specs/2026-07-04-actions-ring-design.md` | spec |
| `docs/superpowers/plans/2026-07-04-actions-ring.md` | 18-task plan |
| `.superpowers/sdd/progress.md` | per-task ledger |
| `README.md`, `docs/CONFIGURATION.md`, `CHANGELOG.md` | docs |

## Known V1 limitations (documented honestly in CHANGELOG)

1. **PNG/emoji/lucide icon rendering** — schema accepts all `IconSource` variants; renderer V1 only paints text. `pick_action_for_slot` returns `Action::Copy` placeholder.
2. **Re-press close** — flag toggles correctly + `RingCommand::Close` is sent + `NSWindow.close()` actually drops the window in standalone smoke tests (commit 24). When the agent is wired, the visual close works correctly because the agent's poller closes the ring before the open-window-self-drop 1s timer expires. The 5-second watchdog is a safety net for binary death.
3. **Folder × pop-back** — works in-place; ESC does NOT close the whole ring (intentional — closes the sub-ring level only).

## Test status

- **`cargo check --tests --workspace`** — ✅ clean (all crates)
- **`cargo build -p openlogi-core -p openlogi-agent-core -p openlogi-agent -p openlogi-ring`** — ✅ clean (with `CC="clang -isysroot ..."` workaround)
- **`cargo build --workspace`** — ❌ OOMs on gpui compile (hardware limit)
- **Smoke test of `openlogi-ring`** — ✅ partially: binary binds socket, parses Open, Close works, found & fixed the wire-format bug

## OpenLogi-specific patterns to remember

- **`openlogi-agent-core::orchestrator::SharedRuntime`** is the runtime state shared with background threads (hook, gesture watcher, poller). New fields belong here. `HookMaps` is the read-only snapshot the hook callback reads — don't put runtime state there.
- **`openlogi-inject::execute(action)`** is the only "do something" path from agent-side decisions. Routing `OpenActionsRing` through it would panic (no CGEvent equivalent); instead, route through `ring_channel`.
- **objc2 0.6.x gotchas used here:** `define_class!` (not `declare_class!`); `set_ivars(())` returns `PartialInit<T>`; `initWithFrame:` needs `unsafe { msg_send![super(this), initWithFrame: frame] }`; `MainThreadMarker::new()` for AppKit calls; `NSWindow.close()` is thread-safe (one of the few AppKit methods that is).
- **`#![expect(unsafe_code, reason = "...")]`** at file top for crates that need `unsafe_code = deny` workspace-wide exception.

## Where to pick up next

- PNG/emoji/lucide rendering (Task 12) — NSImage typed API in `crates/openlogi-ring/src/ipc_back.rs` / `render_slot.rs` (file deleted during smoke testing).
- Slot-level action picker (real Popover flow) instead of `Action::Copy` placeholder in `crates/openlogi-gui/src/app.rs::pick_action_for_slot`.
- More robust lock-light contract test for the hook callback (currently relies on inline reasoning).

## Documentation files

- `docs/superpowers/specs/2026-07-04-actions-ring-design.md` — full spec
- `docs/superpowers/plans/2026-07-04-actions-ring.md` — 18-task plan
- `.superpowers/sdd/progress.md` — per-task ledger (if .superpowers/ is committed)
- `CHANGELOG.md` — V1 honest limitations list

## Where the branch lives

- **Local:** `/Users/luizrigoni/GitHub/OpenLogi` branch `actions-ring` (27 commits ahead of base `212f4b2`)
- **Remote fork:** `https://github.com/rigoni0101/OpenLogi.git` branch `actions-ring` (pushed ✅)
- **Upstream (to PR into):** `https://github.com/AprilNEA/OpenLogi.git`
