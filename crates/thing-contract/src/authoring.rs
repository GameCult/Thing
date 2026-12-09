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
//!     |ui| {
//!         ui.text(state.field(Stats::COUNT));
//!     },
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
//!     |ui| {
//!         ui.text(state.field(Flags::ACTIVE));
//!     },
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
//!     |ui| {
//!         ui.text(state.field(Stats::COUNT).format(NumberFormat::fixed(0)));
//!     },
//! );
//! assert_eq!(surface.document().title, "Stats");
//! ```

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::Result;
use cultcache_rs::DatabaseEntry;

use crate::{
    AffixFormat, Anchor, Arg, ArgValue, Bind, BoolArg, BoolLiteral, BoolSource, BoxNode, BoxStyle, ButtonNode,
    CollectionArg, CollectionSource, ColorRef, CommandArg, CommandDecl, CommandId, CommandIdRef, CommandInvocation,
    CommandRef, CommandResult, CompositionRef, ContentAlign, Count, Dimension, Direction, Display, Edges, Effect,
    EmbedNode, Format, ImageFit, ImageNode, InputKind, InputValue, ItemAlign, LiteralOptions, MemberIndex, MemberName,
    MemberPath, MemberStep, Node, NodeCommon, NodeId, NumberArg, NumberFormat, NumberLiteral, NumberSource,
    OpenExternalEffect, OpenSurfaceEffect, OptionList, Overflow, OverlayNode, Paint, PlotMark, PlotNode, Position,
    ProviderId, RecordKey, RecordsSource, RepeatNode, Rgba, Role, Scalar, SchemaId, Segment, SelectNode, SelectOption,
    Seq, Size2, SliderNode, SlotArg, StateRef, StateSource, SurfaceDocument, TextArg, TextInputNode, TextLiteral,
    TextNode, TextSource, ThemeToken, ToggleNode, UseNode, Version, Wrap, wire,
};

const DRAFT_COMMAND_ID: &str = "__thing.draft";
const EMPTY_PAYLOAD_SCHEMA: &str = "gamecult.thing.empty.v1";

static NEXT_SURFACE_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

// ---------------------------------------------------------------------------
// Units, Tokens, and Style Defaults
// ---------------------------------------------------------------------------

/// Pixel length dimension.
pub fn px(value: f64) -> Dimension {
    Dimension::Px(Scalar { value })
}

/// Percentage length dimension (`0.0..=100.0`).
pub fn pct(value: f64) -> Dimension {
    Dimension::Percent(Scalar { value })
}

/// Grid fractional track dimension.
pub fn fr(value: f64) -> Dimension {
    Dimension::Fr(Scalar { value })
}

/// Content-sized dimension.
pub fn content() -> Dimension {
    Dimension::Content
}

/// Auto dimension.
pub fn auto() -> Dimension {
    Dimension::Auto
}

/// Uniform edges on all four sides.
pub fn edges(all: Dimension) -> Edges {
    Edges { top: all.clone(), right: all.clone(), bottom: all.clone(), left: all }
}

/// Symmetric horizontal and vertical edges.
pub fn edges_xy(horizontal: Dimension, vertical: Dimension) -> Edges {
    Edges { top: vertical.clone(), right: horizontal.clone(), bottom: vertical, left: horizontal }
}

/// Two-axis size.
pub fn size2(width: Dimension, height: Dimension) -> Size2 {
    Size2 { width, height }
}

/// Literal RGBA color reference.
pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> ColorRef {
    ColorRef::Rgba(Rgba { r, g, b, a })
}

impl Default for Edges {
    fn default() -> Self {
        edges(px(0.0))
    }
}

impl Default for Size2 {
    fn default() -> Self {
        size2(auto(), auto())
    }
}

impl Default for Paint {
    fn default() -> Self {
        Self { background: None, border: None, radius: 0.0 }
    }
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
        }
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

/// Built-in color tokens matching `thing-core`'s `Theme::std()` palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorToken {
    Surface,
    Error,
    Placeholder,
    Scrim,
    ScrollbarThumb,
    ControlFill,
    ControlBorder,
    ControlAccent,
    ControlText,
    ControlDisabled,
    PlotMark,
    Focus,
    Selection,
    Caret,
    Composition,
}

impl ColorToken {
    /// All built-in color tokens present in `Theme::std()`.
    pub const ALL: &'static [Self] = &[
        Self::Surface,
        Self::Error,
        Self::Placeholder,
        Self::Scrim,
        Self::ScrollbarThumb,
        Self::ControlFill,
        Self::ControlBorder,
        Self::ControlAccent,
        Self::ControlText,
        Self::ControlDisabled,
        Self::PlotMark,
        Self::Focus,
        Self::Selection,
        Self::Caret,
        Self::Composition,
    ];

    /// The exact wire token name in `Theme::std()`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Surface => "thing.surface",
            Self::Error => "thing.error",
            Self::Placeholder => "thing.placeholder",
            Self::Scrim => "thing.scrim",
            Self::ScrollbarThumb => "thing.scrollbar.thumb",
            Self::ControlFill => "thing.control.fill",
            Self::ControlBorder => "thing.control.border",
            Self::ControlAccent => "thing.control.accent",
            Self::ControlText => "thing.control.text",
            Self::ControlDisabled => "thing.control.disabled",
            Self::PlotMark => "thing.plot.mark",
            Self::Focus => "thing.focus",
            Self::Selection => "thing.selection",
            Self::Caret => "thing.caret",
            Self::Composition => "thing.composition",
        }
    }

    /// Convert to a wire [`ColorRef`].
    pub fn into_color_ref(self) -> ColorRef {
        ColorRef::Token(ThemeToken { name: self.as_str().to_string() })
    }
}

impl From<ColorToken> for ColorRef {
    fn from(token: ColorToken) -> Self {
        token.into_color_ref()
    }
}

/// Built-in text style tokens matching `thing-core`'s `Theme::std()` text styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextToken {
    Title,
    Body,
    Text,
    Placeholder,
}

impl TextToken {
    /// All built-in text tokens present in `Theme::std()`.
    pub const ALL: &'static [Self] = &[Self::Title, Self::Body, Self::Text, Self::Placeholder];

    /// The exact wire token name in `Theme::std()`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Body => "body",
            Self::Text => "thing.text",
            Self::Placeholder => "thing.text.placeholder",
        }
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
            Self::Index(index) => {
                MemberStep::Index(MemberIndex { index: Count::new(index as i32).expect("valid field slot") })
            }
        }
    }

    fn slug(self) -> String {
        match self {
            Self::Name(name) => name.to_string(),
            Self::Index(index) => format!("slot_{index}"),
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
    pub is_choice: bool,
}

/// Typed compile-time witness for one field of `Doc` with Rust value type `T`.
pub struct FieldRef<Doc, T> {
    pub step: FieldStep,
    pub meta: FieldMeta,
    _marker: PhantomData<fn() -> (Doc, T)>,
}

impl<Doc, T> FieldRef<Doc, T> {
    /// Construct a `FieldRef`. Typically emitted by `#[derive(ThingFields)]`.
    pub const fn new(step: FieldStep, meta: FieldMeta) -> Self {
        Self { step, meta, _marker: PhantomData }
    }
}

impl<Doc, T> Clone for FieldRef<Doc, T> {
    fn clone(&self) -> Self {
        *self
    }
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
        Self {
            provider: self.provider.clone(),
            schema: self.schema.clone(),
            key: self.key.clone(),
            _marker: PhantomData,
        }
    }
}

impl<Doc: DatabaseEntry> StateHandle<Doc> {
    /// Reference a state record published by the surface's own provider under `Doc::SCHEMA_NAME`.
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            provider: None,
            schema: SchemaId::new(Doc::SCHEMA_NAME),
            key: RecordKey::new(key),
            _marker: PhantomData,
        }
    }

    /// Reference a state record published by an explicit `provider`.
    pub fn from_provider(provider: ProviderId, key: impl Into<String>) -> Self {
        Self {
            provider: Some(provider),
            schema: SchemaId::new(Doc::SCHEMA_NAME),
            key: RecordKey::new(key),
            _marker: PhantomData,
        }
    }

    /// A collection of all records of `Doc` belonging to the surface's provider.
    pub fn records() -> Collection<Doc> {
        Collection {
            source: CollectionSource::Records(RecordsSource {
                provider: None,
                schema: SchemaId::new(Doc::SCHEMA_NAME),
                key_prefix: String::new(),
            }),
            _marker: PhantomData,
        }
    }

    /// A collection of all records of `Doc` belonging to `provider` matching `key_prefix`.
    pub fn records_from(provider: ProviderId, key_prefix: impl Into<String>) -> Collection<Doc> {
        Collection {
            source: CollectionSource::Records(RecordsSource {
                provider: Some(provider),
                schema: SchemaId::new(Doc::SCHEMA_NAME),
                key_prefix: key_prefix.into(),
            }),
            _marker: PhantomData,
        }
    }
}

impl<Doc> StateHandle<Doc> {
    /// Reference a state record using an explicit schema id and record key.
    pub fn with_schema(provider: Option<ProviderId>, schema: SchemaId, key: RecordKey) -> Self {
        Self { provider, schema, key, _marker: PhantomData }
    }

