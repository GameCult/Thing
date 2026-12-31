//! Strongly-typed, compile-time checked provider authoring API over `thing-contract`.
//!
//! Providers describe surfaces declaratively with [`ProviderSurface`], [`Ui`], typed
//! [`FieldRef`]s derived by `#[derive(ThingFields)]`, and closed wire enums derived by
//! `#[derive(ThingChoice)]`. Values never coerce implicitly: passing an unformatted numeric or
//! boolean [`BoundValue`] directly to a text site is a compile-time error:
//!
//! ```compile_fail,E0277
//! use thing_contract::{DatabaseEntry, ProviderId, Segment, ThingFields, Version};
//! use thing_contract::authoring::{ProviderSurface, StateHandle};
//!
//! #[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
//! #[cultcache(type = "example.stats.v1", schema = "example.stats.v1")]
//! struct Stats {
//!     #[cultcache(key = 0)]
//!     count: i64,
//! }
//!
//! let state = StateHandle::<Stats>::new("main");
//! let _surface = ProviderSurface::<()>::build(
//!     ProviderId::new("example.p"),
//!     Segment::new("main").unwrap(),
//!     Version::new(1).unwrap(),
//!     "Stats",
//!     |ui| { ui.text(state.field(Stats::COUNT)); },
//! );
//! ```
//!
//! Boolean fields are likewise forbidden at text sites:
//!
//! ```compile_fail,E0277
//! use thing_contract::{DatabaseEntry, ProviderId, Segment, ThingFields, Version};
//! use thing_contract::authoring::{ProviderSurface, StateHandle};
//!
//! #[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
//! #[cultcache(type = "example.flags.v1", schema = "example.flags.v1")]
//! struct Flags {
//!     #[cultcache(key = 0)]
//!     active: bool,
//! }
//!
//! let state = StateHandle::<Flags>::new("main");
//! let _surface = ProviderSurface::<()>::build(
//!     ProviderId::new("example.p"),
//!     Segment::new("main").unwrap(),
//!     Version::new(1).unwrap(),
//!     "Flags",
//!     |ui| { ui.text(state.field(Flags::ACTIVE)); },
//! );
//! ```
//!
//! Calling `.format(...)` on a numeric [`BoundValue`] produces a [`FormattedBind`] accepted by
//! `ui.text(...)`:
//!
//! ```
//! use thing_contract::{DatabaseEntry, NumberFormat, ProviderId, Segment, ThingFields, Version};
//! use thing_contract::authoring::{ProviderSurface, StateHandle};
//!
//! #[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
//! #[cultcache(type = "example.stats.v1", schema = "example.stats.v1")]
//! struct Stats {
//!     #[cultcache(key = 0)]
//!     count: i64,
//! }
//!
//! let state = StateHandle::<Stats>::new("main");
//! let surface = ProviderSurface::<()>::build(
//!     ProviderId::new("example.p"),
//!     Segment::new("main").unwrap(),
//!     Version::new(1).unwrap(),
//!     "Stats",
//!     |ui| { ui.text(state.field(Stats::COUNT).format(NumberFormat::fixed(0))); },
//! );
//! assert_eq!(surface.document().title, "Stats");
//! ```

use std::collections::{HashMap, HashSet};
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;
use cultcache_rs::DatabaseEntry;

use crate::{
    AffixFormat, Anchor, Arg, ArgValue, Bind, BoolArg, BoolLiteral, BoolSource, Border, BoxNode, BoxStyle, ButtonNode,
    CharKey, CollectionArg, CollectionSource, ColorRef, CommandArg, CommandDecl, CommandId, CommandIdRef,
    CommandInvocation, CommandRef, CommandResult, CompositionRef, ContentAlign, CornerRadii, Count, Dimension,
    Direction, Display, DropShadow, Edges, Effect, EmbedNode, FillPaint, FontAxis, FontFeature, FontTag, Format,
    Gradient, GradientKind, GradientStop, GridAutoFlow, HitMode, ImageFit, ImageNode, InputKind, InputValue, ItemAlign,
    KeyModifiers, LinearGradient, MemberIndex, MemberName, MemberPath, MemberStep, Node, NodeCommon, NodeId, NumberArg,
    NumberFormat, NumberSource, OpenExternalEffect, OpenSurfaceEffect, Overflow, OverlayNode, Paint, PathNode, PathOp,
    PlotMark, PlotNode, PointerEventPayload, Position, ProviderId, RadialGradient, RecordKey, RecordsSource,
    RepeatNode, Rgba, Role, Scalar, SchemaId, Segment, SelectOption, Seq, ShortcutDecl, ShortcutKey, Size2, SliderNode,
    SlotArg, SolidFill, StateRef, StrokeStyle, SurfaceDocument, TextArg, TextInputNode, TextLiteral, TextNode,
    TextSource, ThemeToken, ToggleNode, UseNode, Version, WheelEventPayload, Wrap, wire,
};

pub use crate::StateSource;
#[doc(hidden)]
pub use cultcache_rs as __cultcache;
#[doc(hidden)]
pub use serde as __serde;

const DRAFT_COMMAND_ID: &str = "__thing.draft";
const EMPTY_PAYLOAD_SCHEMA: &str = "gamecult.thing.empty.v1";

static NEXT_SURFACE_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

// ---------------------------------------------------------------------------
// Units, Tokens, and Style Defaults
// ---------------------------------------------------------------------------

pub fn px(value: f64) -> Dimension {
    Dimension::Px(Scalar { value })
}

pub fn pct(value: f64) -> Dimension {
    Dimension::Percent(Scalar { value })
}

pub fn fr(value: f64) -> Dimension {
    Dimension::Fr(Scalar { value })
}

pub fn content() -> Dimension {
    Dimension::Content
}

pub fn auto() -> Dimension {
    Dimension::Auto
}

pub fn edges(all: Dimension) -> Edges {
    Edges { top: all.clone(), right: all.clone(), bottom: all.clone(), left: all }
}

pub fn edges_xy(horizontal: Dimension, vertical: Dimension) -> Edges {
    Edges { top: vertical.clone(), right: horizontal.clone(), bottom: vertical, left: horizontal }
}

pub fn size2(width: Dimension, height: Dimension) -> Size2 {
    Size2 { width, height }
}

pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> ColorRef {
    ColorRef::Rgba(Rgba { r, g, b, a })
}

pub fn solid_fill(color: ColorRef) -> FillPaint {
    FillPaint::Solid(SolidFill { color })
}

pub fn linear_gradient(
    start_x: f64,
    start_y: f64,
    end_x: f64,
    end_y: f64,
    stops: Vec<(f64, ColorRef)>,
) -> FillPaint {
    FillPaint::Gradient(Gradient {
        gradient_kind: GradientKind::Linear(LinearGradient { start_x, start_y, end_x, end_y }),
        stops: stops.into_iter().map(|(offset, color)| GradientStop { offset, color }).collect(),
    })
}

pub fn radial_gradient(cx: f64, cy: f64, radius: f64, stops: Vec<(f64, ColorRef)>) -> FillPaint {
    FillPaint::Gradient(Gradient {
        gradient_kind: GradientKind::Radial(RadialGradient { cx, cy, radius }),
        stops: stops.into_iter().map(|(offset, color)| GradientStop { offset, color }).collect(),
    })
}

pub fn drop_shadow(offset_x: f64, offset_y: f64, blur_radius: f64, color: ColorRef) -> DropShadow {
    DropShadow { offset_x, offset_y, blur_px: blur_radius, color }
}

pub fn border_solid(color: ColorRef, width: f64) -> Border {
    Border { fill: solid_fill(color), width }
}

pub fn border_fill(fill: FillPaint, width: f64) -> Border {
    Border { fill, width }
}

pub fn font_axis(tag: &str, value: f64) -> FontAxis {
    FontAxis { tag: FontTag::new(tag).expect("valid 4-byte OpenType axis tag"), value }
}

pub fn font_feature(tag: &str, value: u32) -> FontFeature {
    let count = Count::new(i32::try_from(value).expect("FontFeature value fits i32")).expect("value >= 0");
    FontFeature {
        tag: FontTag::new(tag).expect("valid 4-byte OpenType feature tag"),
        value: count,
        start: Count::new(0).expect("0 >= 0"),
        end: None,
    }
}

impl Default for Edges {
    fn default() -> Self { edges(px(0.0)) }
}

impl Default for Size2 {
    fn default() -> Self { size2(auto(), auto()) }
}

impl CornerRadii {
    pub const ZERO: Self = Self { tl: 0.0, tr: 0.0, br: 0.0, bl: 0.0 };

    pub const fn uniform(r: f64) -> Self {
        Self { tl: r, tr: r, br: r, bl: r }
    }
}

impl Default for CornerRadii {
    fn default() -> Self { Self::ZERO }
}

impl Default for Paint {
    fn default() -> Self { Self { background: None, border: None, radii: CornerRadii::ZERO, shadow: None } }
}

impl Default for BoxStyle {
    fn default() -> Self {
        Self {
            display: Display::Flex,
            direction: Direction::Column,
            wrap: Wrap::NoWrap,
            gap: size2(px(0.0), px(0.0)),
            padding: edges(px(0.0)),
            margin: edges(px(0.0)),
            size: size2(auto(), auto()),
            min_size: size2(px(0.0), px(0.0)),
            max_size: size2(auto(), auto()),
            position: Position::Relative,
            inset: edges(auto()),
            overflow: Overflow::Visible,
            align_items: ItemAlign::Stretch,
            align_self: ItemAlign::Auto,
            align_content: ContentAlign::Start,
            justify_content: ContentAlign::Start,
            grow: 0.0,
            shrink: 1.0,
            basis: Dimension::Auto,
            grid_columns: Vec::new(),
            grid_rows: Vec::new(),
            grid_auto_flow: GridAutoFlow::Row,
            grid_auto_rows: Dimension::Auto,
            grid_auto_fill_min: Dimension::Auto,
            grid_column_span: Count::new(0).expect("0 >= 0"),
            grid_row_span: Count::new(0).expect("0 >= 0"),
        }
    }
}

impl BoxStyle {
    pub fn grid_auto_flow(mut self, flow: GridAutoFlow) -> Self {
        self.grid_auto_flow = flow;
        self
    }

    pub fn grid_auto_rows(mut self, rows: Dimension) -> Self {
        self.grid_auto_rows = rows;
        self
    }

    pub fn grid_auto_fill_min(mut self, min_col: Dimension) -> Self {
        self.grid_auto_fill_min = min_col;
        self
    }

    pub fn span(mut self, cols: u16, rows: u16) -> Self {
        self.grid_column_span = Count::new(i32::from(cols)).expect("u16 fits Count");
        self.grid_row_span = Count::new(i32::from(rows)).expect("u16 fits Count");
        self
    }
}

impl NumberFormat {
    /// Fixed-point number formatting with `precision` decimal digits, no percent scaling, and no unit.
    pub fn fixed(precision: u16) -> Self {
        Self { precision: Count::new(i32::from(precision)).expect("u16 fits Count"), percent: false, unit: None }
    }

    /// Percentage formatting (multiplies by 100 and appends `%`) with `precision` decimal digits.
    pub fn percent(precision: u16) -> Self {
        Self { precision: Count::new(i32::from(precision)).expect("u16 fits Count"), percent: true, unit: None }
    }

    /// Attach a trailing unit string (for example `"ms"` or `"MB"`).
    pub fn with_unit(mut self, unit: impl Into<String>) -> Self {
        self.unit = Some(unit.into());
        self
    }
}

macro_rules! string_tokens {
    ($(#[$doc:meta])* pub enum $Name:ident { $($Variant:ident => $wire:literal),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum $Name { $($Variant),* }

        impl $Name {
            pub const ALL: &'static [Self] = &[$(Self::$Variant),*];

            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$Variant => $wire,)*
                }
            }
        }
    };
}

