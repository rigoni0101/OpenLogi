use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde::de::{Deserializer, Error as _, Visitor};
use serde::ser::{SerializeMap, Serializer};

use crate::binding::Action;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ring {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<RingSlot>,
    /// Sub-slots, keyed by the parent slot's 0-based index in `slots`.
    /// Wire-form keys are JSON strings (JSON object keys are always strings),
    /// deserialised through a small helper that accepts both `"2"` (from a
    /// serde-generated payload) and bare `2` (object-key form). On the wire
    /// out, keys serialise as numeric JSON strings — round-trippable without
    /// losing the `u8` integer semantics. `<u8, _>` keeps the in-memory type
    /// cheap (no `String` allocation per lookup).
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        with = "btreemap_u8_keys",
    )]
    pub sub: BTreeMap<u8, Vec<RingSlot>>,
}

/// `<u8, V>` map serialised with **string-encoded integer keys** (`"0"`,
/// `"1"`, …) and deserialised from either string or numeric keys.
mod btreemap_u8_keys {
    use super::*;

    pub fn serialize<S: Serializer, V: Serialize>(
        m: &BTreeMap<u8, V>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(m.len()))?;
        for (k, v) in m {
            map.serialize_entry(&k.to_string(), v)?;
        }
        map.end()
    }

    pub struct U8KeyVisitor;

    impl<'de> Visitor<'de> for U8KeyVisitor {
        type Value = u8;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a u8 slot index")
        }
        fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
            v.parse::<u8>()
                .map_err(|_| E::custom(format!("invalid u8 slot index: {v:?}")))
        }
        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
            u8::try_from(v).map_err(|_| E::custom(format!("u8 overflow: {v}")))
        }
        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
            u8::try_from(v).map_err(|_| E::custom(format!("negative slot index: {v}")))
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>, V: Deserialize<'de>>(
        d: D,
    ) -> Result<BTreeMap<u8, V>, D::Error> {
        struct MapVisitor<V> {
            _v: std::marker::PhantomData<V>,
        }
        impl<'de, V: Deserialize<'de>> Visitor<'de> for MapVisitor<V> {
            type Value = BTreeMap<u8, V>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of slot index to sub-slots")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut m: M) -> Result<Self::Value, M::Error> {
                let mut out = BTreeMap::new();
                while let Some((k, v)) = m.next_entry::<String, V>()? {
                    let key = k.parse::<u8>()
                        .map_err(|_| M::Error::custom(format!("invalid u8 slot index: {k:?}")))?;
                    out.insert(key, v);
                }
                Ok(out)
            }
        }
        d.deserialize_map(MapVisitor { _v: std::marker::PhantomData })
    }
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

/// Wire-protocol payload sent over the `openlogi-ring.sock` Unix-domain
/// socket from the agent to the ring overlay binary. `slots` + `sub`
/// describe the ring to render; `x`/`y` are the cursor position the ring
/// anchors to (screen coords). Lives in `openlogi-core` because both the
/// agent (sender) and the ring binary (receiver) need to import it — putting
/// it in `openlogi-agent` would create a circular dependency.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenRing {
    pub slots: Vec<RingSlot>,
    pub sub: BTreeMap<u8, Vec<RingSlot>>,
    pub x: f32,
    pub y: f32,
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