    /// Bind a field of `Doc`.
    pub fn field<T>(&self, field: FieldRef<Doc, T>) -> BoundValue<T> {
        BoundValue {
            source: StateSource::Record(self.record_ref()),
            steps: vec![field.step.to_member_step()],
            meta: Some(field.meta),
            _marker: PhantomData,
        }
    }

    /// Bind a list field of `Doc` as a typed [`Collection`].
    pub fn collection<Item>(&self, field: FieldRef<Doc, Vec<Item>>) -> Collection<Item> {
        Collection {
            source: CollectionSource::Member(Bind {
                source: StateSource::Record(self.record_ref()),
                member: MemberPath { steps: vec![field.step.to_member_step()] },
                format: None,
            }),
            _marker: PhantomData,
        }
    }

    pub fn provider(&self) -> Option<&ProviderId> {
        self.provider.as_ref()
    }

    pub fn schema(&self) -> &SchemaId {
        &self.schema
    }

    pub fn key(&self) -> &RecordKey {
        &self.key
    }

    pub fn record_ref(&self) -> StateRef {
        StateRef {
            provider: self.provider.clone(),
            schema: self.schema.clone(),
            key: self.key.clone(),
        }
    }
}

/// Typed handle to the current item inside a [`Ui::repeat`] template.
pub struct ItemHandle<Doc> {
    _marker: PhantomData<fn() -> Doc>,
}

impl<Doc> Clone for ItemHandle<Doc> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Doc> Copy for ItemHandle<Doc> {}

impl<Doc> Default for ItemHandle<Doc> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Doc> ItemHandle<Doc> {
    pub const fn new() -> Self {
        Self { _marker: PhantomData }
    }

    /// Bind a field of the current repeat item.
    pub fn field<T>(&self, field: FieldRef<Doc, T>) -> BoundValue<T> {
        BoundValue {
            source: StateSource::Item,
            steps: vec![field.step.to_member_step()],
            meta: Some(field.meta),
            _marker: PhantomData,
        }
    }

    /// Bind a nested list field of the current repeat item as a [`Collection`].
    pub fn collection<Sub>(&self, field: FieldRef<Doc, Vec<Sub>>) -> Collection<Sub> {
        Collection {
            source: CollectionSource::Member(Bind {
                source: StateSource::Item,
                member: MemberPath { steps: vec![field.step.to_member_step()] },
                format: None,
            }),
            _marker: PhantomData,
        }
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
        Self {
            source: self.source.clone(),
            steps: self.steps.clone(),
            meta: self.meta,
            _marker: PhantomData,
        }
    }
}

impl<T> BoundValue<T> {
    /// Extend this binding into a nested `CultSlots` struct field.
    pub fn field<Sub>(&self, next: FieldRef<T, Sub>) -> BoundValue<Sub> {
        let mut steps = self.steps.clone();
        steps.push(next.step.to_member_step());
        BoundValue { source: self.source.clone(), steps, meta: Some(next.meta), _marker: PhantomData }
    }

    /// Extend this binding into a nested list field as a [`Collection`].
    pub fn collection<Item>(&self, next: FieldRef<T, Vec<Item>>) -> Collection<Item> {
        let mut steps = self.steps.clone();
        steps.push(next.step.to_member_step());
        Collection {
            source: CollectionSource::Member(Bind {
                source: self.source.clone(),
                member: MemberPath { steps },
                format: None,
            }),
            _marker: PhantomData,
        }
    }

    /// Lower to the underlying wire [`Bind`].
    pub fn into_bind(self, format: Option<Format>) -> Bind {
        Bind { source: self.source, member: MemberPath { steps: self.steps }, format }
    }

    pub fn meta(&self) -> Option<FieldMeta> {
        self.meta
    }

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
    /// Format a numeric binding with a [`NumberFormat`] for display as text.
    pub fn format(self, format: NumberFormat) -> FormattedBind {
        FormattedBind { bind: self.into_bind(Some(Format::Number(format))) }
    }

    /// Format a numeric duration (in seconds) as human-readable text (`1m 05s`).
    pub fn duration(self) -> FormattedBind {
        FormattedBind { bind: self.into_bind(Some(Format::Duration)) }
    }
}

impl<T: TimestampField> BoundValue<T> {
    /// Format a Unix-seconds number or validate an RFC 3339 timestamp string for text display.
    pub fn timestamp(self) -> FormattedBind {
        FormattedBind { bind: self.into_bind(Some(Format::Timestamp)) }
    }
}

impl<T: BindText> BoundValue<T> {
    /// Wrap a text binding with prefix and suffix text.
    pub fn affix(self, prefix: impl Into<String>, suffix: impl Into<String>) -> FormattedBind {
        FormattedBind {
            bind: self.into_bind(Some(Format::Affix(AffixFormat {
                prefix: prefix.into(),
                suffix: suffix.into(),
            }))),
        }
    }
}

/// A binding explicitly formatted for text display.
#[derive(Clone, Debug, PartialEq)]
pub struct FormattedBind {
    bind: Bind,
}

impl FormattedBind {
    pub fn into_bind(self) -> Bind {
        self.bind
    }
}

/// Typed collection source for [`Ui::repeat`].
pub struct Collection<Item> {
    source: CollectionSource,
    _marker: PhantomData<fn() -> Item>,
}

impl<Item> Clone for Collection<Item> {
    fn clone(&self) -> Self {
        Self { source: self.source.clone(), _marker: PhantomData }
    }
}

impl<Item> Collection<Item> {
    /// Filter a `Records` collection by key prefix.
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        if let CollectionSource::Records(ref mut rec) = self.source {
            rec.key_prefix = prefix.into();
        }
        self
    }

    /// Target a specific provider on a `Records` collection.
    pub fn from_provider(mut self, provider: ProviderId) -> Self {
        if let CollectionSource::Records(ref mut rec) = self.source {
            rec.provider = Some(provider);
        }
        self
    }

    pub fn into_source(self) -> CollectionSource {
        self.source
    }
}

impl<Item> From<&Collection<Item>> for Collection<Item> {
    fn from(value: &Collection<Item>) -> Self {
        value.clone()
    }
}

// ---------------------------------------------------------------------------
// Type-Safety Marker Traits (BindText, NumericField, RepeatKeyField, Series)
// ---------------------------------------------------------------------------

/// Marker trait for types that may be bound directly to a text site without formatting.
///
/// Numeric types (`i64`, `f64`, ...) and `bool` intentionally do NOT implement `BindText`:
/// Thing never coerces numbers or booleans to text at bind time.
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

/// Numeric Rust field types that support [`BoundValue::format`] and [`BoundValue::duration`].
pub trait NumericField: Sized + 'static {
    const DEFAULT_PRECISION: u16;
}

impl NumericField for i8 {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for i16 {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for i32 {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for i64 {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for isize {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for u8 {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for u16 {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for u32 {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for u64 {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for usize {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for f32 {
    const DEFAULT_PRECISION: u16 = 2;
}
impl NumericField for f64 {
    const DEFAULT_PRECISION: u16 = 2;
}
impl NumericField for Count {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for Version {
    const DEFAULT_PRECISION: u16 = 0;
}
impl NumericField for Seq {
    const DEFAULT_PRECISION: u16 = 0;
}

/// Field types accepted by `Format::Timestamp`.
pub trait TimestampField {}
impl<T: NumericField> TimestampField for T {}
impl TimestampField for String {}
impl TimestampField for &str {}

/// Field types valid as a [`RepeatNode`] `key_member` (`Text` or `Int` in `thing-core`).
pub trait RepeatKeyField {}
impl RepeatKeyField for String {}
impl RepeatKeyField for Segment {}
impl RepeatKeyField for i8 {}
impl RepeatKeyField for i16 {}
impl RepeatKeyField for i32 {}
impl RepeatKeyField for i64 {}
impl RepeatKeyField for isize {}
impl RepeatKeyField for u8 {}
impl RepeatKeyField for u16 {}
impl RepeatKeyField for u32 {}
impl RepeatKeyField for u64 {}
impl RepeatKeyField for usize {}
impl RepeatKeyField for Count {}
impl RepeatKeyField for Version {}
impl RepeatKeyField for Seq {}

/// Values accepted by [`Ui::text`], [`Ui::title`], [`Ui::text_styled`], and [`Ui::image`] `alt`.
pub trait IntoTextSource {
    fn into_text_source(self) -> TextSource;
}

impl IntoTextSource for &str {
    fn into_text_source(self) -> TextSource {
        TextSource::Literal(TextLiteral { value: self.to_string() })
    }
}

impl IntoTextSource for String {
    fn into_text_source(self) -> TextSource {
        TextSource::Literal(TextLiteral { value: self })
    }
}

impl IntoTextSource for &String {
    fn into_text_source(self) -> TextSource {
        TextSource::Literal(TextLiteral { value: self.clone() })
    }
}

impl IntoTextSource for FormattedBind {
    fn into_text_source(self) -> TextSource {
        TextSource::Bound(self.bind)
    }
}

impl<T: BindText> IntoTextSource for BoundValue<T> {
    fn into_text_source(self) -> TextSource {
        TextSource::Bound(self.into_bind(None))
    }
}

impl<T: BindText> IntoTextSource for &BoundValue<T> {
    fn into_text_source(self) -> TextSource {
        TextSource::Bound(self.clone().into_bind(None))
    }
}

/// Values accepted at boolean sites (`enabled`, `visible`).
pub trait IntoBoolSource {
    fn into_bool_source(self) -> BoolSource;
}

impl IntoBoolSource for bool {
    fn into_bool_source(self) -> BoolSource {
        BoolSource::Literal(BoolLiteral { value: self })
    }
}

impl IntoBoolSource for BoundValue<bool> {
    fn into_bool_source(self) -> BoolSource {
        BoolSource::Bound(self.into_bind(None))
    }
}

impl IntoBoolSource for &BoundValue<bool> {
    fn into_bool_source(self) -> BoolSource {
        BoolSource::Bound(self.clone().into_bind(None))
    }
}

/// Values accepted at numeric series sites (`Ui::plot`).
pub trait BindSeries {
    fn into_series_bind(self) -> Bind;
}

macro_rules! impl_bind_series {
    ($($elem:ty),* $(,)?) => {
        $(
            impl BindSeries for BoundValue<Vec<$elem>> {
                fn into_series_bind(self) -> Bind {
                    self.into_bind(None)
                }
            }
            impl BindSeries for &BoundValue<Vec<$elem>> {
                fn into_series_bind(self) -> Bind {
                    self.clone().into_bind(None)
                }
            }
        )*
    };
}

impl_bind_series!(f64, f32, i64, i32, u64, u32);

// ---------------------------------------------------------------------------
// ThingChoice, InputFieldType, and ThingInspect Traits
// ---------------------------------------------------------------------------

/// Closed wire-string enum generated by `#[derive(ThingChoice)]`.
pub trait ThingChoice: Clone + PartialEq + Eq + 'static {
    const ALL: &'static [Self];