string_tokens! {
    /// Built-in color tokens matching `thing-core`'s `Theme::std()` palette.
    pub enum ColorToken {
        Surface => "thing.surface",
        Error => "thing.error",
        Placeholder => "thing.placeholder",
        Scrim => "thing.scrim",
        ScrollbarThumb => "thing.scrollbar.thumb",
        ControlFill => "thing.control.fill",
        ControlBorder => "thing.control.border",
        ControlAccent => "thing.control.accent",
        ControlText => "thing.control.text",
        ControlDisabled => "thing.control.disabled",
        PlotMark => "thing.plot.mark",
        Focus => "thing.focus",
        Selection => "thing.selection",
        Caret => "thing.caret",
        Composition => "thing.composition",
    }
}

impl ColorToken {
    pub fn into_color_ref(self) -> ColorRef {
        ColorRef::Token(ThemeToken { name: self.as_str().to_string() })
    }
}

impl From<ColorToken> for ColorRef {
    fn from(token: ColorToken) -> Self { token.into_color_ref() }
}

string_tokens! {
    /// Built-in text style tokens matching `thing-core`'s `Theme::std()` text styles.
    pub enum TextToken {
        Title => "title",
        Body => "body",
        Text => "thing.text",
        Placeholder => "thing.text.placeholder",
    }
}

// ---------------------------------------------------------------------------
// Field Metadata, FieldRef, Handles, and Bindings
// ---------------------------------------------------------------------------

/// One compile-time member path step emitted by `#[derive(ThingFields)]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldStep {
    Name(&'static str),
    Index(u32),
}

impl FieldStep {
    fn to_member_step(self) -> MemberStep {
        match self {
            Self::Name(name) => MemberStep::Name(MemberName { name: name.to_string() }),
            Self::Index(index) => MemberStep::Index(MemberIndex { index: Count::new(index as i32).expect("valid field slot") }),
        }
    }
}

/// Static authoring metadata parsed from `#[thing(...)]` field attributes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldMeta {
    pub label: &'static str,
    pub range: Option<(f64, f64)>,
    pub step: Option<f64>,
    pub multiline: bool,
    pub readonly: bool,
    pub hidden: bool,
    pub order: i32,
    pub placeholder: Option<&'static str>,
    pub precision: Option<u16>,
}

/// Typed compile-time witness for one field of `Doc` with Rust value type `T`.
pub struct FieldRef<Doc, T> {
    pub step: FieldStep,
    pub meta: FieldMeta,
    _marker: PhantomData<fn() -> (Doc, T)>,
}

impl<Doc, T> FieldRef<Doc, T> {
    pub const fn new(step: FieldStep, meta: FieldMeta) -> Self {
        Self { step, meta, _marker: PhantomData }
    }
}

impl<Doc, T> Clone for FieldRef<Doc, T> {
    fn clone(&self) -> Self { *self }
}
impl<Doc, T> Copy for FieldRef<Doc, T> {}

/// Typed handle to a provider state record of schema `Doc`.
pub struct StateHandle<Doc> {
    provider: Option<ProviderId>,
    schema: SchemaId,
    key: RecordKey,
    _marker: PhantomData<fn() -> Doc>,
}

impl<Doc> Clone for StateHandle<Doc> {
    fn clone(&self) -> Self {
        Self { provider: self.provider.clone(), schema: self.schema.clone(), key: self.key.clone(), _marker: PhantomData }
    }
}

impl<Doc: DatabaseEntry> StateHandle<Doc> {
    pub fn new(key: impl Into<String>) -> Self {
        Self::with_schema(None, SchemaId::new(Doc::SCHEMA_NAME), RecordKey::new(key))
    }

    pub fn from_provider(provider: ProviderId, key: impl Into<String>) -> Self {
        Self::with_schema(Some(provider), SchemaId::new(Doc::SCHEMA_NAME), RecordKey::new(key))
    }

    pub fn records() -> Collection<Doc> {
        Collection::records(None, SchemaId::new(Doc::SCHEMA_NAME), String::new())
    }

    pub fn records_from(provider: ProviderId, key_prefix: impl Into<String>) -> Collection<Doc> {
        Collection::records(Some(provider), SchemaId::new(Doc::SCHEMA_NAME), key_prefix.into())
    }
}

impl<Doc> StateHandle<Doc> {
    pub fn with_schema(provider: Option<ProviderId>, schema: SchemaId, key: RecordKey) -> Self {
        Self { provider, schema, key, _marker: PhantomData }
    }

    pub fn field<T>(&self, field: FieldRef<Doc, T>) -> BoundValue<T> {
        BoundValue::new(StateSource::Record(self.record_ref()), vec![field.step.to_member_step()], Some(field.meta))
    }

    pub fn collection<Item>(&self, field: FieldRef<Doc, Vec<Item>>) -> Collection<Item> {
        Collection::member(StateSource::Record(self.record_ref()), vec![field.step.to_member_step()])
    }

    pub fn provider(&self) -> Option<&ProviderId> { self.provider.as_ref() }
    pub fn schema(&self) -> &SchemaId { &self.schema }
    pub fn key(&self) -> &RecordKey { &self.key }

    pub fn record_ref(&self) -> StateRef {
        StateRef { provider: self.provider.clone(), schema: self.schema.clone(), key: self.key.clone() }
    }
}

/// Typed handle to the current item inside a [`Ui::repeat`] template.
pub struct ItemHandle<Doc> {
    _marker: PhantomData<fn() -> Doc>,
}

impl<Doc> Clone for ItemHandle<Doc> {
    fn clone(&self) -> Self { *self }
}
impl<Doc> Copy for ItemHandle<Doc> {}
impl<Doc> Default for ItemHandle<Doc> {
    fn default() -> Self { Self::new() }
}

impl<Doc> ItemHandle<Doc> {
    pub const fn new() -> Self { Self { _marker: PhantomData } }

    pub fn field<T>(&self, field: FieldRef<Doc, T>) -> BoundValue<T> {
        BoundValue::new(StateSource::Item, vec![field.step.to_member_step()], Some(field.meta))
    }

    pub fn collection<Sub>(&self, field: FieldRef<Doc, Vec<Sub>>) -> Collection<Sub> {
        Collection::member(StateSource::Item, vec![field.step.to_member_step()])
    }
}

/// Typed binding to a member path of type `T` on a record or repeat item.
pub struct BoundValue<T> {
    source: StateSource,
    steps: Vec<MemberStep>,
    meta: Option<FieldMeta>,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Clone for BoundValue<T> {
    fn clone(&self) -> Self {
        Self { source: self.source.clone(), steps: self.steps.clone(), meta: self.meta, _marker: PhantomData }
    }
}

impl<T> BoundValue<T> {
    fn new(source: StateSource, steps: Vec<MemberStep>, meta: Option<FieldMeta>) -> Self {
        Self { source, steps, meta, _marker: PhantomData }
    }

    pub fn field<Sub>(&self, next: FieldRef<T, Sub>) -> BoundValue<Sub> {
        let mut steps = self.steps.clone();
        steps.push(next.step.to_member_step());
        BoundValue::new(self.source.clone(), steps, Some(next.meta))
    }

    pub fn collection<Item>(&self, next: FieldRef<T, Vec<Item>>) -> Collection<Item> {
        let mut steps = self.steps.clone();
        steps.push(next.step.to_member_step());
        Collection::member(self.source.clone(), steps)
    }

    pub fn into_bind(self, format: Option<Format>) -> Bind {
        Bind { source: self.source, member: MemberPath { steps: self.steps }, format }
    }

    pub fn meta(&self) -> Option<FieldMeta> { self.meta }

    fn slug(&self) -> String {
        self.steps
            .iter()
            .map(|s| match s {
                MemberStep::Name(n) => n.name.clone(),
                MemberStep::Index(i) => format!("s{}", i.index.get()),
            })
            .collect::<Vec<_>>()
            .join("_")
    }
}

impl<T: NumericField> BoundValue<T> {
    pub fn format(self, format: NumberFormat) -> FormattedBind {
        FormattedBind { bind: self.into_bind(Some(Format::Number(format))) }
    }

    pub fn duration(self) -> FormattedBind {
        FormattedBind { bind: self.into_bind(Some(Format::Duration)) }
    }

    /// Override the fixed-point decimal precision used when binding this field to a numeric
    /// `TextInputNode` (via `ui.field` / `ui.field_on_change`).
    ///
    /// `thing-core` formats `Format::Number` as fixed-point (`format!("{scaled:.*}", precision)`),
    /// defaulting to `2` decimals for `f32`/`f64` and `0` for integers. Call `.precision(n)` (or
    /// set `#[thing(precision = n)]` on the struct field) when more decimals are needed.
    pub fn precision(mut self, precision: u16) -> Self {
        if let Some(ref mut meta) = self.meta {
            meta.precision = Some(precision);
        } else {
            self.meta = Some(FieldMeta {
                label: "",
                range: None,
                step: None,
                multiline: false,
                readonly: false,
                hidden: false,
                order: 0,
                placeholder: None,
                precision: Some(precision),
            });
        }
        self
    }
}

impl<T: TimestampField> BoundValue<T> {
    pub fn timestamp(self) -> FormattedBind {
        FormattedBind { bind: self.into_bind(Some(Format::Timestamp)) }
    }
}

impl<T: BindText> BoundValue<T> {
    pub fn affix(self, prefix: impl Into<String>, suffix: impl Into<String>) -> FormattedBind {
        FormattedBind {
            bind: self.into_bind(Some(Format::Affix(AffixFormat { prefix: prefix.into(), suffix: suffix.into() }))),
        }
    }
}

/// A binding explicitly formatted for text display.
#[derive(Clone, Debug, PartialEq)]
pub struct FormattedBind {
    bind: Bind,
}

impl FormattedBind {
    pub fn into_bind(self) -> Bind { self.bind }
}

/// Typed collection source for [`Ui::repeat`].
pub struct Collection<Item> {
    source: CollectionSource,
    _marker: PhantomData<fn() -> Item>,
}

impl<Item> Clone for Collection<Item> {
    fn clone(&self) -> Self { Self { source: self.source.clone(), _marker: PhantomData } }
}

impl<Item> Collection<Item> {
    fn records(provider: Option<ProviderId>, schema: SchemaId, key_prefix: String) -> Self {
        Self { source: CollectionSource::Records(RecordsSource { provider, schema, key_prefix }), _marker: PhantomData }
    }

    fn member(source: StateSource, steps: Vec<MemberStep>) -> Self {
        Self { source: CollectionSource::Member(Bind { source, member: MemberPath { steps }, format: None }), _marker: PhantomData }
    }

    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        if let CollectionSource::Records(ref mut rec) = self.source {
            rec.key_prefix = prefix.into();
        }
        self
    }

    pub fn from_provider(mut self, provider: ProviderId) -> Self {
        if let CollectionSource::Records(ref mut rec) = self.source {
            rec.provider = Some(provider);
        }
        self
    }

    pub fn into_source(self) -> CollectionSource { self.source }
}

impl<Item> From<&Collection<Item>> for Collection<Item> {
    fn from(value: &Collection<Item>) -> Self { value.clone() }
}

// ---------------------------------------------------------------------------
// Type-Safety Marker Traits (BindText, NumericField, RepeatKeyField, Series)
// ---------------------------------------------------------------------------

/// Marker trait for types that may be bound directly to a text site without formatting.
///
/// Numeric types (`i64`, `f64`, ...) and `bool` intentionally do NOT implement `BindText`.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be bound directly to a text site without formatting",
    label = "expected text or formatted binding, found `BoundValue<{Self}>`",
    note = "call `.format(NumberFormat::fixed(...))`, `.duration()`, or `.timestamp()` before passing a numeric `BoundValue` to a text site"
)]
pub trait BindText {}

impl BindText for String {}
impl BindText for &str {}
impl BindText for Segment {}
impl<T: BindText> BindText for Option<T> {}

/// Numeric Rust field types that support [`BoundValue::format`], [`BoundValue::precision`],
/// and [`BoundValue::duration`].
pub trait NumericField: Sized + 'static {
    /// Default fixed-point decimal precision for `Format::Number` when neither
    /// [`BoundValue::precision`] nor `#[thing(precision = N)]` is set.
    ///
    /// `thing-core` formats `Format::Number` as fixed-point (`format!("{scaled:.*}", precision)`),
    /// so `f32` and `f64` default to `2` decimals (matching C# and TypeScript) while integers
    /// default to `0`. Callers needing more decimals (such as high-precision unedited `TextInput`
    /// captures) should set `.precision(n)` or `#[thing(precision = n)]`.
    const DEFAULT_PRECISION: u16;
    const IS_INTEGER: bool;
}

