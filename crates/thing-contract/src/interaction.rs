//! Interactive input payloads (`PointerEventPayload`, `WheelEventPayload`) and surface-level
//! keyboard shortcuts (`ShortcutDecl`, `ShortcutKey`, `KeyModifiers`, `CharKey`, `FunctionKey`).
//!
//! None of these types is a CultCache `DatabaseEntry`: pointer and wheel payloads travel as raw
//! MessagePack bytes inside `CommandInvocation.payload` (`RecordPayload`) via the depth-checked
//! helpers in `wire`, and `ShortcutDecl` travels inside `SurfaceDocument.shortcuts`.

use cultcache_rs::{CultSlots, CultTypeName, CultUnion};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

use crate::domain::{Count, DomainError};
use crate::keys::{CommandId, NodeId};

/// Keyboard modifier flags shared by pointer events, wheel events, and keyboard shortcuts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, CultSlots)]
#[cultcache(type_name = "GameCult.Thing.Contract.KeyModifiers")]
pub struct KeyModifiers {
    #[cultcache(key = 0)]
    pub shift: bool,
    #[cultcache(key = 1)]
    pub ctrl: bool,
    #[cultcache(key = 2)]
    pub alt: bool,
    #[cultcache(key = 3)]
    pub meta: bool,
}

impl KeyModifiers {
    pub const NONE: Self = Self { shift: false, ctrl: false, alt: false, meta: false };
}

/// Lifecycle phase of a pointer interaction delivered to `on_pointer`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CultUnion)]
#[cultcache(type_name = "GameCult.Thing.Contract.PointerPhase")]
pub enum PointerPhase {
    #[cultcache(key = 0)]
    Down,
    #[cultcache(key = 1)]
    Move,
    #[cultcache(key = 2)]
    Up,
    #[cultcache(key = 3)]
    Cancel,
}

/// Pointer button associated with a pointer event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CultUnion)]
#[cultcache(type_name = "GameCult.Thing.Contract.PointerButton")]
pub enum PointerButton {
    #[cultcache(key = 0)]
    Primary,
    #[cultcache(key = 1)]
    Secondary,
    #[cultcache(key = 2)]
    Middle,
}

/// Hit-test participation mode for a node during pointer dispatch and drop-target queries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CultUnion)]
#[cultcache(type_name = "GameCult.Thing.Contract.HitMode")]
pub enum HitMode {
    #[cultcache(key = 0)]
    Auto,
    #[cultcache(key = 1)]
    Ignore,
    #[cultcache(key = 2)]
    DropTarget,
}

impl Default for HitMode {
    fn default() -> Self {
        Self::Auto
    }
}

/// Scroll delta unit reported by a wheel event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, CultUnion)]
#[cultcache(type_name = "GameCult.Thing.Contract.WheelUnit")]
pub enum WheelUnit {
    #[cultcache(key = 0)]
    Units,
    #[cultcache(key = 1)]
    Lines,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct FiniteF64(f64);

impl CultTypeName for FiniteF64 {
    fn cult_type_name() -> String {
        f64::cult_type_name()
    }
    const VALUE_TYPE: bool = f64::VALUE_TYPE;
}

impl FiniteF64 {
    fn new(value: f64, domain: &'static str) -> Result<Self, DomainError> {
        if value.is_finite() { Ok(Self(value)) } else { Err(DomainError::new(domain, "finite")) }
    }
}

impl Serialize for FiniteF64 {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_f64(self.0)
    }
}

impl<'de> Deserialize<'de> for FiniteF64 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f64::deserialize(deserializer)?;
        if value.is_finite() {
            Ok(Self(value))
        } else {
            Err(de::Error::custom(DomainError::new("Float", "finite")))
        }
    }
}