    fn as_wire(&self) -> &'static str;
    fn from_wire(wire: &str) -> Option<Self>;
    fn label(&self) -> &'static str;

    fn options() -> Vec<SelectOption> {
        Self::ALL
            .iter()
            .map(|variant| SelectOption {
                value: variant.as_wire().to_string(),
                label: variant.label().to_string(),
            })
            .collect()
    }
}

/// Maps a Rust field type to its interactive Thing input control and wire capture decoder.
pub trait InputFieldType: Sized + 'static {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node;
    fn from_input_value(value: &InputValue) -> Result<Self, String>;
}

/// Trait implemented by editable field types inside `#[derive(ThingFields)]` inspectors.
pub trait InspectInputField: InputFieldType {
    fn emit_editable<Edit: 'static>(
        emitter: &mut InspectEmitter<'_, Edit>,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
        make_edit: fn(Self) -> Edit,
    );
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

/// Generated by `#[derive(ThingFields)]` for types whose fields can be inspected in UI.
pub trait ThingInspect: Sized + 'static {
    type Edit: Clone + std::fmt::Debug + PartialEq + 'static;

    fn inspect_fields<'a>(source: &StateSource, emitter: &mut InspectEmitter<'a, Self::Edit>);
}

/// Target passed to `Ui::inspect` / `Ui::inspect_readonly` (`StateHandle<Doc>`, `ItemHandle<Doc>`,
/// or nested `BoundValue<Doc>`).
pub trait InspectSource<Doc> {
    fn state_source(&self) -> StateSource;
    fn prefix_steps(&self) -> Vec<MemberStep>;
}

impl<Doc> InspectSource<Doc> for StateHandle<Doc> {
    fn state_source(&self) -> StateSource {
        StateSource::Record(self.record_ref())
    }

    fn prefix_steps(&self) -> Vec<MemberStep> {
        Vec::new()
    }
}

impl<Doc> InspectSource<Doc> for &StateHandle<Doc> {
    fn state_source(&self) -> StateSource {
        StateSource::Record(self.record_ref())
    }

    fn prefix_steps(&self) -> Vec<MemberStep> {
        Vec::new()
    }
}

impl<Doc> InspectSource<Doc> for ItemHandle<Doc> {
    fn state_source(&self) -> StateSource {
        StateSource::Item
    }

    fn prefix_steps(&self) -> Vec<MemberStep> {
        Vec::new()
    }
}

impl<Doc> InspectSource<Doc> for &ItemHandle<Doc> {
    fn state_source(&self) -> StateSource {
        StateSource::Item
    }

    fn prefix_steps(&self) -> Vec<MemberStep> {
        Vec::new()
    }
}

impl<Doc> InspectSource<Doc> for BoundValue<Doc> {
    fn state_source(&self) -> StateSource {
        self.source.clone()
    }

    fn prefix_steps(&self) -> Vec<MemberStep> {
        self.steps.clone()
    }
}

impl<Doc> InspectSource<Doc> for &BoundValue<Doc> {
    fn state_source(&self) -> StateSource {
        self.source.clone()
    }

    fn prefix_steps(&self) -> Vec<MemberStep> {
        self.steps.clone()
    }
}

// --- InputFieldType / InspectInputField / ReadonlyInspectField impls ---

fn text_input_node(
    node_id: NodeId,
    bind: Bind,
    meta: Option<FieldMeta>,
    input_kind: InputKind,
    on_change: CommandRef,
) -> Node {
    let multiline = meta.is_some_and(|m| m.multiline);
    let placeholder_text = meta.and_then(|m| m.placeholder).unwrap_or("");
    Node::TextInput(TextInputNode {
        common: NodeCommon { id: node_id, visible: BoolSource::Literal(BoolLiteral { value: true }), a11y_label: None },
        multiline,
        input_kind,
        placeholder: TextSource::Literal(TextLiteral { value: placeholder_text.to_string() }),
        initial: TextSource::Bound(bind),
        submit: on_change,
    })
}

impl InputFieldType for String {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        text_input_node(node_id, bind, meta, InputKind::Text, on_change)
    }

    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        match value {
            InputValue::Text(t) => Ok(t.value.clone()),
            InputValue::Choice(c) => Ok(c.value.clone()),
            _ => Err("expected text input".into()),
        }
    }
}

impl InspectInputField for String {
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

impl ReadonlyInspectField for String {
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

impl InputFieldType for Option<String> {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        text_input_node(node_id, bind, meta, InputKind::Text, on_change)
    }

    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        let s = String::from_input_value(value)?;
        Ok(if s.is_empty() { None } else { Some(s) })
    }
}

impl InspectInputField for Option<String> {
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

impl ReadonlyInspectField for Option<String> {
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

impl InputFieldType for Segment {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        text_input_node(node_id, bind, meta, InputKind::Text, on_change)
    }

    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        let raw = String::from_input_value(value)?;
        Segment::new(raw).map_err(|err| err.to_string())
    }
}

impl InspectInputField for Segment {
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

impl ReadonlyInspectField for Segment {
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

impl InputFieldType for bool {
    fn build_control(node_id: NodeId, bind: Bind, _meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        Node::Toggle(ToggleNode {
            common: NodeCommon { id: node_id, visible: BoolSource::Literal(BoolLiteral { value: true }), a11y_label: None },
            checked: BoolSource::Bound(bind),
            on_change,
        })
    }

    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        match value {
            InputValue::Bool(b) => Ok(b.value),
            _ => Err("expected boolean input".into()),
        }
    }
}

impl InspectInputField for bool {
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

impl ReadonlyInspectField for bool {
    fn emit_readonly<Edit: 'static>(
        emitter: &mut InspectEmitter<'_, Edit>,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
    ) {
        emitter.emit_readonly_toggle(source, step, meta, slug);
    }
}

fn build_numeric_control(
    node_id: NodeId,
    mut bind: Bind,
    meta: Option<FieldMeta>,
    precision: u16,
    on_change: CommandRef,
) -> Node {
    if let Some((min, max)) = meta.and_then(|m| m.range) {
        let step = meta.and_then(|m| m.step).unwrap_or(if precision == 0 { 1.0 } else { 0.1 });
        return Node::Slider(SliderNode {
            common: NodeCommon {
                id: node_id,
                visible: BoolSource::Literal(BoolLiteral { value: true }),
                a11y_label: None,
            },
            min,
            max,
            step,
            value: NumberSource::Bound(bind),
            commit: on_change,
        });
    }
    if bind.format.is_none() {
        bind.format = Some(Format::Number(NumberFormat::fixed(precision)));
    }
    text_input_node(node_id, bind, meta, InputKind::Number, on_change)
}

fn parse_float_input(value: &InputValue) -> Result<f64, String> {
    let v = match value {
        InputValue::Number(n) => n.value,
        InputValue::Text(t) => t
            .value
            .trim()
            .parse::<f64>()
            .map_err(|_| "expected numeric input".to_string())?,
        _ => return Err("expected numeric input".into()),
    };
    if v.is_finite() { Ok(v) } else { Err("numeric input must be finite".into()) }
}

impl InputFieldType for f64 {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        build_numeric_control(node_id, bind, meta, Self::DEFAULT_PRECISION, on_change)
    }

    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        parse_float_input(value)
    }
}

impl InputFieldType for f32 {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        build_numeric_control(node_id, bind, meta, Self::DEFAULT_PRECISION, on_change)
    }

    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        let v = parse_float_input(value)? as f32;
        if v.is_finite() { Ok(v) } else { Err("numeric input out of f32 range".into()) }
    }
}

macro_rules! impl_int_input {
    ($($ty:ty),* $(,)?) => {
        $(
            impl InputFieldType for $ty {
                fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
                    build_numeric_control(node_id, bind, meta, Self::DEFAULT_PRECISION, on_change)
                }

                fn from_input_value(value: &InputValue) -> Result<Self, String> {
                    match value {
                        InputValue::Text(t) => t
                            .value
                            .trim()
                            .parse::<Self>()
                            .map_err(|_| format!("expected integer for {}", stringify!($ty))),
                        InputValue::Number(n) => {
                            if !n.value.is_finite() || n.value.fract() != 0.0 {
                                return Err(format!("expected whole integer for {}", stringify!($ty)));
                            }
                            let rounded = n.value as i128;
                            // Guard float saturation outside i128/type bounds
                            if (rounded as f64) != n.value {
                                return Err(format!("integer out of range for {}", stringify!($ty)));
                            }
                            Self::try_from(rounded)
                                .map_err(|_| format!("integer out of range for {}", stringify!($ty)))
                        }
                        _ => Err("expected integer input".into()),
                    }
                }
            }
        )*
    };
}

impl_int_input!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);