macro_rules! impl_numeric_field {
    ($prec:expr, $is_int:expr => $($ty:ty),* $(,)?) => {
        $(
            impl NumericField for $ty {
                const DEFAULT_PRECISION: u16 = $prec;
                const IS_INTEGER: bool = $is_int;
            }
        )*
    };
}

impl_numeric_field!(0, true => i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, Count, Version, Seq);
impl_numeric_field!(2, false => f32, f64);

/// Field types accepted by `Format::Timestamp`.
pub trait TimestampField {}
impl<T: NumericField> TimestampField for T {}
impl TimestampField for String {}
impl TimestampField for &str {}

/// Field types valid as a [`RepeatNode`] `key_member` (`Text` or `Int` in `thing-core`).
pub trait RepeatKeyField {}
macro_rules! impl_repeat_key {
    ($($ty:ty),* $(,)?) => { $(impl RepeatKeyField for $ty {})* };
}
impl_repeat_key!(String, Segment, i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, Count, Version, Seq);

/// Values accepted by [`Ui::text`], [`Ui::title`], [`Ui::text_styled`], and [`Ui::image`] `alt`.
pub trait IntoTextSource {
    fn into_text_source(self) -> TextSource;
}

impl IntoTextSource for &str {
    fn into_text_source(self) -> TextSource { TextSource::Literal(TextLiteral { value: self.to_string() }) }
}
impl IntoTextSource for String {
    fn into_text_source(self) -> TextSource { TextSource::Literal(TextLiteral { value: self }) }
}
impl IntoTextSource for &String {
    fn into_text_source(self) -> TextSource { TextSource::Literal(TextLiteral { value: self.clone() }) }
}
impl IntoTextSource for FormattedBind {
    fn into_text_source(self) -> TextSource { TextSource::Bound(self.bind) }
}
impl<T: BindText> IntoTextSource for BoundValue<T> {
    fn into_text_source(self) -> TextSource { TextSource::Bound(self.into_bind(None)) }
}
impl<T: BindText> IntoTextSource for &BoundValue<T> {
    fn into_text_source(self) -> TextSource { TextSource::Bound(self.clone().into_bind(None)) }
}

/// Values accepted at boolean sites (`enabled`, `visible`).
pub trait IntoBoolSource {
    fn into_bool_source(self) -> BoolSource;
}

impl IntoBoolSource for bool {
    fn into_bool_source(self) -> BoolSource { BoolSource::Literal(BoolLiteral { value: self }) }
}
impl IntoBoolSource for BoundValue<bool> {
    fn into_bool_source(self) -> BoolSource { BoolSource::Bound(self.into_bind(None)) }
}
impl IntoBoolSource for &BoundValue<bool> {
    fn into_bool_source(self) -> BoolSource { BoolSource::Bound(self.clone().into_bind(None)) }
}

/// Values accepted at numeric series sites (`Ui::plot`).
pub trait BindSeries {
    fn into_series_bind(self) -> Bind;
}

macro_rules! impl_bind_series {
    ($($elem:ty),* $(,)?) => {
        $(
            impl BindSeries for BoundValue<Vec<$elem>> {
                fn into_series_bind(self) -> Bind { self.into_bind(None) }
            }
            impl BindSeries for &BoundValue<Vec<$elem>> {
                fn into_series_bind(self) -> Bind { self.clone().into_bind(None) }
            }
        )*
    };
}
impl_bind_series!(f64, f32, i64, i32, u64, u32);

// ---------------------------------------------------------------------------
// ThingChoice, InputFieldType, and ThingInspect Traits
// ---------------------------------------------------------------------------

/// Closed wire-string enum generated by `#[derive(ThingChoice)]`.
pub trait ThingChoice: InputFieldType + Clone + PartialEq + Eq + 'static {
    const ALL: &'static [Self];
    fn as_wire(&self) -> &'static str;
    fn from_wire(wire: &str) -> Option<Self>;
    fn label(&self) -> &'static str;

    fn options() -> Vec<SelectOption> {
        Self::ALL
            .iter()
            .map(|v| SelectOption { value: v.as_wire().to_string(), label: v.label().to_string() })
            .collect()
    }
}

/// Maps a Rust field type to its interactive Thing input control and wire capture decoder.
pub trait InputFieldType: Sized + 'static {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node;
    fn from_input_value(value: &InputValue) -> Result<Self, String>;
}

/// Trait implemented by readonly field types inside `#[derive(ThingFields)]` inspectors.
pub trait ReadonlyInspectField: Sized + 'static {
    fn emit_readonly<Edit: 'static>(
        emitter: &mut InspectEmitter<'_, Edit>,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
    );
}

/// Trait implemented by editable field types inside `#[derive(ThingFields)]` inspectors.
pub trait InspectInputField: InputFieldType + ReadonlyInspectField {
    fn emit_editable<Edit: 'static>(
        emitter: &mut InspectEmitter<'_, Edit>,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
        make_edit: fn(Self) -> Edit,
    );
}

impl<T: InputFieldType + ReadonlyInspectField> InspectInputField for T {
    fn emit_editable<Edit: 'static>(
        emitter: &mut InspectEmitter<'_, Edit>,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
        make_edit: fn(Self) -> Edit,
    ) {
        emitter.emit_input::<Self>(source, step, meta, slug, make_edit);
    }
}

/// Generated by `#[derive(ThingFields)]` for types whose fields can be inspected in UI.
pub trait ThingInspect: Sized + 'static {
    type Edit: Clone + std::fmt::Debug + PartialEq + 'static;
    fn inspect_fields<'a>(source: &StateSource, emitter: &mut InspectEmitter<'a, Self::Edit>);
}

/// Target passed to `Ui::inspect` / `Ui::inspect_readonly`.
pub trait InspectSource<Doc> {
    fn state_source(&self) -> StateSource;
    fn prefix_steps(&self) -> Vec<MemberStep>;
}

impl<Doc> InspectSource<Doc> for StateHandle<Doc> {
    fn state_source(&self) -> StateSource { StateSource::Record(self.record_ref()) }
    fn prefix_steps(&self) -> Vec<MemberStep> { Vec::new() }
}
impl<Doc> InspectSource<Doc> for ItemHandle<Doc> {
    fn state_source(&self) -> StateSource { StateSource::Item }
    fn prefix_steps(&self) -> Vec<MemberStep> { Vec::new() }
}
impl<Doc> InspectSource<Doc> for BoundValue<Doc> {
    fn state_source(&self) -> StateSource { self.source.clone() }
    fn prefix_steps(&self) -> Vec<MemberStep> { self.steps.clone() }
}
impl<Doc, T: InspectSource<Doc>> InspectSource<Doc> for &T {
    fn state_source(&self) -> StateSource { (*self).state_source() }
    fn prefix_steps(&self) -> Vec<MemberStep> { (*self).prefix_steps() }
}

// --- InputFieldType / ReadonlyInspectField impls ---

fn bool_lit(value: bool) -> BoolSource {
    BoolSource::Literal(BoolLiteral { value })
}

fn text_lit(value: impl Into<String>) -> TextSource {
    TextSource::Literal(TextLiteral { value: value.into() })
}

fn default_common(id: NodeId) -> NodeCommon {
    NodeCommon { id, visible: bool_lit(true), a11y_label: None, hit_mode: HitMode::Auto }
}

fn node_common_mut(node: &mut Node) -> Option<&mut NodeCommon> {
    match node {
        Node::Box(n) => Some(&mut n.common),
        Node::Text(n) => Some(&mut n.common),
        Node::Image(n) => Some(&mut n.common),
        Node::Button(n) => Some(&mut n.common),
        Node::Toggle(n) => Some(&mut n.common),
        Node::Slider(n) => Some(&mut n.common),
        Node::TextInput(n) => Some(&mut n.common),
        Node::Select(n) => Some(&mut n.common),
        Node::Repeat(n) => Some(&mut n.common),
        Node::Overlay(n) => Some(&mut n.common),
        Node::Plot(n) => Some(&mut n.common),
        Node::Embed(n) => Some(&mut n.common),
        Node::Use(n) => Some(&mut n.common),
        Node::Slot(_) => None,
        Node::Path(n) => Some(&mut n.common),
    }
}

fn text_input_node(
    node_id: NodeId,
    bind: Bind,
    meta: Option<FieldMeta>,
    input_kind: InputKind,
    on_change: CommandRef,
) -> Node {
    Node::TextInput(TextInputNode {
        common: default_common(node_id),
        multiline: meta.is_some_and(|m| m.multiline),
        input_kind,
        placeholder: text_lit(meta.and_then(|m| m.placeholder).unwrap_or("")),
        initial: TextSource::Bound(bind),
        submit: on_change,
    })
}

macro_rules! impl_text_input {
    ($($ty:ty => |$v:ident| $parse:expr),* $(,)?) => {
        $(
            impl InputFieldType for $ty {
                fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
                    text_input_node(node_id, bind, meta, InputKind::Text, on_change)
                }
                fn from_input_value($v: &InputValue) -> Result<Self, String> { $parse }
            }

            impl ReadonlyInspectField for $ty {
                fn emit_readonly<Edit: 'static>(
                    emitter: &mut InspectEmitter<'_, Edit>,
                    source: &StateSource,
                    step: FieldStep,
                    meta: FieldMeta,
                    slug: &str,
                ) {
                    emitter.emit_readonly_text(source, step, meta, slug, None);
                }
            }
        )*
    };
}

impl_text_input!(
    String => |value| match value {
        InputValue::Text(t) => Ok(t.value.clone()),
        InputValue::Choice(c) => Ok(c.value.clone()),
        _ => Err("expected text input".into()),
    },
    Option<String> => |value| {
        let s = String::from_input_value(value)?;
        Ok(if s.is_empty() { None } else { Some(s) })
    },
    Segment => |value| Segment::new(String::from_input_value(value)?).map_err(|e| e.to_string()),
);

impl InputFieldType for bool {
    fn build_control(node_id: NodeId, bind: Bind, _meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        Node::Toggle(ToggleNode { common: default_common(node_id), checked: BoolSource::Bound(bind), on_change })
    }
    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        match value {
            InputValue::Bool(b) => Ok(b.value),
            _ => Err("expected boolean input".into()),
        }
    }
}

impl ReadonlyInspectField for bool {
    fn emit_readonly<Edit: 'static>(
        emitter: &mut InspectEmitter<'_, Edit>,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
    ) {
        emitter.emit_readonly_bool(source, step, meta, slug);
    }
}

fn build_numeric_control(
    node_id: NodeId,
    mut bind: Bind,
    meta: Option<FieldMeta>,
    precision: u16,
    on_change: CommandRef,
) -> Node {
    let resolved_precision = meta.and_then(|m| m.precision).unwrap_or(precision);
    if let Some((min, max)) = meta.and_then(|m| m.range) {
        let step = meta.and_then(|m| m.step).unwrap_or(if resolved_precision == 0 { 1.0 } else { 0.1 });
        return Node::Slider(SliderNode {
            common: default_common(node_id),
            min,
            max,
            step,
            value: NumberSource::Bound(bind),
            commit: on_change,
        });
    }
    if bind.format.is_none() {
        bind.format = Some(Format::Number(NumberFormat::fixed(resolved_precision)));
    }
    text_input_node(node_id, bind, meta, InputKind::Number, on_change)
}

fn parse_float_input(value: &InputValue) -> Result<f64, String> {
    let v = match value {
        InputValue::Number(n) => n.value,
        InputValue::Text(t) => t.value.trim().parse::<f64>().map_err(|_| "expected numeric input".to_string())?,
        _ => return Err("expected numeric input".into()),
    };
    if v.is_finite() { Ok(v) } else { Err("numeric input must be finite".into()) }
}