/// Target node under the pointer during drag/drop hit queries (`PointerEventPayload` slot 12).
/// `new` and deserialization are the only doors; non-finite coordinates are refused on both:
///
/// ```
/// use thing_contract::{NodeId, PointerHitTarget};
/// assert!(PointerHitTarget::new(
///     NodeId::new("slot"), vec![], 0.5, 0.5, 10.0, 20.0, 100.0, 40.0
/// ).is_ok());
/// assert!(PointerHitTarget::new(
///     NodeId::new("slot"), vec![], f64::NAN, 0.5, 10.0, 20.0, 100.0, 40.0
/// ).is_err());
/// ```
///
/// ```compile_fail,E0451
/// use thing_contract::{NodeId, PointerHitTarget};
/// let _ = PointerHitTarget {
///     node: NodeId::new("slot"),
///     items: vec![],
///     x: 0.0,
///     y: 0.0,
///     local_x: 0.0,
///     local_y: 0.0,
///     width: 1.0,
///     height: 1.0,
/// };
/// ```
#[derive(Clone, Debug, PartialEq, CultSlots)]
#[cultcache(type_name = "GameCult.Thing.Contract.PointerHitTarget")]
pub struct PointerHitTarget {
    #[cultcache(key = 0)]
    node: NodeId,
    #[cultcache(key = 1)]
    items: Vec<String>,
    #[cultcache(key = 2)]
    x: FiniteF64,
    #[cultcache(key = 3)]
    y: FiniteF64,
    #[cultcache(key = 4)]
    local_x: FiniteF64,
    #[cultcache(key = 5)]
    local_y: FiniteF64,
    #[cultcache(key = 6)]
    width: FiniteF64,
    #[cultcache(key = 7)]
    height: FiniteF64,
}

impl PointerHitTarget {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        node: NodeId,
        items: Vec<String>,
        x: f64,
        y: f64,
        local_x: f64,
        local_y: f64,
        width: f64,
        height: f64,
    ) -> Result<Self, DomainError> {
        Ok(Self {
            node,
            items,
            x: FiniteF64::new(x, "X")?,
            y: FiniteF64::new(y, "Y")?,
            local_x: FiniteF64::new(local_x, "LocalX")?,
            local_y: FiniteF64::new(local_y, "LocalY")?,
            width: FiniteF64::new(width, "Width")?,
            height: FiniteF64::new(height, "Height")?,
        })
    }

    pub fn node(&self) -> &NodeId {
        &self.node
    }

    pub fn items(&self) -> &[String] {
        &self.items
    }

    pub fn x(&self) -> f64 {
        self.x.0
    }

    pub fn y(&self) -> f64 {
        self.y.0
    }

    pub fn local_x(&self) -> f64 {
        self.local_x.0
    }

    pub fn local_y(&self) -> f64 {
        self.local_y.0
    }

    pub fn width(&self) -> f64 {
        self.width.0
    }

    pub fn height(&self) -> f64 {
        self.height.0
    }
}

/// Raw `RecordPayload` body for `on_pointer` command invocations (`gamecult.thing.pointer_event.v1`).
/// `new` and deserialization are the only doors; non-finite coordinates are refused on both:
///
/// ```
/// use thing_contract::{KeyModifiers, PointerButton, PointerEventPayload, PointerPhase};
/// assert!(PointerEventPayload::new(
///     PointerPhase::Down, PointerButton::Primary, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, KeyModifiers::NONE,
///     0.0, 0.0, true, None
/// ).is_ok());
/// assert!(PointerEventPayload::new(
///     PointerPhase::Down, PointerButton::Primary, f64::NAN, 0.0, 0.0, 0.0, 1.0, 1.0, KeyModifiers::NONE,
///     0.0, 0.0, true, None
/// ).is_err());
/// ```
///
/// ```compile_fail,E0451
/// use thing_contract::{KeyModifiers, PointerButton, PointerEventPayload, PointerPhase};
/// let _ = PointerEventPayload {
///     phase: PointerPhase::Down,
///     button: PointerButton::Primary,
///     x: 0.0,
///     y: 0.0,
///     local_x: 0.0,
///     local_y: 0.0,
///     width: 1.0,
///     height: 1.0,
///     modifiers: KeyModifiers::NONE,
///     surface_x: 0.0,
///     surface_y: 0.0,
///     over_surface: true,
///     target: None,
/// };
/// ```
#[derive(Clone, Debug, PartialEq, CultSlots)]
#[cultcache(type_name = "GameCult.Thing.Contract.PointerEventPayload")]
pub struct PointerEventPayload {
    #[cultcache(key = 0)]
    phase: PointerPhase,
    #[cultcache(key = 1)]
    button: PointerButton,
    #[cultcache(key = 2)]
    x: FiniteF64,
    #[cultcache(key = 3)]
    y: FiniteF64,
    #[cultcache(key = 4)]
    local_x: FiniteF64,
    #[cultcache(key = 5)]
    local_y: FiniteF64,
    #[cultcache(key = 6)]
    width: FiniteF64,
    #[cultcache(key = 7)]
    height: FiniteF64,
    #[cultcache(key = 8)]
    modifiers: KeyModifiers,
    #[cultcache(key = 9)]
    surface_x: FiniteF64,
    #[cultcache(key = 10)]
    surface_y: FiniteF64,
    #[cultcache(key = 11)]
    over_surface: bool,
    #[cultcache(key = 12)]
    target: Option<PointerHitTarget>,
}