impl InputFieldType for Count {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        build_numeric_control(node_id, bind, meta, Self::DEFAULT_PRECISION, on_change)
    }

    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        let n = i32::from_input_value(value)?;
        Count::new(n).map_err(|err| err.to_string())
    }
}

impl InputFieldType for Version {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        build_numeric_control(node_id, bind, meta, Self::DEFAULT_PRECISION, on_change)
    }

    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        let n = i64::from_input_value(value)?;
        Version::new(n).map_err(|err| err.to_string())
    }
}

impl InputFieldType for Seq {
    fn build_control(node_id: NodeId, bind: Bind, meta: Option<FieldMeta>, on_change: CommandRef) -> Node {
        build_numeric_control(node_id, bind, meta, Self::DEFAULT_PRECISION, on_change)
    }

    fn from_input_value(value: &InputValue) -> Result<Self, String> {
        let n = i32::from_input_value(value)?;
        Seq::new(n).map_err(|err| err.to_string())
    }
}

macro_rules! impl_numeric_inspect {
    ($($ty:ty),* $(,)?) => {
        $(
            impl InspectInputField for $ty {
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

            impl ReadonlyInspectField for $ty {
                fn emit_readonly<Edit: 'static>(
                    emitter: &mut InspectEmitter<'_, Edit>,
                    source: &StateSource,
                    step: FieldStep,
                    meta: FieldMeta,
                    slug: &str,
                ) {
                    emitter.emit_readonly_text(
                        source,
                        step,
                        meta,
                        slug,
                        Some(Format::Number(NumberFormat::fixed(Self::DEFAULT_PRECISION))),
                    );
                }
            }
        )*
    };
}

impl_numeric_inspect!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64, Count, Version, Seq);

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
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for InputHandle<T> {}

fn resolve_input_node(
    surface_id: u64,
    interned: &[NodeId],
    handle_surface_id: u64,
    index: usize,
) -> NodeId {
    assert_eq!(
        handle_surface_id, surface_id,
        "InputHandle used on a different ProviderSurface than the one that created it"
    );
    interned
        .get(index)
        .expect("InputHandle index out of bounds for ProviderSurface")
        .clone()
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

/// Captures passed to [`Ui::button_capturing`] and [`Ui::button_with`]: `()`, a bare
/// [`InputHandle<A>`], or tuples of `1..=4` [`InputHandle`]s.
pub trait CaptureTuple: Clone + Send + Sync + 'static {
    type Output;

    fn collect_node_ids(&self, surface_id: u64, interned: &[NodeId]) -> Vec<NodeId>;
    fn decode(&self, surface_id: u64, interned: &[NodeId], invocation: &CommandInvocation) -> Result<Self::Output, (Option<NodeId>, String)>;
}

impl CaptureTuple for () {
    type Output = ();

    fn collect_node_ids(&self, _surface_id: u64, _interned: &[NodeId]) -> Vec<NodeId> {
        Vec::new()
    }

    fn decode(&self, _surface_id: u64, _interned: &[NodeId], _invocation: &CommandInvocation) -> Result<(), (Option<NodeId>, String)> {
        Ok(())
    }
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

impl<A: InputFieldType> CaptureTuple for (InputHandle<A>,) {
    type Output = (A,);

    fn collect_node_ids(&self, surface_id: u64, interned: &[NodeId]) -> Vec<NodeId> {
        vec![resolve_input_node(surface_id, interned, self.0.surface_id, self.0.index)]
    }

    fn decode(&self, surface_id: u64, interned: &[NodeId], invocation: &CommandInvocation) -> Result<(A,), (Option<NodeId>, String)> {
        Ok((decode_captured(surface_id, interned, self.0, invocation)?,))
    }
}

impl<A: InputFieldType, B: InputFieldType> CaptureTuple for (InputHandle<A>, InputHandle<B>) {
    type Output = (A, B);

    fn collect_node_ids(&self, surface_id: u64, interned: &[NodeId]) -> Vec<NodeId> {
        vec![
            resolve_input_node(surface_id, interned, self.0.surface_id, self.0.index),
            resolve_input_node(surface_id, interned, self.1.surface_id, self.1.index),
        ]
    }

    fn decode(&self, surface_id: u64, interned: &[NodeId], invocation: &CommandInvocation) -> Result<(A, B), (Option<NodeId>, String)> {
        Ok((
            decode_captured(surface_id, interned, self.0, invocation)?,
            decode_captured(surface_id, interned, self.1, invocation)?,
        ))
    }
}

impl<A: InputFieldType, B: InputFieldType, C: InputFieldType> CaptureTuple
    for (InputHandle<A>, InputHandle<B>, InputHandle<C>)
{
    type Output = (A, B, C);

    fn collect_node_ids(&self, surface_id: u64, interned: &[NodeId]) -> Vec<NodeId> {
        vec![
            resolve_input_node(surface_id, interned, self.0.surface_id, self.0.index),
            resolve_input_node(surface_id, interned, self.1.surface_id, self.1.index),
            resolve_input_node(surface_id, interned, self.2.surface_id, self.2.index),
        ]
    }

    fn decode(&self, surface_id: u64, interned: &[NodeId], invocation: &CommandInvocation) -> Result<(A, B, C), (Option<NodeId>, String)> {
        Ok((
            decode_captured(surface_id, interned, self.0, invocation)?,
            decode_captured(surface_id, interned, self.1, invocation)?,
            decode_captured(surface_id, interned, self.2, invocation)?,
        ))
    }
}

impl<A: InputFieldType, B: InputFieldType, C: InputFieldType, D: InputFieldType> CaptureTuple
    for (InputHandle<A>, InputHandle<B>, InputHandle<C>, InputHandle<D>)
{
    type Output = (A, B, C, D);

    fn collect_node_ids(&self, surface_id: u64, interned: &[NodeId]) -> Vec<NodeId> {
        vec![
            resolve_input_node(surface_id, interned, self.0.surface_id, self.0.index),
            resolve_input_node(surface_id, interned, self.1.surface_id, self.1.index),
            resolve_input_node(surface_id, interned, self.2.surface_id, self.2.index),
            resolve_input_node(surface_id, interned, self.3.surface_id, self.3.index),
        ]
    }

    fn decode(&self, surface_id: u64, interned: &[NodeId], invocation: &CommandInvocation) -> Result<(A, B, C, D), (Option<NodeId>, String)> {
        Ok((
            decode_captured(surface_id, interned, self.0, invocation)?,
            decode_captured(surface_id, interned, self.1, invocation)?,
            decode_captured(surface_id, interned, self.2, invocation)?,
            decode_captured(surface_id, interned, self.3, invocation)?,
        ))
    }
}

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
    Completed {
        source_version: Option<Version>,
        clear_drafts: bool,
        effect: Option<Effect>,
    },
    Denied {
        reason: String,
        target: DenyTarget,
    },
    Failed {
        reason: String,
    },
    Pending {
        message: String,
    },
}

/// Typed command handler response lowered to [`CommandResult`] by [`ProviderSurface`].
#[derive(Clone, Debug)]
pub struct Reply {
    kind: ReplyKind,
}

impl Reply {
    /// Complete the command and clear captured drafts.
    pub fn ok() -> Self {
        Self { kind: ReplyKind::Completed { source_version: None, clear_drafts: true, effect: None } }
    }

    /// Complete the command, reporting the new state `source_version` and clearing drafts.
    pub fn completed(source_version: Version) -> Self {
        Self { kind: ReplyKind::Completed { source_version: Some(source_version), clear_drafts: true, effect: None } }
    }

    /// Complete the command with an `OpenSurface` effect.
    pub fn open_surface(surface_key: impl Into<String>) -> Self {
        Self::ok().with_effect(Effect::OpenSurface(OpenSurfaceEffect { key: surface_key.into() }))
    }