macro_rules! impl_numeric_input {
    ($($ty:ty => |$v:ident| $parse:expr),* $(,)?) => {
        $(
            impl InputFieldType for $ty {
                fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
                    build_numeric_control(node_id, bind, meta, Self::DEFAULT_PRECISION, on_change)
                }
                fn from_input_value($v: &InputValue) -> Result<Self, String> { $parse }
            }

            impl ReadonlyInspectField for $ty {
                fn emit_readonly<Edit: 'static>(
                    emitter: &mut InspectEmitter<'_, Edit>,
                    source: &StateSource,
                    step: FieldStep,
                    meta: FieldMeta,
                    slug: &str,
                ) {
                    let precision = meta.precision.unwrap_or(Self::DEFAULT_PRECISION);
                    emitter.emit_readonly_text(
                        source,
                        step,
                        meta,
                        slug,
                        Some(Format::Number(NumberFormat::fixed(precision))),
                    );
                }
            }
        )*
    };
}

impl_numeric_input!(
    f64 => |value| parse_float_input(value),
    f32 => |value| {
        let v = parse_float_input(value)? as f32;
        if v.is_finite() { Ok(v) } else { Err("numeric input out of f32 range".into()) }
    },
    Count => |value| Count::new(i32::from_input_value(value)?).map_err(|e| e.to_string()),
    Version => |value| Version::new(i64::from_input_value(value)?).map_err(|e| e.to_string()),
    Seq => |value| Seq::new(i32::from_input_value(value)?).map_err(|e| e.to_string()),
);

macro_rules! impl_int_input {
    ($($ty:ty),* $(,)?) => {
        $(
            impl_numeric_input!($ty => |value| match value {
                InputValue::Text(t) => t.value.trim().parse::<Self>()
                    .map_err(|_| format!("expected integer for {}", stringify!($ty))),
                InputValue::Number(n) => {
                    if !n.value.is_finite() || n.value.fract() != 0.0 {
                        return Err(format!("expected whole integer for {}", stringify!($ty)));
                    }
                    let rounded = n.value as i128;
                    if (rounded as f64) != n.value {
                        return Err(format!("integer out of range for {}", stringify!($ty)));
                    }
                    Self::try_from(rounded).map_err(|_| format!("integer out of range for {}", stringify!($ty)))
                }
                _ => Err("expected integer input".into()),
            });
        )*
    };
}
impl_int_input!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

// ---------------------------------------------------------------------------
// InputHandle (Copy) & CaptureTuple
// ---------------------------------------------------------------------------

/// Lightweight `Copy` handle referencing an input control on its owning [`ProviderSurface`].
pub struct InputHandle<T> {
    surface_id: u64,
    index: usize,
    _marker: PhantomData<fn() -> T>,
}

impl<T> Clone for InputHandle<T> {
    fn clone(&self) -> Self { *self }
}
impl<T> Copy for InputHandle<T> {}

fn resolve_input_node(surface_id: u64, interned: &[NodeId], handle_surface_id: u64, index: usize) -> NodeId {
    assert_eq!(handle_surface_id, surface_id, "InputHandle used on a different ProviderSurface than the one that created it");
    interned.get(index).expect("InputHandle index out of bounds for ProviderSurface").clone()
}

fn decode_captured<T: InputFieldType>(
    surface_id: u64,
    interned: &[NodeId],
    handle: InputHandle<T>,
    invocation: &CommandInvocation,
) -> Result<T, (Option<NodeId>, String)> {
    if handle.surface_id != surface_id {
        return Err((None, "captured handle belongs to a different surface".into()));
    }
    let Some(node_id) = interned.get(handle.index) else {
        return Err((None, "captured handle index out of range".into()));
    };
    let Some(captured) = invocation.captured.iter().find(|c| &c.node == node_id) else {
        return Err((Some(node_id.clone()), format!("missing captured value for '{}'", node_id.as_str())));
    };
    T::from_input_value(&captured.value).map_err(|reason| (Some(node_id.clone()), reason))
}

/// Captures passed to [`Ui::button_capturing`] and [`Ui::button_with`].
pub trait CaptureTuple: Clone + Send + Sync + 'static {
    type Output;
    fn collect_node_ids(&self, surface_id: u64, interned: &[NodeId]) -> Vec<NodeId>;
    fn decode(&self, surface_id: u64, interned: &[NodeId], invocation: &CommandInvocation) -> Result<Self::Output, (Option<NodeId>, String)>;
}

impl CaptureTuple for () {
    type Output = ();
    fn collect_node_ids(&self, _surface_id: u64, _interned: &[NodeId]) -> Vec<NodeId> { Vec::new() }
    fn decode(&self, _surface_id: u64, _interned: &[NodeId], _invocation: &CommandInvocation) -> Result<(), (Option<NodeId>, String)> { Ok(()) }
}

impl<A: InputFieldType> CaptureTuple for InputHandle<A> {
    type Output = A;
    fn collect_node_ids(&self, surface_id: u64, interned: &[NodeId]) -> Vec<NodeId> {
        vec![resolve_input_node(surface_id, interned, self.surface_id, self.index)]
    }
    fn decode(&self, surface_id: u64, interned: &[NodeId], invocation: &CommandInvocation) -> Result<A, (Option<NodeId>, String)> {
        decode_captured(surface_id, interned, *self, invocation)
    }
}

macro_rules! impl_capture_tuple {
    ($($idx:tt : $T:ident),+ $(,)?) => {
        impl<$($T: InputFieldType),+> CaptureTuple for ($(InputHandle<$T>,)+) {
            type Output = ($($T,)+);
            fn collect_node_ids(&self, surface_id: u64, interned: &[NodeId]) -> Vec<NodeId> {
                vec![$(resolve_input_node(surface_id, interned, self.$idx.surface_id, self.$idx.index)),+]
            }
            fn decode(&self, surface_id: u64, interned: &[NodeId], invocation: &CommandInvocation) -> Result<Self::Output, (Option<NodeId>, String)> {
                Ok(($(decode_captured(surface_id, interned, self.$idx, invocation)?,)+))
            }
        }
    };
}
impl_capture_tuple!(0: A);
impl_capture_tuple!(0: A, 1: B);
impl_capture_tuple!(0: A, 1: B, 2: C);
impl_capture_tuple!(0: A, 1: B, 2: C, 3: D);

// ---------------------------------------------------------------------------
// Reply & CommandHandle
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum DenyTarget {
    None,
    Handle { surface_id: u64, index: usize },
    Node(NodeId),
}

#[derive(Clone, Debug)]
enum ReplyKind {
    Completed { source_version: Option<Version>, clear_drafts: bool, effect: Option<Effect> },
    Denied { reason: String, target: DenyTarget },
    Failed { reason: String },
    Pending { message: String },
}

fn is_valid_web_url(url: &str) -> bool {
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else { return false };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !rest.starts_with(['/', '?', '#'])
        && !rest.is_empty()
}

/// Typed command handler response lowered to [`CommandResult`] by [`ProviderSurface`].
#[derive(Clone, Debug)]
pub struct Reply {
    kind: ReplyKind,
}

impl Reply {
    pub fn ok() -> Self {
        Self { kind: ReplyKind::Completed { source_version: None, clear_drafts: true, effect: None } }
    }

    pub fn completed(source_version: Version) -> Self {
        Self { kind: ReplyKind::Completed { source_version: Some(source_version), clear_drafts: true, effect: None } }
    }

    /// Complete the command with an `OpenSurface` effect. `surface_key` must start with `"thing:surface:"`.
    pub fn open_surface(surface_key: impl Into<String>) -> Self {
        let key = surface_key.into();
        assert!(
            key.starts_with("thing:surface:") && key.len() > "thing:surface:".len(),
            "Reply::open_surface key must start with \"thing:surface:\" and name a surface: got {key:?}"
        );
        Self::ok().with_effect(Effect::OpenSurface(OpenSurfaceEffect { key }))
    }

    /// Complete the command with an `OpenExternal` effect resuming through `resume`.
    /// `url` must be an absolute `http://` or `https://` URL without control or whitespace characters.
    pub fn open_external(url: impl Into<String>, resume: &CommandHandle) -> Self {
        let url = url.into();
        assert!(
            is_valid_web_url(&url),
            "Reply::open_external url must be an absolute http:// or https:// URL without control or whitespace chars: got {url:?}"
        );
        Self::ok().with_effect(Effect::OpenExternal(OpenExternalEffect { url, resume: resume.as_ref() }))
    }

    pub fn deny(reason: impl Into<String>) -> Self {
        Self { kind: ReplyKind::Denied { reason: reason.into(), target: DenyTarget::None } }
    }

    pub fn deny_node<T>(handle: InputHandle<T>, reason: impl Into<String>) -> Self {
        Self { kind: ReplyKind::Denied { reason: reason.into(), target: DenyTarget::Handle { surface_id: handle.surface_id, index: handle.index } } }
    }

    pub fn deny_at(node: NodeId, reason: impl Into<String>) -> Self {
        Self { kind: ReplyKind::Denied { reason: reason.into(), target: DenyTarget::Node(node) } }
    }

    pub fn fail(reason: impl Into<String>) -> Self {
        Self { kind: ReplyKind::Failed { reason: reason.into() } }
    }

    pub fn pending(message: impl Into<String>) -> Self {
        Self { kind: ReplyKind::Pending { message: message.into() } }
    }

    pub fn with_source_version(mut self, version: Version) -> Self {
        if let ReplyKind::Completed { ref mut source_version, .. } = self.kind {
            *source_version = Some(version);
        }
        self
    }

    pub fn clear_drafts(mut self, clear: bool) -> Self {
        if let ReplyKind::Completed { ref mut clear_drafts, .. } = self.kind {
            *clear_drafts = clear;
        }
        self
    }

    pub fn keep_drafts(self) -> Self { self.clear_drafts(false) }

    pub fn with_effect(mut self, effect: Effect) -> Self {
        if let ReplyKind::Completed { effect: ref mut slot, .. } = self.kind {
            *slot = Some(effect);
        }
        self
    }

    fn into_result(self, invocation: &CommandInvocation, surface_id: u64, interned: &[NodeId]) -> CommandResult {
        match self.kind {
            ReplyKind::Completed { source_version, clear_drafts, effect } => {
                CommandResult::completed(invocation, Seq::FIRST, source_version, clear_drafts, effect)
            }
            ReplyKind::Denied { reason, target } => {
                let node = match target {
                    DenyTarget::None => None,
                    DenyTarget::Node(id) => Some(id),
                    DenyTarget::Handle { surface_id: sid, index } if sid == surface_id => interned.get(index).cloned(),
                    DenyTarget::Handle { .. } => None,
                };
                CommandResult::denied(invocation, Seq::FIRST, reason, node)
            }
            ReplyKind::Failed { reason } => CommandResult::failed(invocation, Seq::FIRST, reason),
            ReplyKind::Pending { message } => CommandResult::pending(invocation, Seq::FIRST, message),
        }
    }
}

/// Handle to a declared command on a [`ProviderSurface`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandHandle {
    id: CommandId,
}

impl CommandHandle {
    pub fn id(&self) -> &CommandId { &self.id }
    pub fn as_ref(&self) -> CommandRef { CommandRef::Id(CommandIdRef { id: self.id.clone() }) }
}

/// Handle to a declared pointer event command (`gamecult.thing.pointer_event.v1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PointerHandle {
    surface_id: u64,
    repeat_depth: usize,
    id: CommandId,
}

impl PointerHandle {
    pub fn id(&self) -> &CommandId { &self.id }
    pub fn as_ref(&self) -> CommandRef { CommandRef::Id(CommandIdRef { id: self.id.clone() }) }
}

/// Handle to a declared wheel event command (`gamecult.thing.wheel_event.v1`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WheelHandle {
    surface_id: u64,
    repeat_depth: usize,
    id: CommandId,
}

impl WheelHandle {
    pub fn id(&self) -> &CommandId { &self.id }
    pub fn as_ref(&self) -> CommandRef { CommandRef::Id(CommandIdRef { id: self.id.clone() }) }
}

/// Pointer and wheel event handlers attached to a `Box`, `Path`, or `Plot` node.
#[derive(Clone, Copy, Debug, Default)]
pub struct NodeEvents<'a> {
    pub on_pointer: Option<&'a PointerHandle>,
    pub on_wheel: Option<&'a WheelHandle>,
}