impl PointerEventPayload {
    pub const SCHEMA_NAME: &'static str = "gamecult.thing.pointer_event.v1";

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        phase: PointerPhase,
        button: PointerButton,
        x: f64,
        y: f64,
        local_x: f64,
        local_y: f64,
        width: f64,
        height: f64,
        modifiers: KeyModifiers,
        surface_x: f64,
        surface_y: f64,
        over_surface: bool,
        target: Option<PointerHitTarget>,
    ) -> Result<Self, DomainError> {
        Ok(Self {
            phase,
            button,
            x: FiniteF64::new(x, "X")?,
            y: FiniteF64::new(y, "Y")?,
            local_x: FiniteF64::new(local_x, "LocalX")?,
            local_y: FiniteF64::new(local_y, "LocalY")?,
            width: FiniteF64::new(width, "Width")?,
            height: FiniteF64::new(height, "Height")?,
            modifiers,
            surface_x: FiniteF64::new(surface_x, "SurfaceX")?,
            surface_y: FiniteF64::new(surface_y, "SurfaceY")?,
            over_surface,
            target,
        })
    }

    pub fn phase(&self) -> PointerPhase {
        self.phase
    }

    pub fn button(&self) -> PointerButton {
        self.button
    }

    pub fn x(&self) -> f64 {
        self.x.0
    }

    pub fn y(&self) -> f64 {
        self.y.0
    }

    pub fn local_x(&self) -> f64 {
        self.local_x.0
    }

    pub fn local_y(&self) -> f64 {
        self.local_y.0
    }

    pub fn width(&self) -> f64 {
        self.width.0
    }

    pub fn height(&self) -> f64 {
        self.height.0
    }

    pub fn modifiers(&self) -> KeyModifiers {
        self.modifiers
    }

    pub fn surface_x(&self) -> f64 {
        self.surface_x.0
    }

    pub fn surface_y(&self) -> f64 {
        self.surface_y.0
    }

    pub fn over_surface(&self) -> bool {
        self.over_surface
    }

    pub fn target(&self) -> Option<&PointerHitTarget> {
        self.target.as_ref()
    }
}

/// Raw `RecordPayload` body for `on_wheel` command invocations (`gamecult.thing.wheel_event.v1`).
/// `new` and deserialization are the only doors; non-finite coordinates and deltas are refused on both:
///
/// ```
/// use thing_contract::{KeyModifiers, WheelEventPayload, WheelUnit};
/// assert!(WheelEventPayload::new(
///     0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, -1.0, WheelUnit::Units, KeyModifiers::NONE
/// ).is_ok());
/// assert!(WheelEventPayload::new(
///     0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, f64::INFINITY, WheelUnit::Units, KeyModifiers::NONE
/// ).is_err());
/// ```
///
/// ```compile_fail,E0451
/// use thing_contract::{KeyModifiers, WheelEventPayload, WheelUnit};
/// let _ = WheelEventPayload {
///     x: 0.0,
///     y: 0.0,
///     local_x: 0.0,
///     local_y: 0.0,
///     width: 1.0,
///     height: 1.0,
///     delta_x: 0.0,
///     delta_y: 0.0,
///     unit: WheelUnit::Units,
///     modifiers: KeyModifiers::NONE,
/// };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, CultSlots)]
#[cultcache(type_name = "GameCult.Thing.Contract.WheelEventPayload")]
pub struct WheelEventPayload {
    #[cultcache(key = 0)]
    x: FiniteF64,
    #[cultcache(key = 1)]
    y: FiniteF64,
    #[cultcache(key = 2)]
    local_x: FiniteF64,
    #[cultcache(key = 3)]
    local_y: FiniteF64,
    #[cultcache(key = 4)]
    width: FiniteF64,
    #[cultcache(key = 5)]
    height: FiniteF64,
    #[cultcache(key = 6)]
    delta_x: FiniteF64,
    #[cultcache(key = 7)]
    delta_y: FiniteF64,
    #[cultcache(key = 8)]
    unit: WheelUnit,
    #[cultcache(key = 9)]
    modifiers: KeyModifiers,
}