    /// Complete the command with an `OpenExternal` effect resuming through `resume`.
    pub fn open_external(url: impl Into<String>, resume: &CommandHandle) -> Self {
        Self::ok().with_effect(Effect::OpenExternal(OpenExternalEffect {
            url: url.into(),
            resume: resume.as_ref(),
        }))
    }

    /// Deny the command on the activating node.
    pub fn deny(reason: impl Into<String>) -> Self {
        Self { kind: ReplyKind::Denied { reason: reason.into(), target: DenyTarget::None } }
    }

    /// Deny the command, attributing the denial mark to `handle`.
    pub fn deny_node<T>(handle: InputHandle<T>, reason: impl Into<String>) -> Self {
        Self {
            kind: ReplyKind::Denied {
                reason: reason.into(),
                target: DenyTarget::Handle { surface_id: handle.surface_id, index: handle.index },
            },
        }
    }

    /// Deny the command, attributing the denial mark to `node`.
    pub fn deny_at(node: NodeId, reason: impl Into<String>) -> Self {
        Self { kind: ReplyKind::Denied { reason: reason.into(), target: DenyTarget::Node(node) } }
    }

    /// Fail the command invocation.
    pub fn fail(reason: impl Into<String>) -> Self {
        Self { kind: ReplyKind::Failed { reason: reason.into() } }
    }

    /// Report an in-progress pending status.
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

    pub fn keep_drafts(self) -> Self {
        self.clear_drafts(false)
    }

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
                    DenyTarget::Handle { surface_id: sid, index } if sid == surface_id => {
                        interned.get(index).cloned()
                    }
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
    pub fn id(&self) -> &CommandId {
        &self.id
    }

    pub fn as_ref(&self) -> CommandRef {
        CommandRef::Id(CommandIdRef { id: self.id.clone() })
    }
}

/// Configuration for [`Ui::button_with`].
#[derive(Clone, Debug)]
pub struct ButtonOptions {
    pub label: String,
    pub confirm: Option<String>,
    pub enabled: BoolSource,
    pub visible: BoolSource,
    pub a11y_label: Option<TextSource>,
    pub style_token: TextToken,
}

impl ButtonOptions {
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            confirm: None,
            enabled: BoolSource::Literal(BoolLiteral { value: true }),
            visible: BoolSource::Literal(BoolLiteral { value: true }),
            a11y_label: None,
            style_token: TextToken::Text,
        }
    }

    pub fn confirm(mut self, message: impl Into<String>) -> Self {
        self.confirm = Some(message.into());
        self
    }

    pub fn enabled(mut self, enabled: impl IntoBoolSource) -> Self {
        self.enabled = enabled.into_bool_source();
        self
    }

    pub fn visible(mut self, visible: impl IntoBoolSource) -> Self {
        self.visible = visible.into_bool_source();
        self
    }

    pub fn a11y_label(mut self, label: impl IntoTextSource) -> Self {
        self.a11y_label = Some(label.into_text_source());
        self
    }

    pub fn style_token(mut self, token: TextToken) -> Self {
        self.style_token = token;
        self
    }
}

// ---------------------------------------------------------------------------
// ProviderSurface & Dispatch
// ---------------------------------------------------------------------------

type HandlerFn<Ctx> = Arc<dyn Fn(&mut Ctx, &CommandInvocation, &[NodeId]) -> Reply + Send + Sync>;

/// Stateless typed provider surface holding the assembled [`SurfaceDocument`] and inline
/// command handlers, keyed deterministically by tree path and guarded by `surface_version`.
pub struct ProviderSurface<Ctx = ()> {
    surface_id: u64,
    document: SurfaceDocument,
    interned_nodes: Vec<NodeId>,
    handlers: HashMap<String, HandlerFn<Ctx>>,
    has_draft_command: bool,
}

impl<Ctx> ProviderSurface<Ctx> {
    /// Build a [`ProviderSurface`] from a typed closure over [`Ui<Ctx, RootScope>`].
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
                common: NodeCommon {
                    id: NodeId::new("root"),
                    visible: BoolSource::Literal(BoolLiteral { value: true }),
                    a11y_label: None,
                },
                style: BoxStyle::default(),
                paint: Paint::default(),
                role: Role::Group,
                children: nodes,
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
        let document = SurfaceDocument {
            provider_id,
            label,
            version,
            title: title.into(),
            root,
            commands: state.commands,
        };
        Self {
            surface_id,
            document,
            interned_nodes: state.interned_nodes,
            handlers: state.handlers,
            has_draft_command: state.has_draft_command,
        }
    }

    pub fn document(&self) -> &SurfaceDocument {
        &self.document
    }

    pub fn surface_key(&self) -> String {
        self.document.record_key()
    }

    pub fn version(&self) -> Version {
        self.document.version
    }

    /// Encode this surface document via [`wire::encode_surface`].
    pub fn encode_surface(&self) -> Result<(String, Vec<u8>)> {
        wire::encode_surface(&self.document)
    }

    /// Validate `surface_key` and `surface_version == self.document.version` before dispatching
    /// `invocation` to its inline handler.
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
                format!(
                    "stale surface version: expected {}, got {}",
                    self.document.version.get(),
                    invocation.surface_version.get()
                ),
            );
        }
        if invocation.command.as_str() == DRAFT_COMMAND_ID && self.has_draft_command {
            return CommandResult::completed(invocation, Seq::FIRST, None, false, None);
        }
        let Some(handler) = self.handlers.get(invocation.command.as_str()) else {
            return CommandResult::failed(
                invocation,
                Seq::FIRST,
                format!("unknown command '{}'", invocation.command.as_str()),
            );
        };
        let reply = handler(ctx, invocation, &self.interned_nodes);
        reply.into_result(invocation, self.surface_id, &self.interned_nodes)
    }

    /// Decode a wire [`CommandInvocation`] payload, dispatch it, and encode the [`CommandResult`].
    pub fn handle_invocation_wire(&self, ctx: &mut Ctx, payload: &[u8]) -> Result<(String, Vec<u8>)> {
        let invocation = wire::decode_invocation(payload)?;
        let result = self.handle_invocation(ctx, &invocation);
        wire::encode_result(&result)
    }
}

impl ProviderSurface<()> {
    /// Stateless convenience wrapper for [`ProviderSurface::handle_invocation`] when `Ctx = ()`.
    pub fn handle(&self, invocation: &CommandInvocation) -> CommandResult {
        self.handle_invocation(&mut (), invocation)
    }

    /// Stateless convenience wrapper for [`ProviderSurface::handle_invocation_wire`] when `Ctx = ()`.
    pub fn handle_wire(&self, payload: &[u8]) -> Result<(String, Vec<u8>)> {
        self.handle_invocation_wire(&mut (), payload)
    }
}

// ---------------------------------------------------------------------------
// Scoped Ui Builder & InspectEmitter
// ---------------------------------------------------------------------------

/// Top-level surface builder scope.
pub struct RootScope;
/// Inside one [`Ui::repeat`] template: inline handlers receive `&str` item key.
pub struct RepeatOneScope;
/// Inside nested [`Ui::repeat`] templates: inline handlers receive `&[String]` item keys (outermost first).
pub struct RepeatManyScope;

/// Sealed scope progression trait mapping outer scope to inner `Ui::repeat` scope.
pub trait TreeScope: Sized {
    type Child: TreeScope;
}

impl TreeScope for RootScope {
    type Child = RepeatOneScope;
}

impl TreeScope for RepeatOneScope {
    type Child = RepeatManyScope;
}

impl TreeScope for RepeatManyScope {
    type Child = RepeatManyScope;
}

struct SurfaceBuilderState<Ctx> {
    surface_id: u64,
    interned_nodes: Vec<NodeId>,
    commands: Vec<CommandDecl>,
    handlers: HashMap<String, HandlerFn<Ctx>>,
    has_draft_command: bool,
    cmd_seq: usize,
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
        let id_str = if sanitized.is_empty() {
            format!("cmd.{idx}")
        } else {
            format!("cmd.{idx}.{sanitized}")
        };
        let id = CommandId::new(id_str.clone());
        self.commands.push(CommandDecl {
            id: id.clone(),
            payload_schema: SchemaId::new(EMPTY_PAYLOAD_SCHEMA),
            captures,
            confirm,
        });
        self.handlers.insert(id_str, handler);
        CommandHandle { id }
    }
}

/// Scoped UI tree builder handed to closures inside [`ProviderSurface::build`].
pub struct Ui<'a, Ctx, Scope = RootScope> {
    state: &'a mut SurfaceBuilderState<Ctx>,
    scope_path: String,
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

fn default_common(id: NodeId) -> NodeCommon {
    NodeCommon { id, visible: BoolSource::Literal(BoolLiteral { value: true }), a11y_label: None }
}

impl<'a, Ctx, S: TreeScope> Ui<'a, Ctx, S> {
    fn next_node_id(&mut self, slug: &str) -> NodeId {
        let idx = *self.next_child;
        *self.next_child += 1;
        let slug = sanitize_slug(slug);
        NodeId::new(format!("{}/{}.{}", self.scope_path, slug, idx))
    }