impl<'a> NodeEvents<'a> {
    pub const fn none() -> Self { Self { on_pointer: None, on_wheel: None } }
    pub const fn pointer(handle: &'a PointerHandle) -> Self { Self { on_pointer: Some(handle), on_wheel: None } }
    pub const fn wheel(handle: &'a WheelHandle) -> Self { Self { on_pointer: None, on_wheel: Some(handle) } }
    pub const fn both(pointer: &'a PointerHandle, wheel: &'a WheelHandle) -> Self {
        Self { on_pointer: Some(pointer), on_wheel: Some(wheel) }
    }
}

/// Configuration for [`Ui::button_with`].
#[derive(Clone, Debug)]
pub struct ButtonOptions {
    pub label: String,
    pub confirm: Option<String>,
    pub enabled: BoolSource,
    pub active: Option<BoolSource>,
    pub visible: BoolSource,
    pub a11y_label: Option<TextSource>,
    pub hit_mode: HitMode,
    pub style_token: TextToken,
}

impl ButtonOptions {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            confirm: None,
            enabled: bool_lit(true),
            active: None,
            visible: bool_lit(true),
            a11y_label: None,
            hit_mode: HitMode::Auto,
            style_token: TextToken::Text,
        }
    }
    pub fn confirm(mut self, message: impl Into<String>) -> Self { self.confirm = Some(message.into()); self }
    pub fn enabled(mut self, enabled: impl IntoBoolSource) -> Self { self.enabled = enabled.into_bool_source(); self }
    pub fn active(mut self, active: impl IntoBoolSource) -> Self { self.active = Some(active.into_bool_source()); self }
    pub fn visible(mut self, visible: impl IntoBoolSource) -> Self { self.visible = visible.into_bool_source(); self }
    pub fn a11y_label(mut self, label: impl IntoTextSource) -> Self { self.a11y_label = Some(label.into_text_source()); self }
    pub fn hit_mode(mut self, hit_mode: HitMode) -> Self { self.hit_mode = hit_mode; self }
    pub fn style_token(mut self, token: TextToken) -> Self { self.style_token = token; self }
}

// ---------------------------------------------------------------------------
// ProviderSurface & Dispatch
// ---------------------------------------------------------------------------

type HandlerFn<Ctx> = Arc<dyn Fn(&mut Ctx, &CommandInvocation, &[NodeId]) -> Reply + Send + Sync>;

struct RegisteredCommand<Ctx> {
    expected_depth: usize,
    handler: HandlerFn<Ctx>,
}

/// Stateless typed provider surface holding the assembled [`SurfaceDocument`] and inline
/// command handlers, keyed deterministically by tree path and guarded by `surface_version`.
pub struct ProviderSurface<Ctx = ()> {
    surface_id: u64,
    document: SurfaceDocument,
    interned_nodes: Vec<NodeId>,
    handlers: HashMap<String, RegisteredCommand<Ctx>>,
    has_draft_command: bool,
}

impl<Ctx> ProviderSurface<Ctx> {
    pub fn build(
        provider_id: ProviderId,
        label: Segment,
        version: Version,
        title: impl Into<String>,
        build: impl FnOnce(&mut Ui<'_, Ctx, RootScope>),
    ) -> Self {
        let surface_id = NEXT_SURFACE_INSTANCE_ID.fetch_add(1, Ordering::Relaxed);
        let mut state = SurfaceBuilderState {
            surface_id,
            interned_nodes: Vec::new(),
            commands: Vec::new(),
            shortcuts: Vec::new(),
            seen_shortcuts: HashSet::new(),
            handlers: HashMap::new(),
            has_draft_command: false,
            cmd_seq: 0,
        };
        let mut nodes = Vec::new();
        let mut seq = 0usize;
        {
            let mut ui: Ui<'_, Ctx, RootScope> = Ui {
                state: &mut state,
                scope_path: "root".to_string(),
                repeat_depth: 0,
                next_child: &mut seq,
                children: &mut nodes,
                _scope: PhantomData,
            };
            build(&mut ui);
        }
        let root = if nodes.len() == 1 {
            nodes.pop().expect("len == 1")
        } else {
            Node::Box(BoxNode {
                common: default_common(NodeId::new("root")),
                style: BoxStyle::default(),
                paint: Paint::default(),
                role: Role::Group,
                children: nodes,
                on_pointer: None,
                on_wheel: None,
            })
        };
        if state.has_draft_command {
            state.commands.push(CommandDecl {
                id: CommandId::new(DRAFT_COMMAND_ID),
                payload_schema: SchemaId::new(EMPTY_PAYLOAD_SCHEMA),
                captures: Vec::new(),
                confirm: None,
            });
        }
        Self {
            surface_id,
            document: SurfaceDocument {
                provider_id,
                label,
                version,
                title: title.into(),
                root,
                commands: state.commands,
                shortcuts: state.shortcuts,
            },
            interned_nodes: state.interned_nodes,
            handlers: state.handlers,
            has_draft_command: state.has_draft_command,
        }
    }

    pub fn document(&self) -> &SurfaceDocument { &self.document }
    pub fn surface_key(&self) -> String { self.document.record_key() }
    pub fn version(&self) -> Version { self.document.version }
    pub fn encode_surface(&self) -> Result<(String, Vec<u8>)> { wire::encode_surface(&self.document) }

    /// Validate `surface_key`, `surface_version == self.document.version`, and repeat `items` depth
    /// before dispatching `invocation` to its inline handler.
    pub fn handle_invocation(&self, ctx: &mut Ctx, invocation: &CommandInvocation) -> CommandResult {
        let expected_key = self.document.record_key();
        if invocation.surface_key != expected_key {
            return CommandResult::failed(
                invocation,
                Seq::FIRST,
                format!("surface key mismatch: expected '{}', got '{}'", expected_key, invocation.surface_key),
            );
        }
        if invocation.surface_version != self.document.version {
            return CommandResult::failed(
                invocation,
                Seq::FIRST,
                format!("stale surface version: expected {}, got {}", self.document.version.get(), invocation.surface_version.get()),
            );
        }
        if invocation.command.as_str() == DRAFT_COMMAND_ID && self.has_draft_command {
            return CommandResult::completed(invocation, Seq::FIRST, None, false, None);
        }
        let Some(entry) = self.handlers.get(invocation.command.as_str()) else {
            return CommandResult::failed(invocation, Seq::FIRST, format!("unknown command '{}'", invocation.command.as_str()));
        };
        if invocation.items.len() != entry.expected_depth {
            return CommandResult::failed(
                invocation,
                Seq::FIRST,
                format!(
                    "expected {} repeat item key(s) for '{}', got {}",
                    entry.expected_depth,
                    invocation.command.as_str(),
                    invocation.items.len()
                ),
            );
        }
        let reply = (entry.handler)(ctx, invocation, &self.interned_nodes);
        reply.into_result(invocation, self.surface_id, &self.interned_nodes)
    }

    pub fn handle_invocation_wire(&self, ctx: &mut Ctx, payload: &[u8]) -> Result<(String, Vec<u8>)> {
        let invocation = wire::decode_invocation(payload)?;
        wire::encode_result(&self.handle_invocation(ctx, &invocation))
    }
}

impl ProviderSurface<()> {
    pub fn handle(&self, invocation: &CommandInvocation) -> CommandResult {
        self.handle_invocation(&mut (), invocation)
    }
    pub fn handle_wire(&self, payload: &[u8]) -> Result<(String, Vec<u8>)> {
        self.handle_invocation_wire(&mut (), payload)
    }
}

// ---------------------------------------------------------------------------
// Scoped Ui Builder & InspectEmitter
// ---------------------------------------------------------------------------

pub struct RootScope;
pub struct RepeatOneScope;
pub struct RepeatManyScope;

pub trait TreeScope: Sized {
    type Child: TreeScope;
}
impl TreeScope for RootScope { type Child = RepeatOneScope; }
impl TreeScope for RepeatOneScope { type Child = RepeatManyScope; }
impl TreeScope for RepeatManyScope { type Child = RepeatManyScope; }

struct SurfaceBuilderState<Ctx> {
    surface_id: u64,
    interned_nodes: Vec<NodeId>,
    commands: Vec<CommandDecl>,
    shortcuts: Vec<ShortcutDecl>,
    seen_shortcuts: HashSet<(ShortcutKey, KeyModifiers)>,
    handlers: HashMap<String, RegisteredCommand<Ctx>>,
    has_draft_command: bool,
    cmd_seq: usize,
}

fn canonical_shortcut_key(key: &ShortcutKey) -> ShortcutKey {
    match key {
        ShortcutKey::Char(ch) => ShortcutKey::Char(
            CharKey::new(ch.as_str().to_ascii_lowercase())
                .expect("ASCII-lowercasing a valid CharKey remains a single non-control non-space scalar"),
        ),
        other => other.clone(),
    }
}

impl<Ctx> SurfaceBuilderState<Ctx> {
    fn intern_node(&mut self, id: NodeId) -> usize {
        let idx = self.interned_nodes.len();
        self.interned_nodes.push(id);
        idx
    }

    fn draft_command_ref(&mut self) -> CommandRef {
        self.has_draft_command = true;
        CommandRef::Id(CommandIdRef { id: CommandId::new(DRAFT_COMMAND_ID) })
    }

    fn register_command(
        &mut self,
        slug: &str,
        expected_depth: usize,
        payload_schema: &str,
        captures: Vec<NodeId>,
        confirm: Option<String>,
        handler: HandlerFn<Ctx>,
    ) -> CommandHandle {
        let idx = self.cmd_seq;
        self.cmd_seq += 1;
        let sanitized: String = slug
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .collect();
        let id_str = if sanitized.is_empty() { format!("cmd.{idx}") } else { format!("cmd.{idx}.{sanitized}") };
        let id = CommandId::new(id_str.clone());
        self.commands.push(CommandDecl {
            id: id.clone(),
            payload_schema: SchemaId::new(payload_schema),
            captures,
            confirm,
        });
        self.handlers.insert(id_str, RegisteredCommand { expected_depth, handler });
        CommandHandle { id }
    }

    fn register_shortcut(
        &mut self,
        key: ShortcutKey,
        modifiers: KeyModifiers,
        allow_repeat: bool,
        confirm: Option<String>,
        handler: HandlerFn<Ctx>,
    ) -> CommandHandle {
        assert!(
            !(matches!(key, ShortcutKey::Tab) && !modifiers.ctrl && !modifiers.alt && !modifiers.meta),
            "unmodified Tab and Shift+Tab are reserved for focus traversal"
        );
        let canonical = (canonical_shortcut_key(&key), modifiers);
        assert!(
            self.seen_shortcuts.insert(canonical),
            "duplicate surface shortcut ({key:?}, {modifiers:?})"
        );
        let handle = self.register_command("shortcut", 0, EMPTY_PAYLOAD_SCHEMA, Vec::new(), confirm, handler);
        self.shortcuts.push(ShortcutDecl {
            key,
            modifiers,
            command: handle.id.clone(),
            allow_repeat,
        });
        handle
    }
}

/// Scoped UI tree builder handed to closures inside [`ProviderSurface::build`].
pub struct Ui<'a, Ctx, Scope = RootScope> {
    state: &'a mut SurfaceBuilderState<Ctx>,
    scope_path: String,
    repeat_depth: usize,
    next_child: &'a mut usize,
    children: &'a mut Vec<Node>,
    _scope: PhantomData<Scope>,
}

fn sanitize_slug(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    if s.is_empty() { "node".to_string() } else { s }
}

impl<'a, Ctx, S: TreeScope> Ui<'a, Ctx, S> {
    fn next_node_id(&mut self, slug: &str) -> NodeId {
        let idx = *self.next_child;
        *self.next_child += 1;
        NodeId::new(format!("{}/{}.{}", self.scope_path, sanitize_slug(slug), idx))
    }

    fn sub_scope(&mut self, slug: &str) -> (NodeId, String) {
        let idx = *self.next_child;
        *self.next_child += 1;
        let child_scope = format!("{}/{}.{}", self.scope_path, sanitize_slug(slug), idx);
        (NodeId::new(child_scope.clone()), child_scope)
    }