impl WheelEventPayload {
    pub const SCHEMA_NAME: &'static str = "gamecult.thing.wheel_event.v1";

    #[allow(clippy::too_many_arguments)]
    pub fn new(
        x: f64,
        y: f64,
        local_x: f64,
        local_y: f64,
        width: f64,
        height: f64,
        delta_x: f64,
        delta_y: f64,
        unit: WheelUnit,
        modifiers: KeyModifiers,
    ) -> Result<Self, DomainError> {
        Ok(Self {
            x: FiniteF64::new(x, "X")?,
            y: FiniteF64::new(y, "Y")?,
            local_x: FiniteF64::new(local_x, "LocalX")?,
            local_y: FiniteF64::new(local_y, "LocalY")?,
            width: FiniteF64::new(width, "Width")?,
            height: FiniteF64::new(height, "Height")?,
            delta_x: FiniteF64::new(delta_x, "DeltaX")?,
            delta_y: FiniteF64::new(delta_y, "DeltaY")?,
            unit,
            modifiers,
        })
    }

    pub fn x(&self) -> f64 {
        self.x.0
    }

    pub fn y(&self) -> f64 {
        self.y.0
    }

    pub fn local_x(&self) -> f64 {
        self.local_x.0
    }

    pub fn local_y(&self) -> f64 {
        self.local_y.0
    }

    pub fn width(&self) -> f64 {
        self.width.0
    }

    pub fn height(&self) -> f64 {
        self.height.0
    }

    pub fn delta_x(&self) -> f64 {
        self.delta_x.0
    }

    pub fn delta_y(&self) -> f64 {
        self.delta_y.0
    }

    pub fn unit(&self) -> WheelUnit {
        self.unit
    }

    pub fn modifiers(&self) -> KeyModifiers {
        self.modifiers
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct CharKeyScalar(String);

impl CultTypeName for CharKeyScalar {
    fn cult_type_name() -> String {
        "System.String".to_string()
    }
}

impl CharKeyScalar {
    fn new(value: String) -> Result<Self, DomainError> {
        let mut chars = value.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if !c.is_control() && c != ' ' => Ok(Self(value)),
            _ => Err(DomainError::new("CharKey", "a single non-control non-space Unicode scalar")),
        }
    }
}

impl Serialize for CharKeyScalar {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for CharKeyScalar {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(String::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

/// A single non-control, non-space Unicode scalar for `ShortcutKey::Char`. `new` is the only door:
///
/// ```
/// use thing_contract::CharKey;
/// assert!(CharKey::new("a").is_ok());
/// assert!(CharKey::new(" ").is_err());
/// assert!(CharKey::new("").is_err());
/// assert!(CharKey::new("ab").is_err());
/// ```
///
/// ```compile_fail,E0451
/// use thing_contract::CharKey;
/// let _ = CharKey { ch: String::from("a") };
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, CultSlots)]
#[cultcache(type_name = "GameCult.Thing.Contract.CharKey")]
pub struct CharKey {
    #[cultcache(key = 0)]
    ch: CharKeyScalar,
}

impl CharKey {
    pub fn new(ch: impl Into<String>) -> Result<Self, DomainError> {
        Ok(Self { ch: CharKeyScalar::new(ch.into())? })
    }