    fn sub_scope(&mut self, slug: &str) -> (NodeId, String) {
        let idx = *self.next_child;
        *self.next_child += 1;
        let slug = sanitize_slug(slug);
        let child_scope = format!("{}/{}.{}", self.scope_path, slug, idx);
        (NodeId::new(child_scope.clone()), child_scope)
    }

    fn push_box(
        &mut self,
        slug: &str,
        style: BoxStyle,
        paint: Paint,
        role: Role,
        build: impl FnOnce(&mut Ui<'_, Ctx, S>),
    ) {
        let (id, child_scope) = self.sub_scope(slug);
        let mut nested = Vec::new();
        let mut child_seq = 0usize;
        {
            let mut inner = Ui {
                state: self.state,
                scope_path: child_scope,
                next_child: &mut child_seq,
                children: &mut nested,
                _scope: PhantomData,
            };
            build(&mut inner);
        }
        self.children.push(Node::Box(BoxNode {
            common: default_common(id),
            style,
            paint,
            role,
            children: nested,
        }));
    }

    /// Build a subtree of nodes suitable for [`arg_slot`].
    pub fn slot_nodes(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) -> Vec<Node> {
        let (_, child_scope) = self.sub_scope("slot");
        let mut nested = Vec::new();
        let mut child_seq = 0usize;
        let mut inner = Ui {
            state: self.state,
            scope_path: child_scope,
            next_child: &mut child_seq,
            children: &mut nested,
            _scope: PhantomData,
        };
        build(&mut inner);
        nested
    }

    // --- Layout & Containers ---

    pub fn row(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let style = BoxStyle { direction: Direction::Row, gap: size2(px(8.0), px(0.0)), ..BoxStyle::default() };
        self.push_box("row", style, Paint::default(), Role::Group, build);
    }

    pub fn row_styled(&mut self, mut style: BoxStyle, paint: Paint, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        style.display = Display::Flex;
        style.direction = Direction::Row;
        self.push_box("row", style, paint, Role::Group, build);
    }

    pub fn column(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let style = BoxStyle { direction: Direction::Column, gap: size2(px(0.0), px(4.0)), ..BoxStyle::default() };
        self.push_box("col", style, Paint::default(), Role::Group, build);
    }

    pub fn column_styled(&mut self, mut style: BoxStyle, paint: Paint, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        style.display = Display::Flex;
        style.direction = Direction::Column;
        self.push_box("col", style, paint, Role::Group, build);
    }

    pub fn grid(
        &mut self,
        columns: Vec<Dimension>,
        rows: Vec<Dimension>,
        build: impl FnOnce(&mut Ui<'_, Ctx, S>),
    ) {
        let style = BoxStyle {
            display: Display::Grid,
            grid_columns: columns,
            grid_rows: rows,
            gap: size2(px(8.0), px(8.0)),
            ..BoxStyle::default()
        };
        self.push_box("grid", style, Paint::default(), Role::Group, build);
    }

    pub fn scroll(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let style = BoxStyle { overflow: Overflow::Scroll, ..BoxStyle::default() };
        self.push_box("scroll", style, Paint::default(), Role::Group, build);
    }

    pub fn card(&mut self, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let style = BoxStyle {
            padding: edges(px(8.0)),
            gap: size2(px(0.0), px(4.0)),
            ..BoxStyle::default()
        };
        let paint = Paint {
            background: Some(ColorToken::Surface.into_color_ref()),
            border: Some(crate::Border {
                color: ColorToken::ControlBorder.into_color_ref(),
                width: 1.0,
            }),
            radius: 4.0,
        };
        self.push_box("card", style, paint, Role::Region, build);
    }

    pub fn section(&mut self, heading: impl IntoTextSource, build: impl FnOnce(&mut Ui<'_, Ctx, S>)) {
        let style = BoxStyle { gap: size2(px(0.0), px(4.0)), ..BoxStyle::default() };
        self.push_box("section", style, Paint::default(), Role::Region, |ui| {
            ui.title(heading);
            build(ui);
        });
    }

    pub fn overlay(
        &mut self,
        anchor: Anchor,
        modal: bool,
        dismiss: &CommandHandle,
        build: impl FnOnce(&mut Ui<'_, Ctx, S>),
    ) {
        let (id, child_scope) = self.sub_scope("overlay");
        let mut nested = Vec::new();
        let mut child_seq = 0usize;
        {
            let mut inner = Ui {
                state: self.state,
                scope_path: child_scope,
                next_child: &mut child_seq,
                children: &mut nested,
                _scope: PhantomData,
            };
            build(&mut inner);
        }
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
        let id = self.next_node_id("text");
        self.children.push(Node::Text(TextNode {
            common: default_common(id),
            content: content.into_text_source(),
            style_token: style.as_str().to_string(),
            wrap,
            max_lines,
            selectable,
        }));
    }

    pub fn image(
        &mut self,
        catalog: impl Into<String>,
        asset: impl Into<String>,
        fit: ImageFit,
        alt: impl IntoTextSource,
    ) {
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
        self.plot_bounds(series, mark, None, None, None, None);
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
        let id = self.next_node_id("plot");
        self.children.push(Node::Plot(PlotNode {
            common: default_common(id),
            series: series.into_series_bind(),
            mark,
            x_min,
            x_max,
            y_min,
            y_max,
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
        self.children.push(Node::Use(UseNode {
            common: default_common(id),
            composition,
            args,
        }));
    }

    // --- Passive Form Fields ---

    /// Emit an interactive passive form control bound to `bound`, returning a `Copy` [`InputHandle<T>`].
    pub fn field<T: InputFieldType>(&mut self, bound: BoundValue<T>) -> InputHandle<T> {
        let slug = bound.slug();
        let meta = bound.meta;
        let bind = bound.into_bind(None);
        let node_id = self.next_node_id(&slug);
        let cmd_ref = self.state.draft_command_ref();
        let node = T::build_control(node_id.clone(), bind, meta, cmd_ref);
        let index = self.state.intern_node(node_id);
        self.children.push(node);
        InputHandle { surface_id: self.state.surface_id, index, _marker: PhantomData }
    }

    /// Emit a labeled passive form control using `bound.meta.label`, returning the inner control's [`InputHandle<T>`].
    pub fn field_labeled<T: InputFieldType>(&mut self, bound: BoundValue<T>) -> InputHandle<T> {
        let label = bound.meta.map(|m| m.label.to_string()).unwrap_or_else(|| bound.slug());
        self.field_with_label(label, bound)
    }

    /// Emit a labeled passive form control with an explicit `label`, returning the inner control's [`InputHandle<T>`].
    pub fn field_with_label<T: InputFieldType>(&mut self, label: impl Into<String>, bound: BoundValue<T>) -> InputHandle<T> {
        let mut handle = None;
        let style = BoxStyle { direction: Direction::Row, gap: size2(px(8.0), px(0.0)), ..BoxStyle::default() };
        self.push_box("field_row", style, Paint::default(), Role::Group, |ui| {
            ui.text(label.into());
            handle = Some(ui.field(bound));
        });
        handle.expect("field_row executed")
    }

    /// Emit a passive `Select` control populated from `Choice::options()`, bound to a text field.
    pub fn select_as<Choice: ThingChoice>(&mut self, bound: BoundValue<impl BindText>) -> InputHandle<Choice> {
        let slug = bound.slug();
        let meta = bound.meta;
        let bind = bound.into_bind(None);
        let node_id = self.next_node_id(&slug);
        let cmd_ref = self.state.draft_command_ref();
        let node = Choice::build_control(node_id.clone(), bind, meta, cmd_ref);
        let index = self.state.intern_node(node_id);
        self.children.push(node);
        InputHandle { surface_id: self.state.surface_id, index, _marker: PhantomData }
    }

    /// Emit a read-only inspector block for `target` without edit handlers.
    pub fn inspect_readonly<Doc: ThingInspect>(&mut self, target: &impl InspectSource<Doc>)
    where
        Ctx: 'static,
    {
        let source = target.state_source();
        let prefix_steps = target.prefix_steps();
        let style = BoxStyle { gap: size2(px(0.0), px(4.0)), ..BoxStyle::default() };
        self.push_box("inspect", style, Paint::default(), Role::Region, |ui| {
            let mut emitter = InspectEmitter {
                ui: InspectUiSinkDyn::from_sink(InspectUiSink::new(ui)),
                prefix_steps,
                on_edit: None,
            };
            Doc::inspect_fields(&source, &mut emitter);
        });
    }

    // --- Repeat ---

    /// Repeat a template per item of `collection`, keyed by `key_field`.
    ///
    /// Unwraps a 1-node template directly into `RepeatNode.template`, or wraps 0 / 2+ nodes in
    /// a `Role::ListItem` `BoxNode`.
    pub fn repeat<Item>(
        &mut self,
        collection: impl Into<Collection<Item>>,
        key_field: FieldRef<Item, impl RepeatKeyField>,
        build: impl FnOnce(&mut Ui<'_, Ctx, S::Child>, ItemHandle<Item>),
    ) {
        let (id, child_scope) = self.sub_scope("repeat");
        let mut template_nodes = Vec::new();
        let mut child_seq = 0usize;
        {
            let mut inner = Ui {
                state: self.state,
                scope_path: child_scope.clone(),
                next_child: &mut child_seq,
                children: &mut template_nodes,
                _scope: PhantomData,
            };
            build(&mut inner, ItemHandle::new());
        }
        let template = if template_nodes.len() == 1 {
            template_nodes.pop().expect("len == 1")
        } else {
            Node::Box(BoxNode {
                common: default_common(NodeId::new(format!("{child_scope}/item"))),
                style: BoxStyle::default(),
                paint: Paint::default(),
                role: Role::ListItem,
                children: template_nodes,
            })
        };
        self.children.push(Node::Repeat(RepeatNode {
            common: default_common(id),
            collection: collection.into().into_source(),
            key_member: MemberPath { steps: vec![key_field.step.to_member_step()] },
            template: std::boxed::Box::new(template),
        }));
    }

    // --- Internal shared implementation helpers for scope-specific APIs ---

    fn add_button_impl<C: CaptureTuple>(
        &mut self,
        opts: ButtonOptions,
        captures: C,
        handler: HandlerFn<Ctx>,
    ) -> CommandHandle {
        let capture_ids = captures.collect_node_ids(self.state.surface_id, &self.state.interned_nodes);
        let cmd = self.state.register_command(&opts.label, capture_ids, opts.confirm, handler);
        let btn_id = self.next_node_id(&format!("btn_{}", opts.label));
        let txt_id = self.next_node_id(&format!("btn_label_{}", opts.label));
        self.children.push(Node::Button(ButtonNode {
            common: NodeCommon { id: btn_id, visible: opts.visible, a11y_label: opts.a11y_label },
            content: vec![Node::Text(TextNode {
                common: default_common(txt_id),
                content: TextSource::Literal(TextLiteral { value: opts.label }),
                style_token: opts.style_token.as_str().to_string(),
                wrap: false,
                max_lines: Some(Count::new(1).expect("1 >= 0")),
                selectable: false,
            })],
            on_activate: cmd.as_ref(),
            enabled: opts.enabled,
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
        let cmd = self.state.register_command(&slug, vec![node_id.clone()], None, handler);
        let node = T::build_control(node_id, bind, meta, cmd.as_ref());
        self.children.push(node);
        handle
    }

    fn add_modal_impl(
        &mut self,
        handler: HandlerFn<Ctx>,
        build: impl FnOnce(&mut Ui<'_, Ctx, S>),
    ) {
        let cmd = self.state.register_command("modal_dismiss", Vec::new(), None, handler);
        self.overlay(Anchor::Viewport, true, &cmd, build);
    }

    fn add_inspect_impl<Doc: ThingInspect>(
        &mut self,
        target: &impl InspectSource<Doc>,
        on_edit: Arc<dyn Fn(&mut Ctx, &CommandInvocation, Doc::Edit) -> Reply + Send + Sync>,
    ) where
        Ctx: 'static,
    {
        let source = target.state_source();
        let prefix_steps = target.prefix_steps();
        let style = BoxStyle { gap: size2(px(0.0), px(4.0)), ..BoxStyle::default() };
        let erased: Arc<dyn Fn(&mut dyn std::any::Any, &CommandInvocation, Doc::Edit) -> Reply + Send + Sync> =
            Arc::new(move |ctx_any, inv, edit| {
                let ctx = ctx_any.downcast_mut::<Ctx>().expect("matching ProviderSurface Ctx");
                on_edit(ctx, inv, edit)
            });
        self.push_box("inspect", style, Paint::default(), Role::Region, |ui| {
            let mut emitter = InspectEmitter {
                ui: InspectUiSinkDyn::from_sink(InspectUiSink::new(ui)),
                prefix_steps,
                on_edit: Some(erased),
            };
            Doc::inspect_fields(&source, &mut emitter);
        });
    }
}

// --- Scope-specific handler methods (RootScope, RepeatOneScope, RepeatManyScope) ---

impl<'a, Ctx: 'static> Ui<'a, Ctx, RootScope> {
    pub fn command(
        &mut self,
        name: impl Into<String>,
        on_invoke: impl Fn(&mut Ctx) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        let name = name.into();
        self.state.register_command(
            &name,
            Vec::new(),
            None,
            Arc::new(move |ctx, _inv, _interned| on_invoke(ctx)),
        )
    }

    pub fn button(
        &mut self,
        label: impl Into<String>,
        on_activate: impl Fn(&mut Ctx) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        self.button_capturing(label, (), move |ctx, ()| on_activate(ctx))
    }

    pub fn button_capturing<C: CaptureTuple>(
        &mut self,
        label: impl Into<String>,
        captures: C,
        on_activate: impl Fn(&mut Ctx, C::Output) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        self.button_with(ButtonOptions::new(label), captures, on_activate)
    }

    pub fn button_with<C: CaptureTuple>(
        &mut self,
        opts: ButtonOptions,
        captures: C,
        on_activate: impl Fn(&mut Ctx, C::Output) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        let surface_id = self.state.surface_id;
        let cap_clone = captures.clone();
        let handler: HandlerFn<Ctx> = Arc::new(move |ctx, inv, interned| match cap_clone.decode(surface_id, interned, inv) {
            Ok(values) => on_activate(ctx, values),
            Err((Some(node), reason)) => Reply::deny_at(node, reason),
            Err((None, reason)) => Reply::deny(reason),
        });
        self.add_button_impl(opts, captures, handler)
    }

    pub fn field_on_change<T: InputFieldType>(
        &mut self,
        bound: BoundValue<T>,
        on_change: impl Fn(&mut Ctx, T) -> Reply + Send + Sync + 'static,
    ) -> InputHandle<T> {
        let surface_id = self.state.surface_id;
        self.add_field_on_change_impl(bound, |handle| {
            Arc::new(move |ctx, inv, interned| match decode_captured(surface_id, interned, handle, inv) {
                Ok(val) => on_change(ctx, val),
                Err((Some(node), reason)) => Reply::deny_at(node, reason),
                Err((None, reason)) => Reply::deny(reason),
            })
        })
    }

    pub fn modal(
        &mut self,
        on_dismiss: impl Fn(&mut Ctx) -> Reply + Send + Sync + 'static,
        build: impl FnOnce(&mut Ui<'_, Ctx, RootScope>),
    ) {
        self.add_modal_impl(Arc::new(move |ctx, _inv, _interned| on_dismiss(ctx)), build);
    }

    pub fn inspect<Doc: ThingInspect>(
        &mut self,
        target: &impl InspectSource<Doc>,
        on_edit: impl Fn(&mut Ctx, Doc::Edit) -> Reply + Send + Sync + 'static,
    ) {
        self.add_inspect_impl(target, Arc::new(move |ctx, _inv, edit| on_edit(ctx, edit)));
    }
}

impl<'a, Ctx: 'static> Ui<'a, Ctx, RepeatOneScope> {
    pub fn command(
        &mut self,
        name: impl Into<String>,
        on_invoke: impl Fn(&mut Ctx, &str) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        let name = name.into();
        self.state.register_command(
            &name,
            Vec::new(),
            None,
            Arc::new(move |ctx, inv, _interned| match inv.items.as_slice() {
                [key] => on_invoke(ctx, key),
                other => Reply::fail(format!("expected 1 repeat item key, got {}", other.len())),
            }),
        )
    }

    pub fn button(
        &mut self,
        label: impl Into<String>,
        on_activate: impl Fn(&mut Ctx, &str) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        self.button_capturing(label, (), move |ctx, key, ()| on_activate(ctx, key))
    }

    pub fn button_capturing<C: CaptureTuple>(
        &mut self,
        label: impl Into<String>,
        captures: C,
        on_activate: impl Fn(&mut Ctx, &str, C::Output) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        self.button_with(ButtonOptions::new(label), captures, on_activate)
    }

    pub fn button_with<C: CaptureTuple>(
        &mut self,
        opts: ButtonOptions,
        captures: C,
        on_activate: impl Fn(&mut Ctx, &str, C::Output) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        let surface_id = self.state.surface_id;
        let cap_clone = captures.clone();
        let handler: HandlerFn<Ctx> = Arc::new(move |ctx, inv, interned| {
            let [key] = inv.items.as_slice() else {
                return Reply::fail(format!("expected 1 repeat item key, got {}", inv.items.len()));
            };
            match cap_clone.decode(surface_id, interned, inv) {
                Ok(values) => on_activate(ctx, key, values),
                Err((Some(node), reason)) => Reply::deny_at(node, reason),
                Err((None, reason)) => Reply::deny(reason),
            }
        });
        self.add_button_impl(opts, captures, handler)
    }

    pub fn field_on_change<T: InputFieldType>(
        &mut self,
        bound: BoundValue<T>,
        on_change: impl Fn(&mut Ctx, &str, T) -> Reply + Send + Sync + 'static,
    ) -> InputHandle<T> {
        let surface_id = self.state.surface_id;
        self.add_field_on_change_impl(bound, |handle| {
            Arc::new(move |ctx, inv, interned| {
                let [key] = inv.items.as_slice() else {
                    return Reply::fail(format!("expected 1 repeat item key, got {}", inv.items.len()));
                };
                match decode_captured(surface_id, interned, handle, inv) {
                    Ok(val) => on_change(ctx, key, val),
                    Err((Some(node), reason)) => Reply::deny_at(node, reason),
                    Err((None, reason)) => Reply::deny(reason),
                }
            })
        })
    }

    pub fn modal(
        &mut self,
        on_dismiss: impl Fn(&mut Ctx, &str) -> Reply + Send + Sync + 'static,
        build: impl FnOnce(&mut Ui<'_, Ctx, RepeatOneScope>),
    ) {
        self.add_modal_impl(
            Arc::new(move |ctx, inv, _interned| match inv.items.as_slice() {
                [key] => on_dismiss(ctx, key),
                other => Reply::fail(format!("expected 1 repeat item key, got {}", other.len())),
            }),
            build,
        );
    }

    pub fn inspect<Doc: ThingInspect>(
        &mut self,
        target: &impl InspectSource<Doc>,
        on_edit: impl Fn(&mut Ctx, &str, Doc::Edit) -> Reply + Send + Sync + 'static,
    ) {
        self.add_inspect_impl(
            target,
            Arc::new(move |ctx, inv, edit| match inv.items.as_slice() {
                [key] => on_edit(ctx, key, edit),
                other => Reply::fail(format!("expected 1 repeat item key, got {}", other.len())),
            }),
        );
    }
}

impl<'a, Ctx: 'static> Ui<'a, Ctx, RepeatManyScope> {
    pub fn command(
        &mut self,
        name: impl Into<String>,
        on_invoke: impl Fn(&mut Ctx, &[String]) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        let name = name.into();
        self.state.register_command(
            &name,
            Vec::new(),
            None,
            Arc::new(move |ctx, inv, _interned| on_invoke(ctx, &inv.items)),
        )
    }

    pub fn button(
        &mut self,
        label: impl Into<String>,
        on_activate: impl Fn(&mut Ctx, &[String]) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        self.button_capturing(label, (), move |ctx, keys, ()| on_activate(ctx, keys))
    }

    pub fn button_capturing<C: CaptureTuple>(
        &mut self,
        label: impl Into<String>,
        captures: C,
        on_activate: impl Fn(&mut Ctx, &[String], C::Output) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        self.button_with(ButtonOptions::new(label), captures, on_activate)
    }

    pub fn button_with<C: CaptureTuple>(
        &mut self,
        opts: ButtonOptions,
        captures: C,
        on_activate: impl Fn(&mut Ctx, &[String], C::Output) -> Reply + Send + Sync + 'static,
    ) -> CommandHandle {
        let surface_id = self.state.surface_id;
        let cap_clone = captures.clone();
        let handler: HandlerFn<Ctx> = Arc::new(move |ctx, inv, interned| match cap_clone.decode(surface_id, interned, inv) {
            Ok(values) => on_activate(ctx, &inv.items, values),
            Err((Some(node), reason)) => Reply::deny_at(node, reason),
            Err((None, reason)) => Reply::deny(reason),
        });
        self.add_button_impl(opts, captures, handler)
    }

    pub fn field_on_change<T: InputFieldType>(
        &mut self,
        bound: BoundValue<T>,
        on_change: impl Fn(&mut Ctx, &[String], T) -> Reply + Send + Sync + 'static,
    ) -> InputHandle<T> {
        let surface_id = self.state.surface_id;
        self.add_field_on_change_impl(bound, |handle| {
            Arc::new(move |ctx, inv, interned| match decode_captured(surface_id, interned, handle, inv) {
                Ok(val) => on_change(ctx, &inv.items, val),
                Err((Some(node), reason)) => Reply::deny_at(node, reason),
                Err((None, reason)) => Reply::deny(reason),
            })
        })
    }

    pub fn modal(
        &mut self,
        on_dismiss: impl Fn(&mut Ctx, &[String]) -> Reply + Send + Sync + 'static,
        build: impl FnOnce(&mut Ui<'_, Ctx, RepeatManyScope>),
    ) {
        self.add_modal_impl(Arc::new(move |ctx, inv, _interned| on_dismiss(ctx, &inv.items)), build);
    }

    pub fn inspect<Doc: ThingInspect>(
        &mut self,
        target: &impl InspectSource<Doc>,
        on_edit: impl Fn(&mut Ctx, &[String], Doc::Edit) -> Reply + Send + Sync + 'static,
    ) {
        self.add_inspect_impl(target, Arc::new(move |ctx, inv, edit| on_edit(ctx, &inv.items, edit)));
    }
}

// ---------------------------------------------------------------------------
// InspectEmitter (monomorphic sink hiding Ctx/Scope from ThingInspect)
// ---------------------------------------------------------------------------

trait InspectSink {
    fn surface_id(&self) -> u64;
    fn draft_command_ref(&mut self) -> CommandRef;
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

impl<'a, 'b, Ctx, S: TreeScope> InspectUiSink<'a, 'b, Ctx, S> {
    fn new(ui: &'a mut Ui<'b, Ctx, S>) -> Self {
        Self { ui }
    }
}

impl<Ctx: 'static, S: TreeScope> InspectSink for InspectUiSink<'_, '_, Ctx, S> {
    fn surface_id(&self) -> u64 {
        self.ui.state.surface_id
    }

    fn draft_command_ref(&mut self) -> CommandRef {
        self.ui.state.draft_command_ref()
    }

    fn next_node_id(&mut self, slug: &str) -> NodeId {
        self.ui.next_node_id(slug)
    }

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
        let shared: Arc<dyn Fn(&mut dyn std::any::Any, &CommandInvocation, &[NodeId]) -> Reply + Send + Sync> =
            Arc::from(handler);
        let cmd = self.ui.state.register_command(
            &format!("inspect_{slug}"),
            vec![node_id],
            None,
            Arc::new(move |ctx, inv, interned| shared(ctx as &mut dyn std::any::Any, inv, interned)),
        );
        cmd.as_ref()
    }
}

/// Emitter passed to [`ThingInspect::inspect_fields`] to build inspect rows without exposing `Ctx`.
pub struct InspectEmitter<'a, Edit> {
    ui: InspectUiSinkDyn<'a>,
    prefix_steps: Vec<MemberStep>,
    on_edit: Option<Arc<dyn Fn(&mut dyn std::any::Any, &CommandInvocation, Edit) -> Reply + Send + Sync>>,
}

struct InspectUiSinkDyn<'a> {
    sink: Box<dyn InspectSink + 'a>,
}

impl<'a> InspectUiSinkDyn<'a> {
    fn from_sink<T: InspectSink + 'a>(sink: T) -> Self {
        Self { sink: Box::new(sink) }
    }
}

impl<'a, Edit: 'static> InspectEmitter<'a, Edit> {
    fn build_bind(&self, source: &StateSource, step: FieldStep, format: Option<Format>) -> Bind {
        let mut steps = self.prefix_steps.clone();
        steps.push(step.to_member_step());
        Bind { source: source.clone(), member: MemberPath { steps }, format }
    }

    /// Emit an editable row for field `T` and route changes into `ThingInspect::Edit`.
    pub fn emit_input<T: InputFieldType>(
        &mut self,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
        make_edit: fn(T) -> Edit,
    ) {
        let bind = self.build_bind(source, step, None);
        let node_id = self.ui.sink.next_node_id(&format!("inspect_{slug}"));
        let cmd_ref = match &self.on_edit {
            Some(on_edit) => {
                let on_edit = Arc::clone(on_edit);
                let target_node = node_id.clone();
                self.ui.sink.register_raw_command(
                    slug,
                    node_id.clone(),
                    Box::new(move |ctx_any, inv, _interned| {
                        let Some(captured) = inv.captured.iter().find(|c| c.node == target_node) else {
                            return Reply::deny_at(
                                target_node.clone(),
                                format!("missing captured value for '{}'", target_node.as_str()),
                            );
                        };
                        match T::from_input_value(&captured.value) {
                            Ok(val) => on_edit(ctx_any, inv, make_edit(val)),
                            Err(reason) => Reply::deny_at(target_node.clone(), reason),
                        }
                    }),
                )
            }
            None => self.ui.sink.draft_command_ref(),
        };
        let control = T::build_control(node_id, bind, Some(meta), cmd_ref);
        self.ui.sink.push_row(slug, meta.label, control);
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
        let node_id = self.ui.sink.next_node_id(&format!("ro_{slug}"));
        let control = Node::Text(TextNode {
            common: default_common(node_id),
            content: TextSource::Bound(bind),
            style_token: TextToken::Body.as_str().to_string(),
            wrap: true,
            max_lines: None,
            selectable: true,
        });
        self.ui.sink.push_row(slug, meta.label, control);
    }

    /// Emit a read-only boolean row (Toggle bound to `BoolSource` so `Want::Bool` holds).
    pub fn emit_readonly_toggle(
        &mut self,
        source: &StateSource,
        step: FieldStep,
        meta: FieldMeta,
        slug: &str,
    ) {
        let bind = self.build_bind(source, step, None);
        let node_id = self.ui.sink.next_node_id(&format!("ro_{slug}"));
        let cmd_ref = self.ui.sink.draft_command_ref();
        let control = Node::Toggle(ToggleNode {
            common: default_common(node_id),
            checked: BoolSource::Bound(bind),
            on_change: cmd_ref,
        });
        self.ui.sink.push_row(slug, meta.label, control);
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