    fn collect_sub<Sub: TreeScope>(
        &mut self,
        slug: &str,
        repeat_depth: usize,
        build: impl FnOnce(&mut Ui<'_, Ctx, Sub>),
    ) -> (NodeId, String, Vec<Node>) {
        let (id, child_scope) = self.sub_scope(slug);
        let mut nested = Vec::new();
        let mut child_seq = 0usize;
        {
            let mut inner = Ui {
                state: self.state,
                scope_path: child_scope.clone(),
                repeat_depth,
                next_child: &mut child_seq,
                children: &mut nested,
                _scope: PhantomData,
            };
            build(&mut inner);
        }
        (id, child_scope, nested)
    }

    fn resolve_events(&self, events: NodeEvents<'_>) -> (Option<CommandRef>, Option<CommandRef>) {
        let on_pointer = events.on_pointer.map(|h| {
            assert_eq!(
                h.surface_id, self.state.surface_id,
                "PointerHandle used on a different ProviderSurface than the one that created it"
            );
            assert_eq!(
                h.repeat_depth, self.repeat_depth,
                "PointerHandle created at repeat depth {} cannot be attached at repeat depth {}",
                h.repeat_depth, self.repeat_depth
            );
            h.as_ref()
        });
        let on_wheel = events.on_wheel.map(|h| {
            assert_eq!(
                h.surface_id, self.state.surface_id,
                "WheelHandle used on a different ProviderSurface than the one that created it"
            );
            assert_eq!(
                h.repeat_depth, self.repeat_depth,
                "WheelHandle created at repeat depth {} cannot be attached at repeat depth {}",
                h.repeat_depth, self.repeat_depth
            );
            h.as_ref()
        });
        (on_pointer, on_wheel)
    }

    fn push_box(&mut self, slug: &str, style: BoxStyle, paint: Paint, role: Role, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        self.push_box_events(slug, style, paint, role, NodeEvents::none(), build);
    }

    fn push_box_events(
        &mut self,
        slug: &str,
        style: BoxStyle,
        paint: Paint,
        role: Role,
        events: NodeEvents<'_>,
        build: impl FnOnce(&mut Ui<'_, Ctx, S>),
    ) {
        let (on_pointer, on_wheel) = self.resolve_events(events);
        let depth = self.repeat_depth;
        let (id, _, nested) = self.collect_sub::<S>(slug, depth, build);
        self.children.push(Node::Box(BoxNode {
            common: default_common(id),
            style,
            paint,
            role,
            children: nested,
            on_pointer,
            on_wheel,
        }));
    }

    pub fn slot_nodes(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) -> Vec<Node> {
        let depth = self.repeat_depth;
        self.collect_sub::<S>("slot", depth, build).2
    }

    /// Set [`HitMode`] on the most recently emitted child node in this scope.
    pub fn hit_mode(&mut self, hit_mode: HitMode) {
        let last = self
            .children
            .last_mut()
            .expect("Ui::hit_mode requires at least one emitted child node in this scope");
        node_common_mut(last)
            .expect("Ui::hit_mode cannot target a Slot node")
            .hit_mode = hit_mode;
    }

    // --- Layout & Containers ---

    pub fn box_styled_events(
        &mut self,
        style: BoxStyle,
        paint: Paint,
        events: NodeEvents<'_>,
        build: impl FnOnce(&mut Ui<'_, Ctx, S>),
    ) {
        self.push_box_events("box", style, paint, Role::Group, events, build);
    }

    pub fn row(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        self.row_styled(BoxStyle { gap: size2(px(8.0), px(0.0)), ..BoxStyle::default() }, Paint::default(), build);
    }

    pub fn row_styled(&mut self, style: BoxStyle, paint: Paint, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        self.row_styled_events(style, paint, NodeEvents::none(), build);
    }

    pub fn row_styled_events(
        &mut self,
        mut style: BoxStyle,
        paint: Paint,
        events: NodeEvents<'_>,
        build: impl FnOnce(&mut Ui<'_, Ctx, S>),
    ) {
        style.display = Display::Flex;
        style.direction = Direction::Row;
        self.push_box_events("row", style, paint, Role::Group, events, build);
    }

    pub fn column(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        self.column_styled(BoxStyle { gap: size2(px(0.0), px(4.0)), ..BoxStyle::default() }, Paint::default(), build);
    }

    pub fn column_styled(&mut self, style: BoxStyle, paint: Paint, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        self.column_styled_events(style, paint, NodeEvents::none(), build);
    }

    pub fn column_styled_events(
        &mut self,
        mut style: BoxStyle,
        paint: Paint,
        events: NodeEvents<'_>,
        build: impl FnOnce(&mut Ui<'_, Ctx, S>),
    ) {
        style.display = Display::Flex;
        style.direction = Direction::Column;
        self.push_box_events("col", style, paint, Role::Group, events, build);
    }

    pub fn grid(&mut self, columns: Vec<Dimension>, rows: Vec<Dimension>, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let style = BoxStyle {
            display: Display::Grid,
            grid_columns: columns,
            grid_rows: rows,
            gap: size2(px(8.0), px(8.0)),
            ..BoxStyle::default()
        };
        self.push_box("grid", style, Paint::default(), Role::Group, build);
    }

    pub fn bento(&mut self, min_col_px: f64, row_height_px: f64, gap_px: f64, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let style = BoxStyle {
            grid_auto_fill_min: px(min_col_px),
            grid_auto_rows: px(row_height_px),
            gap: size2(px(gap_px), px(gap_px)),
            ..BoxStyle::default()
        };
        self.bento_styled(style, Paint::default(), build);
    }

    pub fn bento_styled(&mut self, style: BoxStyle, paint: Paint, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        self.bento_styled_events(style, paint, NodeEvents::none(), build);
    }

    pub fn bento_styled_events(
        &mut self,
        mut style: BoxStyle,
        paint: Paint,
        events: NodeEvents<'_>,
        build: impl FnOnce(&mut Ui<'_, Ctx, S>),
    ) {
        style.display = Display::Grid;
        style.grid_auto_flow = GridAutoFlow::RowDense;
        self.push_box_events("bento", style, paint, Role::Group, events, build);
    }

    pub fn scroll(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let style = BoxStyle {
            display: Display::Block,
            overflow: Overflow::Scroll,
            ..BoxStyle::default()
        };
        self.push_box("scroll", style, Paint::default(), Role::Group, build);
    }

    fn card_style_paint() -> (BoxStyle, Paint) {
        let style = BoxStyle { padding: edges(px(8.0)), gap: size2(px(0.0), px(4.0)), ..BoxStyle::default() };
        let paint = Paint {
            background: Some(FillPaint::Solid(SolidFill { color: ColorToken::Surface.into_color_ref() })),
            border: Some(Border {
                fill: FillPaint::Solid(SolidFill { color: ColorToken::ControlBorder.into_color_ref() }),
                width: 1.0,
            }),
            radii: CornerRadii::uniform(4.0),
            shadow: None,
        };
        (style, paint)
    }

    pub fn card(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let (style, paint) = Self::card_style_paint();
        self.push_box("card", style, paint, Role::Region, build);
    }

    pub fn card_span(&mut self, cols: u16, rows: u16, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let (style, paint) = Self::card_style_paint();
        self.push_box("card", style.span(cols, rows), paint, Role::Region, build);
    }

    pub fn section(&mut self, heading: impl IntoTextSource, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let style = BoxStyle { gap: size2(px(0.0), px(4.0)), ..BoxStyle::default() };
        self.push_box("section", style, Paint::default(), Role::Region, |ui| {
            ui.title(heading);
            build(ui);
        });
    }

    pub fn overlay(&mut self, anchor: Anchor, modal: bool, dismiss: &CommandHandle, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let depth = self.repeat_depth;
        let (id, _, nested) = self.collect_sub::<S>("overlay", depth, build);
        self.children.push(Node::Overlay(OverlayNode {
            common: default_common(id),
            anchor,
            modal,
            dismiss: dismiss.as_ref(),
            children: nested,
        }));
    }

    // --- Leaves ---

    pub fn text(&mut self, content: impl IntoTextSource) {
        self.text_styled(content, TextToken::Body, true, None, false);
    }

    pub fn title(&mut self, content: impl IntoTextSource) {
        self.text_styled(content, TextToken::Title, true, None, false);
    }

    pub fn text_styled(
        &mut self,
        content: impl IntoTextSource,
        style: TextToken,
        wrap: bool,
        max_lines: Option<Count>,
        selectable: bool,
    ) {
        self.text_rich(content, style, wrap, max_lines, selectable, Vec::new(), Vec::new(), None);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn text_rich(
        &mut self,
        content: impl IntoTextSource,
        style: TextToken,
        wrap: bool,
        max_lines: Option<Count>,
        selectable: bool,
        axes: Vec<FontAxis>,
        features: Vec<FontFeature>,
        palette: Option<Count>,
    ) {
        let id = self.next_node_id("text");
        self.children.push(Node::Text(TextNode {
            common: default_common(id),
            content: content.into_text_source(),
            style_token: style.as_str().to_string(),
            wrap,
            max_lines,
            selectable,
            axes,
            features,
            palette,
        }));
    }

    #[allow(clippy::too_many_arguments)]
    pub fn path(
        &mut self,
        width: f64,
        height: f64,
        ops: Vec<PathOp>,
        cache_key: Option<i64>,
        fill: Option<FillPaint>,
        stroke: Option<StrokeStyle>,
        shadow: Option<DropShadow>,
    ) {
        self.path_events(width, height, ops, cache_key, fill, stroke, shadow, NodeEvents::none());
    }

    #[allow(clippy::too_many_arguments)]
    pub fn path_events(
        &mut self,
        width: f64,
        height: f64,
        ops: Vec<PathOp>,
        cache_key: Option<i64>,
        fill: Option<FillPaint>,
        stroke: Option<StrokeStyle>,
        shadow: Option<DropShadow>,
        events: NodeEvents<'_>,
    ) {
        let (on_pointer, on_wheel) = self.resolve_events(events);
        let id = self.next_node_id("path");
        self.children.push(Node::Path(PathNode {
            common: default_common(id),
            width,
            height,
            ops,
            cache_key,
            fill,
            stroke,
            shadow,
            on_pointer,
            on_wheel,
        }));
    }

    pub fn image(&mut self, catalog: impl Into<String>, asset: impl Into<String>, fit: ImageFit, alt: impl IntoTextSource) {
        let id = self.next_node_id("image");
        self.children.push(Node::Image(ImageNode {
            common: default_common(id),
            catalog: catalog.into(),
            asset: asset.into(),
            fit,
            alt: alt.into_text_source(),
        }));
    }

    pub fn plot(&mut self, series: impl BindSeries, mark: PlotMark) {
        self.plot_bounds_sized(series, mark, None, None, None, None, None, None);
    }

    pub fn plot_sized(
        &mut self,
        series: impl BindSeries,
        mark: PlotMark,
        width: Option<Dimension>,
        height: Option<Dimension>,
    ) {
        self.plot_bounds_sized(series, mark, None, None, None, None, width, height);
    }

    pub fn plot_bounds(
        &mut self,
        series: impl BindSeries,
        mark: PlotMark,
        x_min: Option<f64>,
        x_max: Option<f64>,
        y_min: Option<f64>,
        y_max: Option<f64>,
    ) {
        self.plot_bounds_sized(series, mark, x_min, x_max, y_min, y_max, None, None);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn plot_bounds_sized(
        &mut self,
        series: impl BindSeries,
        mark: PlotMark,
        x_min: Option<f64>,
        x_max: Option<f64>,
        y_min: Option<f64>,
        y_max: Option<f64>,
        width: Option<Dimension>,
        height: Option<Dimension>,
    ) {
        self.plot_events(series, mark, x_min, x_max, y_min, y_max, width, height, NodeEvents::none());
    }

    #[allow(clippy::too_many_arguments)]
    pub fn plot_events(
        &mut self,
        series: impl BindSeries,
        mark: PlotMark,
        x_min: Option<f64>,
        x_max: Option<f64>,
        y_min: Option<f64>,
        y_max: Option<f64>,
        width: Option<Dimension>,
        height: Option<Dimension>,
        events: NodeEvents<'_>,
    ) {
        let (on_pointer, on_wheel) = self.resolve_events(events);
        let id = self.next_node_id("plot");
        self.children.push(Node::Plot(PlotNode {
            common: default_common(id),
            series: series.into_series_bind(),
            mark,
            x_min,
            x_max,
            y_min,
            y_max,
            width,
            height,
            on_pointer,
            on_wheel,
        }));
    }

    pub fn embed(&mut self, slot_kind: impl Into<String>, slot_id: impl Into<String>, width: f64, height: f64) {
        let id = self.next_node_id("embed");
        self.children.push(Node::Embed(EmbedNode {
            common: default_common(id),
            slot_kind: slot_kind.into(),
            slot_id: slot_id.into(),
            width,
            height,
        }));
    }

    pub fn use_composition(&mut self, composition: CompositionRef, args: Vec<Arg>) {
        let id = self.next_node_id("use");
        self.children.push(Node::Use(UseNode { common: default_common(id), composition, args }));
    }

    // --- Passive Form Fields ---

    fn add_passive_control<Out>(
        &mut self,
        slug: String,
        meta: Option<FieldMeta>,
        bind: Bind,
        build: impl FnOnce(NodeId, Bind, Option<FieldMeta>, CommandRef) -> Node,
    ) -> InputHandle<Out> {
        let node_id = self.next_node_id(&slug);
        let cmd_ref = self.state.draft_command_ref();
        let node = build(node_id.clone(), bind, meta, cmd_ref);
        let index = self.state.intern_node(node_id);
        self.children.push(node);
        InputHandle { surface_id: self.state.surface_id, index, _marker: PhantomData }
    }

    pub fn field<T: InputFieldType>(&mut self, bound: BoundValue<T>) -> InputHandle<T> {
        let slug = bound.slug();
        let meta = bound.meta;
        self.add_passive_control(slug, meta, bound.into_bind(None), T::build_control)
    }

    pub fn field_labeled<T: InputFieldType>(&mut self, bound: BoundValue<T>) -> InputHandle<T> {
        let label = bound.meta.map(|m| m.label.to_string()).unwrap_or_else(|| bound.slug());
        self.field_with_label(label, bound)
    }

    pub fn field_with_label<T: InputFieldType>(&mut self, label: impl Into<String>, bound: BoundValue<T>) -> InputHandle<T> {
        let mut handle = None;
        let style = BoxStyle { direction: Direction::Row, gap: size2(px(8.0), px(0.0)), ..BoxStyle::default() };
        self.push_box("field_row", style, Paint::default(), Role::Group, |ui| {
            ui.text(label.into());
            handle = Some(ui.field(bound));
        });
        handle.expect("field_row executed")
    }

    pub fn select_as<Choice: ThingChoice>(&mut self, bound: BoundValue<impl BindText>) -> InputHandle<Choice> {
        let slug = bound.slug();
        let meta = bound.meta;
        self.add_passive_control(slug, meta, bound.into_bind(None), Choice::build_control)
    }

    fn emit_inspect_box<Doc: ThingInspect>(
        &mut self,
        target: &impl InspectSource<Doc>,
        on_edit: Option<Arc<dyn Fn(&mut dyn std::any::Any, &CommandInvocation, Doc::Edit) -> Reply + Send + Sync>>,
    ) where
        Ctx: 'static,
    {
        let source = target.state_source();
        let prefix_steps = target.prefix_steps();
        let style = BoxStyle { gap: size2(px(0.0), px(4.0)), ..BoxStyle::default() };
        self.push_box("inspect", style, Paint::default(), Role::Region, |ui| {
            let mut sink = InspectUiSink { ui };
            let mut emitter = InspectEmitter { ui: &mut sink, prefix_steps, on_edit };
            Doc::inspect_fields(&source, &mut emitter);
        });
    }

    /// Emit a read-only inspector block for `target` without edit handlers or `__thing.draft`.
    pub fn inspect_readonly<Doc: ThingInspect>(&mut self, target: &impl InspectSource<Doc>)
    where
        Ctx: 'static,
    {
        self.emit_inspect_box(target, None);
    }

    // --- Repeat ---

    pub fn repeat<Item>(
        &mut self,
        collection: impl Into<Collection<Item>>,
        key_field: FieldRef<Item, impl RepeatKeyField>,
        build: impl FnOnce(&mut Ui<'_, Ctx, S::Child>, ItemHandle<Item>),
    ) {
        let next_depth = self.repeat_depth + 1;
        let (id, child_scope, mut template_nodes) =
            self.collect_sub::<S::Child>("repeat", next_depth, |inner| build(inner, ItemHandle::new()));
        let template = if template_nodes.len() == 1 {
            template_nodes.pop().expect("len == 1")
        } else {
            Node::Box(BoxNode {
                common: default_common(NodeId::new(format!("{child_scope}/item"))),
                style: BoxStyle::default(),
                paint: Paint::default(),
                role: Role::ListItem,
                children: template_nodes,
                on_pointer: None,
                on_wheel: None,
            })
        };
        self.children.push(Node::Repeat(RepeatNode {
            common: default_common(id),
            collection: collection.into().into_source(),
            key_member: MemberPath { steps: vec![key_field.step.to_member_step()] },
            template: std::boxed::Box::new(template),
        }));
    }

    // --- Internal shared helpers for scope-specific APIs ---

    fn add_button_impl<C: CaptureTuple>(&mut self, opts: ButtonOptions, captures: C, handler: HandlerFn<Ctx>) -> CommandHandle {
        let capture_ids = captures.collect_node_ids(self.state.surface_id, &self.state.interned_nodes);
        let cmd = self.state.register_command(&opts.label, self.repeat_depth, EMPTY_PAYLOAD_SCHEMA, capture_ids, opts.confirm, handler);
        let btn_id = self.next_node_id(&format!("btn_{}", opts.label));
        let txt_id = self.next_node_id(&format!("btn_label_{}", opts.label));
        self.children.push(Node::Button(ButtonNode {
            common: NodeCommon { id: btn_id, visible: opts.visible, a11y_label: opts.a11y_label, hit_mode: opts.hit_mode },
            content: vec![Node::Text(TextNode {
                common: default_common(txt_id),
                content: text_lit(opts.label),
                style_token: opts.style_token.as_str().to_string(),
                wrap: false,
                max_lines: Some(Count::new(1).expect("1 >= 0")),
                selectable: false,
                axes: Vec::new(),
                features: Vec::new(),
                palette: None,
            })],
            on_activate: cmd.as_ref(),
            enabled: opts.enabled,
            active: opts.active,
        }));
        cmd
    }

    fn add_field_on_change_impl<T: InputFieldType>(
        &mut self,
        bound: BoundValue<T>,
        make_handler: impl FnOnce(InputHandle<T>) -> HandlerFn<Ctx>,
    ) -> InputHandle<T> {
        let slug = bound.slug();
        let meta = bound.meta;
        let bind = bound.into_bind(None);
        let node_id = self.next_node_id(&slug);
        let index = self.state.intern_node(node_id.clone());
        let handle = InputHandle { surface_id: self.state.surface_id, index, _marker: PhantomData };
        let handler = make_handler(handle);
        let cmd = self.state.register_command(&slug, self.repeat_depth, EMPTY_PAYLOAD_SCHEMA, vec![node_id.clone()], None, handler);
        self.children.push(T::build_control(node_id, bind, meta, cmd.as_ref()));
        handle
    }

    fn add_modal_impl(&mut self, handler: HandlerFn<Ctx>, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let cmd = self.state.register_command("modal_dismiss", self.repeat_depth, EMPTY_PAYLOAD_SCHEMA, Vec::new(), None, handler);
        self.overlay(Anchor::Viewport, true, &cmd, build);
    }

    fn add_inspect_impl<Doc: ThingInspect>(
        &mut self,
        target: &impl InspectSource<Doc>,
        on_edit: Arc<dyn Fn(&mut Ctx, &CommandInvocation, Doc::Edit) -> Reply + Send + Sync>,
    ) where
        Ctx: 'static,
    {
        let erased: Arc<dyn Fn(&mut dyn std::any::Any, &CommandInvocation, Doc::Edit) -> Reply + Send + Sync> =
            Arc::new(move |ctx_any, inv, edit| {
                on_edit(ctx_any.downcast_mut::<Ctx>().expect("matching ProviderSurface Ctx"), inv, edit)
            });
        self.emit_inspect_box(target, Some(erased));
    }
}

impl<'a, Ctx: 'static> Ui<'a, Ctx, RootScope> {
    /// Register a surface-level keyboard shortcut.
    ///
    /// Shortcuts are compile-time restricted to [`RootScope`] and cannot be called inside
    /// [`Ui::repeat`]:
    ///
    /// ```compile_fail,E0599
    /// use thing_contract::{
    ///     DatabaseEntry, KeyModifiers, ProviderId, Segment, ShortcutKey, ThingFields, Version,
    /// };
    /// use thing_contract::authoring::{ProviderSurface, Reply, StateHandle};
    ///
    /// #[derive(Clone, Debug, PartialEq, DatabaseEntry, ThingFields)]
    /// #[cultcache(type = "example.lane.v1", schema = "example.lane.v1")]
    /// struct Lane {
    ///     #[cultcache(key = 0)]
    ///     id: String,
    /// }
    ///
    /// let _surface = ProviderSurface::<()>::build(
    ///     ProviderId::new("example.p"),
    ///     Segment::new("main").unwrap(),
    ///     Version::new(1).unwrap(),
    ///     "Lanes",
    ///     |ui| {
    ///         ui.repeat(StateHandle::<Lane>::records(), Lane::ID, |row, _item| {
    ///             row.shortcut(ShortcutKey::Space, KeyModifiers::NONE, false, |_| Reply::ok());
    ///         });
    ///     },
    /// );
    /// ```
    pub fn shortcut(
        &mut self,
        key: ShortcutKey,
        modifiers: KeyModifiers,
        allow_repeat: bool,
        on_trigger: impl Fn(&mut Ctx) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        self.state.register_shortcut(
            key,
            modifiers,
            allow_repeat,
            None,
            Arc::new(move |ctx, _inv, _interned| on_trigger(ctx)),
        )
    }

    /// Register a surface-level keyboard shortcut whose command requires user confirmation.
    pub fn shortcut_confirmed(
        &mut self,
        key: ShortcutKey,
        modifiers: KeyModifiers,
        allow_repeat: bool,
        confirm: impl Into<String>,
        on_trigger: impl Fn(&mut Ctx) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        self.state.register_shortcut(
            key,
            modifiers,
            allow_repeat,
            Some(confirm.into()),
            Arc::new(move |ctx, _inv, _interned| on_trigger(ctx)),
        )
    }
}

macro_rules! impl_ui_scope {
    ($scope:ty, [$($arg_pat:ident => $arg_ty:ty : $arg_expr:expr),*]) => {
        impl<'a, Ctx: 'static> Ui<'a, Ctx, $scope> {
            pub fn command(
                &mut self,
                name: impl Into<String>,
                on_invoke: impl Fn(&mut Ctx $(, $arg_ty)*) -> Reply + Send + Sync + 'static,
            ) -> CommandHandle {
                let name = name.into();
                self.state.register_command(
                    &name,
                    self.repeat_depth,
                    EMPTY_PAYLOAD_SCHEMA,
                    Vec::new(),
                    None,
                    Arc::new(move |ctx, _inv, _interned| {
                        let _ = &_inv;
                        on_invoke(ctx $(, ($arg_expr)(_inv))*)
                    }),
                )
            }

            pub fn on_pointer(
                &mut self,
                name: impl Into<String>,
                on_event: impl Fn(&mut Ctx $(, $arg_ty)*, PointerEventPayload) -> Reply + Send + Sync + 'static,
            ) -> PointerHandle {
                let name = name.into();
                let surface_id = self.state.surface_id;
                let repeat_depth = self.repeat_depth;
                let cmd = self.state.register_command(
                    &name,
                    repeat_depth,
                    PointerEventPayload::SCHEMA_NAME,
                    Vec::new(),
                    None,
                    Arc::new(move |ctx, inv, _interned| match wire::decode_pointer_event(&inv.payload) {
                        Ok(event) => on_event(ctx $(, ($arg_expr)(inv))*, event),
                        Err(err) => Reply::fail(err.to_string()),
                    }),
                );
                PointerHandle { surface_id, repeat_depth, id: cmd.id }
            }

            pub fn on_wheel(
                &mut self,
                name: impl Into<String>,
                on_event: impl Fn(&mut Ctx $(, $arg_ty)*, WheelEventPayload) -> Reply + Send + Sync + 'static,
            ) -> WheelHandle {
                let name = name.into();
                let surface_id = self.state.surface_id;
                let repeat_depth = self.repeat_depth;
                let cmd = self.state.register_command(
                    &name,
                    repeat_depth,
                    WheelEventPayload::SCHEMA_NAME,
                    Vec::new(),
                    None,
                    Arc::new(move |ctx, inv, _interned| match wire::decode_wheel_event(&inv.payload) {
                        Ok(event) => on_event(ctx $(, ($arg_expr)(inv))*, event),
                        Err(err) => Reply::fail(err.to_string()),
                    }),
                );
                WheelHandle { surface_id, repeat_depth, id: cmd.id }
            }

            pub fn button(
                &mut self,
                label: impl Into<String>,
                on_activate: impl Fn(&mut Ctx $(, $arg_ty)*) -> Reply + Send + Sync + 'static,
            ) -> CommandHandle {
                self.button_capturing(label, (), move |ctx $(, $arg_pat)*, ()| on_activate(ctx $(, $arg_pat)*))
            }

            pub fn button_capturing<C: CaptureTuple>(
                &mut self,
                label: impl Into<String>,
                captures: C,
                on_activate: impl Fn(&mut Ctx $(, $arg_ty)*, C::Output) -> Reply + Send + Sync + 'static,
            ) -> CommandHandle {
                self.button_with(ButtonOptions::new(label), captures, on_activate)
            }

            pub fn button_with<C: CaptureTuple>(
                &mut self,
                opts: ButtonOptions,
                captures: C,
                on_activate: impl Fn(&mut Ctx $(, $arg_ty)*, C::Output) -> Reply + Send + Sync + 'static,
            ) -> CommandHandle {
                let surface_id = self.state.surface_id;
                let cap_clone = captures.clone();
                let handler: HandlerFn<Ctx> = Arc::new(move |ctx, inv, interned| match cap_clone.decode(surface_id, interned, inv) {
                    Ok(values) => on_activate(ctx $(, ($arg_expr)(inv))*, values),
                    Err((Some(node), reason)) => Reply::deny_at(node, reason),
                    Err((None, reason)) => Reply::deny(reason),
                });
                self.add_button_impl(opts, captures, handler)
            }

            pub fn field_on_change<T: InputFieldType>(
                &mut self,
                bound: BoundValue<T>,
                on_change: impl Fn(&mut Ctx $(, $arg_ty)*, T) -> Reply + Send + Sync + 'static,
            ) -> InputHandle<T> {
                let surface_id = self.state.surface_id;
                self.add_field_on_change_impl(bound, |handle| {
                    Arc::new(move |ctx, inv, interned| match decode_captured(surface_id, interned, handle, inv) {
                        Ok(val) => on_change(ctx $(, ($arg_expr)(inv))*, val),
                        Err((Some(node), reason)) => Reply::deny_at(node, reason),
                        Err((None, reason)) => Reply::deny(reason),
                    })
                })
            }

            pub fn modal(
                &mut self,
                on_dismiss: impl Fn(&mut Ctx $(, $arg_ty)*) -> Reply + Send + Sync + 'static,
                build: impl FnOnce(&mut Ui<'_, Ctx, $scope>),
            ) {
                self.add_modal_impl(
                    Arc::new(move |ctx, _inv, _interned| {
                        let _ = &_inv;
                        on_dismiss(ctx $(, ($arg_expr)(_inv))*)
                    }),
                    build,
                );
            }

            pub fn inspect<Doc: ThingInspect>(
                &mut self,
                target: &impl InspectSource<Doc>,
                on_edit: impl Fn(&mut Ctx $(, $arg_ty)*, Doc::Edit) -> Reply + Send + Sync + 'static,
            ) {
                self.add_inspect_impl(
                    target,
                    Arc::new(move |ctx, _inv, edit| {
                        let _ = &_inv;
                        on_edit(ctx $(, ($arg_expr)(_inv))*, edit)
                    }),
                );
            }
        }
    };
}

fn scope_one(inv: &CommandInvocation) -> &str {
    inv.items[0].as_str()
}
fn scope_many(inv: &CommandInvocation) -> &[String] {
    inv.items.as_slice()
}

impl_ui_scope!(RootScope, []);
impl_ui_scope!(RepeatOneScope, [k => &str : scope_one]);
impl_ui_scope!(RepeatManyScope, [ks => &[String] : scope_many]);

// ---------------------------------------------------------------------------
// InspectEmitter (monomorphic sink hiding Ctx/Scope from ThingInspect)
// ---------------------------------------------------------------------------

trait InspectSink {
    fn next_node_id(&mut self, slug: &str) -> NodeId;
    fn push_row(&mut self, slug: &str, label: &str, control: Node);
    fn register_raw_command(
        &mut self,
        slug: &str,
        node_id: NodeId,
        handler: Box<dyn Fn(&mut dyn std::any::Any, &CommandInvocation, &[NodeId]) -> Reply + Send + Sync>,
    ) -> CommandRef;
}

struct InspectUiSink<'a, 'b, Ctx, S: TreeScope> {
    ui: &'a mut Ui<'b, Ctx, S>,
}

impl<Ctx: 'static, S: TreeScope> InspectSink for InspectUiSink<'_, '_, Ctx, S> {
    fn next_node_id(&mut self, slug: &str) -> NodeId { self.ui.next_node_id(slug) }

    fn push_row(&mut self, slug: &str, label: &str, control: Node) {
        let style = BoxStyle { direction: Direction::Row, gap: size2(px(8.0), px(0.0)), ..BoxStyle::default() };
        self.ui.push_box(&format!("row_{slug}"), style, Paint::default(), Role::Group, |row| {
            row.text(label);
            row.children.push(control);
        });
    }

    fn register_raw_command(
        &mut self,
        slug: &str,
        node_id: NodeId,
        handler: Box<dyn Fn(&mut dyn std::any::Any, &CommandInvocation, &[NodeId]) -> Reply + Send + Sync>,
    ) -> CommandRef {
        let shared: Arc<dyn Fn(&mut dyn std::any::Any, &CommandInvocation, &[NodeId]) -> Reply + Send + Sync> = Arc::from(handler);
        let depth = self.ui.repeat_depth;
        let cmd = self.ui.state.register_command(
            &format!("inspect_{slug}"),
            depth,
            EMPTY_PAYLOAD_SCHEMA,
            vec![node_id],
            None,
            Arc::new(move |ctx, inv, interned| shared(ctx as &mut dyn std::any::Any, inv, interned)),
        );
        cmd.as_ref()
    }
}

/// Emitter passed to [`ThingInspect::inspect_fields`] to build inspect rows without exposing `Ctx`.
pub struct InspectEmitter<'a, Edit> {
    ui: &'a mut dyn InspectSink,
    prefix_steps: Vec<MemberStep>,
    on_edit: Option<Arc<dyn Fn(&mut dyn std::any::Any, &CommandInvocation, Edit) -> Reply + Send + Sync>>,
}

impl<'a, Edit: 'static> InspectEmitter<'a, Edit> {
    fn build_bind(&self, source: &StateSource, step: FieldStep, format: Option<Format>) -> Bind {
        let mut steps = self.prefix_steps.clone();
        steps.push(step.to_member_step());
        Bind { source: source.clone(), member: MemberPath { steps }, format }
    }

    /// Emit an editable row for field `T` (or a read-only presentation row when in `inspect_readonly`).
    pub fn emit_input<T: InputFieldType + ReadonlyInspectField>(
        &mut self,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
        make_edit: fn(T) -> Edit,
    ) {
        let Some(on_edit) = self.on_edit.as_ref().map(Arc::clone) else {
            T::emit_readonly(self, source, step, meta, slug);
            return;
        };
        let bind = self.build_bind(source, step, None);
        let node_id = self.ui.next_node_id(&format!("inspect_{slug}"));
        let target_node = node_id.clone();
        let cmd_ref = self.ui.register_raw_command(
            slug,
            node_id.clone(),
            Box::new(move |ctx_any, inv, _interned| {
                let Some(captured) = inv.captured.iter().find(|c| c.node == target_node) else {
                    return Reply::deny_at(target_node.clone(), format!("missing captured value for '{}'", target_node.as_str()));
                };
                match T::from_input_value(&captured.value) {
                    Ok(val) => on_edit(ctx_any, inv, make_edit(val)),
                    Err(reason) => Reply::deny_at(target_node.clone(), reason),
                }
            }),
        );
        let control = T::build_control(node_id, bind, Some(meta), cmd_ref);
        self.ui.push_row(slug, meta.label, control);
    }

    /// Emit a read-only text row for field `slug`.
    pub fn emit_readonly_text(
        &mut self,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
        format: Option<Format>,
    ) {
        let bind = self.build_bind(source, step, format);
        let node_id = self.ui.next_node_id(&format!("ro_{slug}"));
        let control = Node::Text(TextNode {
            common: default_common(node_id),
            content: TextSource::Bound(bind),
            style_token: TextToken::Body.as_str().to_string(),
            wrap: true,
            max_lines: None,
            selectable: true,
            axes: Vec::new(),
            features: Vec::new(),
            palette: None,
        });
        self.ui.push_row(slug, meta.label, control);
    }

    /// Emit a non-interactive read-only boolean row matching TS/C# (`[bool]` placeholder literal,
    /// since `thing-core` `Want::Text` rejects `StateValue::Bool`).
    pub fn emit_readonly_bool(&mut self, _source: &StateSource, _step: FieldStep, meta: FieldMeta, slug: &str) {
        let node_id = self.ui.next_node_id(&format!("ro_{slug}"));
        let control = Node::Text(TextNode {
            common: default_common(node_id),
            content: text_lit("[bool]"),
            style_token: TextToken::Placeholder.as_str().to_string(),
            wrap: false,
            max_lines: Some(Count::new(1).expect("1 >= 0")),
            selectable: true,
            axes: Vec::new(),
            features: Vec::new(),
            palette: None,
        });
        self.ui.push_row(slug, meta.label, control);
    }
}

// ---------------------------------------------------------------------------
// Composition Argument Helpers
// ---------------------------------------------------------------------------

pub fn arg_text(name: impl Into<String>, value: impl Into<String>) -> Arg {
    Arg { name: name.into(), value: ArgValue::Text(TextArg { value: value.into() }) }
}
pub fn arg_number(name: impl Into<String>, value: f64) -> Arg {
    Arg { name: name.into(), value: ArgValue::Number(NumberArg { value }) }
}
pub fn arg_bool(name: impl Into<String>, value: bool) -> Arg {
    Arg { name: name.into(), value: ArgValue::Bool(BoolArg { value }) }
}
pub fn arg_bind<T>(name: impl Into<String>, bound: BoundValue<T>) -> Arg {
    Arg { name: name.into(), value: ArgValue::Bind(bound.into_bind(None)) }
}
pub fn arg_bind_formatted(name: impl Into<String>, bound: FormattedBind) -> Arg {
    Arg { name: name.into(), value: ArgValue::Bind(bound.into_bind()) }
}
pub fn arg_collection<Item>(name: impl Into<String>, collection: impl Into<Collection<Item>>) -> Arg {
    Arg { name: name.into(), value: ArgValue::Collection(CollectionArg { source: collection.into().into_source() }) }
}
pub fn arg_command(name: impl Into<String>, command: &CommandHandle) -> Arg {
    Arg { name: name.into(), value: ArgValue::Command(CommandArg { command: command.as_ref() }) }
}
pub fn arg_slot(name: impl Into<String>, nodes: Vec<Node>) -> Arg {
    Arg { name: name.into(), value: ArgValue::Slot(SlotArg { nodes }) }
}