    pub fn from_char(c: char) -> Result<Self, DomainError> {
        if !c.is_control() && c != ' ' {
            Ok(Self { ch: CharKeyScalar(c.to_string()) })
        } else {
            Err(DomainError::new("CharKey", "a single non-control non-space Unicode scalar"))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.ch.0
    }

    pub fn as_char(&self) -> char {
        self.ch.0.chars().next().expect("CharKey holds exactly one Unicode scalar")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct FunctionKeyNumber(Count);

impl CultTypeName for FunctionKeyNumber {
    fn cult_type_name() -> String {
        "System.Int32".to_string()
    }
    const VALUE_TYPE: bool = true;
}

impl FunctionKeyNumber {
    fn new(value: i32) -> Result<Self, DomainError> {
        if (1..=24).contains(&value) {
            Ok(Self(Count::new(value).expect("1..=24 is a valid Count")))
        } else {
            Err(DomainError::new("FunctionKey", "1 to 24"))
        }
    }
}

impl Serialize for FunctionKeyNumber {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i32(self.0.get())
    }
}

impl<'de> Deserialize<'de> for FunctionKeyNumber {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Self::new(i32::deserialize(deserializer)?).map_err(de::Error::custom)
    }
}

/// A function key number (`F1`..`F24`, validated `1..=24`). `new` / `from_number` are the only doors:
///
/// ```
/// use thing_contract::{Count, FunctionKey};
/// assert!(FunctionKey::new(Count::new(1).unwrap()).is_ok());
/// assert!(FunctionKey::from_number(24).is_ok());
/// assert!(FunctionKey::from_number(0).is_err());
/// assert!(FunctionKey::from_number(25).is_err());
/// ```
///
/// ```compile_fail,E0451
/// use thing_contract::{Count, FunctionKey};
/// let _ = FunctionKey { number: Count::new(1).unwrap() };
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, CultSlots)]
#[cultcache(type_name = "GameCult.Thing.Contract.FunctionKey")]
pub struct FunctionKey {
    #[cultcache(key = 0)]
    number: FunctionKeyNumber,
}

impl FunctionKey {
    pub fn new(number: Count) -> Result<Self, DomainError> {
        Self::from_number(number.get())
    }

    pub fn from_number(number: i32) -> Result<Self, DomainError> {
        Ok(Self { number: FunctionKeyNumber::new(number)? })
    }

    pub fn number(&self) -> Count {
        self.number.0
    }

    pub fn get(&self) -> i32 {
        self.number.0.get()
    }
}

/// Closed union of shortcut trigger keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash, CultUnion)]
#[cultcache(type_name = "GameCult.Thing.Contract.ShortcutKey")]
pub enum ShortcutKey {
    #[cultcache(key = 0)]
    Space,
    #[cultcache(key = 1)]
    Enter,
    #[cultcache(key = 2)]
    Escape,
    #[cultcache(key = 3)]
    Left,
    #[cultcache(key = 4)]
    Right,
    #[cultcache(key = 5)]
    Up,
    #[cultcache(key = 6)]
    Down,
    #[cultcache(key = 7)]
    Home,
    #[cultcache(key = 8)]
    End,
    #[cultcache(key = 9)]
    PageUp,
    #[cultcache(key = 10)]
    PageDown,
    #[cultcache(key = 11)]
    Backspace,
    #[cultcache(key = 12)]
    Delete,
    #[cultcache(key = 13)]
    Insert,
    #[cultcache(key = 14)]
    Tab,
    #[cultcache(key = 15)]
    F(FunctionKey),
    #[cultcache(key = 16)]
    Char(CharKey),
}

/// A surface-level keyboard shortcut bound to a declared command.
#[derive(Clone, Debug, PartialEq, Eq, Hash, CultSlots)]
#[cultcache(type_name = "GameCult.Thing.Contract.ShortcutDecl")]
pub struct ShortcutDecl {
    #[cultcache(key = 0)]
    pub key: ShortcutKey,
    #[cultcache(key = 1)]
    pub modifiers: KeyModifiers,
    #[cultcache(key = 2)]
    pub command: CommandId,
    #[cultcache(key = 3)]
    pub allow_repeat: bool,
}
