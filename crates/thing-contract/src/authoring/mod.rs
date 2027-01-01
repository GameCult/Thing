//! Slim Thing 3 Rust authoring layer: zero `*Const` noise, compile-time typed `StateRef<S>` +
//! `FieldRef<S, T>`, fluent `Ui` / `BoxBuilder` / `StyleOverrideBuilder` / `PathBuilder`, and
//! `ProviderSurface` / `WidgetManifest` sugar.

mod builders;

use std::marker::PhantomData;

pub use builders::*;
#[doc(hidden)]
pub use cultcache_rs as __cultcache;

use crate::{
    AffixFormat, Bind, CollectionSource, ColorRef, ColorStop, ColorVal, CommandDecl, CommandRef,
    CompareBool, CompareOp, CompositionDocument, CornerRadii, Count, DimensionVal, DimensionValFr,
    DimensionValPercent, DimensionValPx, Edges, FillPaint, FiniteF64, Format, KeyModifiers,
    LinearMap, MemberPath, MemberStep, Node, NonNegF64, NumberFormat, Opacity, OptionList,
    ParamDecl, ParamKind, ParamName, RecordsSource, Rgba, SelectOption, Segment, ShortcutDecl,
    ShortcutKey, SolidFill, StateSource, StaticCornerRadii, StaticFillPaint, StaticSolidFill,
    StringEq, SurfaceDocument, ThemeToken, ThingDomainError, ThresholdColor, ValBool, ValBoolConst,
    ValFiniteF64, ValFiniteF64Const, ValOpacity, ValOpacityConst, ValString, ValStringConst,
    ValueTransform, Version, wire::CatalogMember,
};

pub trait StateSchema {
    fn schema_members() -> Vec<CatalogMember>;
}

pub trait StateRecord: StateSchema {
    const RECORD_SCHEMA: &'static str;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldStep {
    Name(&'static str),
    Index(u32),
}

impl FieldStep {
    pub fn to_member_step(self) -> MemberStep {
        match self {
            Self::Name(name) => MemberStep::Name(crate::MemberName { name: name.to_string() }),
            Self::Index(index) => MemberStep::Index(crate::MemberIndex {
                index: Count::try_new(i32::try_from(index).expect("slot fits i32")).expect("slot >= 0"),
            }),
        }
    }
}

#[derive(Debug)]
pub struct FieldRef<S, T> {
    pub step: FieldStep,
    _marker: PhantomData<fn(S) -> T>,
}

impl<S, T> Clone for FieldRef<S, T> {
    fn clone(&self) -> Self { *self }
}
impl<S, T> Copy for FieldRef<S, T> {}

impl<S, T> FieldRef<S, T> {
    pub const fn new(step: FieldStep) -> Self { Self { step, _marker: PhantomData } }
    pub fn member_path(self) -> MemberPath { MemberPath { steps: vec![self.step.to_member_step()] } }
}

impl<S, T> From<FieldRef<S, T>> for MemberPath {
    fn from(field: FieldRef<S, T>) -> Self { field.member_path() }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateRef<S> {
    provider: Option<String>,
    key: String,
    _marker: PhantomData<fn() -> S>,
}

impl<S: StateRecord> StateRef<S> {
    pub fn new(key: impl Into<String>) -> Self {
        Self { provider: None, key: key.into(), _marker: PhantomData }
    }
    pub fn with_provider(provider: impl Into<String>, key: impl Into<String>) -> Self {
        Self { provider: Some(provider.into()), key: key.into(), _marker: PhantomData }
    }
    pub fn field<T>(&self, field: FieldRef<S, T>) -> FieldBind<T> {
        FieldBind {
            bind: Bind {
                source: StateSource::Record(self.wire_ref()),
                member: field.member_path(),
                format: None,
                transform: None,
            },
            _marker: PhantomData,
        }
    }
    pub fn wire_ref(&self) -> crate::StateRef {
        crate::StateRef { provider: self.provider.clone(), schema: S::RECORD_SCHEMA.to_string(), key: self.key.clone() }
    }
    pub fn schema(&self) -> &'static str { S::RECORD_SCHEMA }
    pub fn key(&self) -> &str { &self.key }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FieldBind<T> {
    bind: Bind,
    _marker: PhantomData<fn() -> T>,
}

pub trait IntoRgba {
    fn into_rgba(self) -> Rgba;
}

impl IntoRgba for Rgba {
    fn into_rgba(self) -> Rgba { self }
}

impl IntoRgba for ColorRef {
    fn into_rgba(self) -> Rgba {
        match self {
            ColorRef::Rgba(c) => c,
            ColorRef::Token(t) => panic!("ThresholdColor requires concrete Rgba, got ThemeToken '{}'", t.name),
        }
    }
}

pub trait IntoColorStops {
    fn into_color_stops(self) -> Vec<ColorStop>;
}

impl IntoColorStops for Vec<ColorStop> {
    fn into_color_stops(self) -> Vec<ColorStop> { self }
}

impl IntoColorStops for &[ColorStop] {
    fn into_color_stops(self) -> Vec<ColorStop> { self.to_vec() }
}

impl<C: IntoRgba + Clone> IntoColorStops for &[(f64, C)] {
    fn into_color_stops(self) -> Vec<ColorStop> {
        self.iter()
            .map(|(min, c)| ColorStop {
                min: FiniteF64::try_new(*min).expect("ColorStop min must be finite"),
                color: c.clone().into_rgba(),
            })
            .collect()
    }
}

impl<C: IntoRgba, const N: usize> IntoColorStops for [(f64, C); N] {
    fn into_color_stops(self) -> Vec<ColorStop> {
        self.into_iter()
            .map(|(min, c)| ColorStop {
                min: FiniteF64::try_new(min).expect("ColorStop min must be finite"),
                color: c.into_rgba(),
            })
            .collect()
    }
}

impl<C: IntoRgba + Clone, const N: usize> IntoColorStops for &[(f64, C); N] {
    fn into_color_stops(self) -> Vec<ColorStop> {
        self.as_slice().into_color_stops()
    }
}

impl<C: IntoRgba + Clone> IntoColorStops for Vec<(f64, C)> {
    fn into_color_stops(self) -> Vec<ColorStop> {
        self.as_slice().into_color_stops()
    }
}

pub trait NumericField {}
impl NumericField for f64 {}
impl NumericField for f32 {}
impl NumericField for i64 {}
impl NumericField for i32 {}
impl NumericField for u64 {}
impl NumericField for u32 {}
impl NumericField for FiniteF64 {}
impl NumericField for NonNegF64 {}

impl<T> FieldBind<T> {
    pub fn nested<U>(mut self, field: FieldRef<T, U>) -> FieldBind<U> {
        self.bind.member.steps.push(field.step.to_member_step());
        FieldBind { bind: self.bind, _marker: PhantomData }
    }
    pub fn format(mut self, format: Format) -> FormattedBind {
        assert!(self.bind.transform.is_none(), "Bind cannot set both format and transform");
        self.bind.format = Some(format);
        FormattedBind(self.bind)
    }
    pub fn number_format(self, precision: i32, percent: bool, unit: Option<&str>) -> FormattedBind {
        self.format(Format::Number(NumberFormat {
            precision: Count::try_new(precision).expect("precision >= 0"),
            percent,
            unit: unit.map(str::to_owned),
        }))
    }
    pub fn duration(self) -> FormattedBind { self.format(Format::Duration) }
    pub fn timestamp(self) -> FormattedBind { self.format(Format::Timestamp) }
    pub fn affix(self, prefix: impl Into<String>, suffix: impl Into<String>) -> FormattedBind {
        self.format(Format::Affix(AffixFormat { prefix: prefix.into(), suffix: suffix.into() }))
    }
    fn with_transform<U>(mut self, transform: ValueTransform) -> FieldBind<U> {
        assert!(self.bind.format.is_none(), "Bind cannot set both format and transform");
        assert!(self.bind.transform.is_none(), "Bind already has a ValueTransform");
        self.bind.transform = Some(transform);
        FieldBind { bind: self.bind, _marker: PhantomData }
    }
    pub fn into_bind(self) -> Bind { self.bind }
}

impl<T: NumericField> FieldBind<T> {
    fn map_range_core(
        self,
        in_min: f64,
        in_max: f64,
        out_min: f64,
        out_max: f64,
        clamp: bool,
    ) -> FieldBind<f64> {
        let fin = |v: f64| FiniteF64::try_new(v).expect("LinearMap bound must be finite");
        let in_min = fin(in_min);
        let in_max = fin(in_max);
        assert!(
            in_min.get() != in_max.get(),
            "LinearMap in_min and in_max must be distinct"
        );
        self.with_transform(ValueTransform::LinearMap(LinearMap {
            in_min,
            in_max,
            out_min: fin(out_min),
            out_max: fin(out_max),
            clamp,
        }))
    }
    pub fn map_range(self, in_min: f64, in_max: f64, out_min: f64, out_max: f64) -> FieldBind<f64> {
        self.map_range_core(in_min, in_max, out_min, out_max, true)
    }
    pub fn map_range_unclamped(self, in_min: f64, in_max: f64, out_min: f64, out_max: f64) -> FieldBind<f64> {
        self.map_range_core(in_min, in_max, out_min, out_max, false)
    }
    pub fn threshold_color(self, default_color: impl IntoRgba, stops: impl IntoColorStops) -> FieldBind<Rgba> {
        self.with_transform(ValueTransform::ThresholdColor(ThresholdColor {
            default_color: default_color.into_rgba(),
            stops: stops.into_color_stops(),
        }))
    }
    fn compare(self, op: CompareOp, value: f64) -> FieldBind<bool> {
        self.with_transform(ValueTransform::CompareBool(CompareBool {
            op,
            value: FiniteF64::try_new(value).expect("CompareBool value must be finite"),
        }))
    }
    pub fn gt(self, value: f64) -> FieldBind<bool> { self.compare(CompareOp::Gt, value) }
    pub fn gte(self, value: f64) -> FieldBind<bool> { self.compare(CompareOp::Gte, value) }
    pub fn lt(self, value: f64) -> FieldBind<bool> { self.compare(CompareOp::Lt, value) }
    pub fn lte(self, value: f64) -> FieldBind<bool> { self.compare(CompareOp::Lte, value) }
    pub fn eq_num(self, value: f64) -> FieldBind<bool> { self.compare(CompareOp::Eq, value) }
    pub fn neq_num(self, value: f64) -> FieldBind<bool> { self.compare(CompareOp::Neq, value) }
}

impl FieldBind<String> {
    pub fn eq_str(self, value: impl Into<String>) -> FieldBind<bool> {
        self.with_transform(ValueTransform::StringEq(StringEq { value: value.into(), invert: false }))
    }
    pub fn neq_str(self, value: impl Into<String>) -> FieldBind<bool> {
        self.with_transform(ValueTransform::StringEq(StringEq { value: value.into(), invert: true }))
    }
}

impl<T> From<FieldBind<T>> for Bind {
    fn from(value: FieldBind<T>) -> Self { value.bind }
}
impl<T> From<FieldBind<T>> for CollectionSource {
    fn from(value: FieldBind<T>) -> Self { Self::Member(value.bind) }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FormattedBind(pub Bind);

impl From<FormattedBind> for Bind {
    fn from(value: FormattedBind) -> Self { value.0 }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParamRef(pub String);

impl ParamRef {
    pub fn param_name(&self) -> ParamName { ParamName { name: self.0.clone() } }
}
impl From<ParamRef> for ParamName { fn from(p: ParamRef) -> Self { p.param_name() } }
impl From<ParamRef> for CommandRef { fn from(p: ParamRef) -> Self { Self::Param(p.param_name()) } }
impl From<ParamRef> for CollectionSource { fn from(p: ParamRef) -> Self { Self::Param(p.param_name()) } }

pub fn param(name: impl Into<String>) -> ParamRef { ParamRef(name.into()) }
pub fn bind<S: StateRecord, T>(state: &StateRef<S>, field: FieldRef<S, T>) -> FieldBind<T> { state.field(field) }
pub fn item<R, T>(field: FieldRef<R, T>) -> FieldBind<T> {
    FieldBind {
        bind: Bind { source: StateSource::Item, member: field.member_path(), format: None, transform: None },
        _marker: PhantomData,
    }
}
pub fn records<S: StateRecord>(key_prefix: impl Into<String>) -> CollectionSource {
    CollectionSource::Records(RecordsSource { provider: None, schema: S::RECORD_SCHEMA.to_string(), key_prefix: key_prefix.into() })
}
pub fn command_ref(id: impl Into<String>) -> CommandRef { CommandRef::Id(crate::CommandIdRef { id: id.into() }) }

// ---------------------------------------------------------------------------
// Conversion Traits & Unit/Color Helpers
// ---------------------------------------------------------------------------

pub trait IntoValString { fn into_val_string(self) -> ValString; }
impl IntoValString for ValString { fn into_val_string(self) -> ValString { self } }
impl IntoValString for &str { fn into_val_string(self) -> ValString { ValString::Const(ValStringConst { value: self.to_owned() }) } }
impl IntoValString for String { fn into_val_string(self) -> ValString { ValString::Const(ValStringConst { value: self }) } }
impl IntoValString for &String { fn into_val_string(self) -> ValString { ValString::Const(ValStringConst { value: self.clone() }) } }
impl IntoValString for ParamRef { fn into_val_string(self) -> ValString { ValString::Param(self.param_name()) } }
impl IntoValString for FieldBind<String> { fn into_val_string(self) -> ValString { ValString::Bind(self.bind) } }
impl IntoValString for FormattedBind { fn into_val_string(self) -> ValString { ValString::Bind(self.0) } }
impl IntoValString for Bind { fn into_val_string(self) -> ValString { ValString::Bind(self) } }

pub trait IntoValBool { fn into_val_bool(self) -> ValBool; }
impl IntoValBool for ValBool { fn into_val_bool(self) -> ValBool { self } }
impl IntoValBool for bool { fn into_val_bool(self) -> ValBool { ValBool::Const(ValBoolConst { value: self }) } }
impl IntoValBool for ParamRef { fn into_val_bool(self) -> ValBool { ValBool::Param(self.param_name()) } }
impl IntoValBool for FieldBind<bool> { fn into_val_bool(self) -> ValBool { ValBool::Bind(self.bind) } }
impl IntoValBool for Bind { fn into_val_bool(self) -> ValBool { ValBool::Bind(self) } }

pub trait IntoValF64 { fn into_val_f64(self) -> ValFiniteF64; }
impl IntoValF64 for ValFiniteF64 { fn into_val_f64(self) -> ValFiniteF64 { self } }
impl IntoValF64 for FiniteF64 { fn into_val_f64(self) -> ValFiniteF64 { ValFiniteF64::Const(ValFiniteF64Const { value: self }) } }
impl IntoValF64 for f64 {
    fn into_val_f64(self) -> ValFiniteF64 {
        ValFiniteF64::Const(ValFiniteF64Const { value: FiniteF64::try_new(self).expect("ValFiniteF64 requires finite f64") })
    }
}
impl IntoValF64 for ParamRef { fn into_val_f64(self) -> ValFiniteF64 { ValFiniteF64::Param(self.param_name()) } }
impl IntoValF64 for Bind { fn into_val_f64(self) -> ValFiniteF64 { ValFiniteF64::Bind(self) } }
macro_rules! impl_num_bind {
    ($($t:ty),* $(,)?) => { $(impl IntoValF64 for FieldBind<$t> { fn into_val_f64(self) -> ValFiniteF64 { ValFiniteF64::Bind(self.bind) } })* };
}
impl_num_bind!(f64, f32, i64, i32, u64, u32, FiniteF64, NonNegF64);

pub trait IntoValOpacity { fn into_val_opacity(self) -> ValOpacity; }
impl IntoValOpacity for ValOpacity { fn into_val_opacity(self) -> ValOpacity { self } }
impl IntoValOpacity for Opacity { fn into_val_opacity(self) -> ValOpacity { ValOpacity::Const(ValOpacityConst { value: self }) } }
impl IntoValOpacity for f64 {
    fn into_val_opacity(self) -> ValOpacity {
        ValOpacity::Const(ValOpacityConst { value: Opacity::try_new(self).expect("ValOpacity requires 0.0..=1.0") })
    }
}
impl IntoValOpacity for ParamRef { fn into_val_opacity(self) -> ValOpacity { ValOpacity::Param(self.param_name()) } }
impl IntoValOpacity for FieldBind<f64> { fn into_val_opacity(self) -> ValOpacity { ValOpacity::Bind(self.bind) } }
impl IntoValOpacity for FieldBind<Opacity> { fn into_val_opacity(self) -> ValOpacity { ValOpacity::Bind(self.bind) } }
impl IntoValOpacity for Bind { fn into_val_opacity(self) -> ValOpacity { ValOpacity::Bind(self) } }

pub trait IntoColorVal { fn into_color_val(self) -> ColorVal; }
impl IntoColorVal for ColorVal { fn into_color_val(self) -> ColorVal { self } }
impl IntoColorVal for ColorRef {
    fn into_color_val(self) -> ColorVal {
        match self { ColorRef::Token(t) => ColorVal::Token(t), ColorRef::Rgba(c) => ColorVal::Rgba(c) }
    }
}
impl IntoColorVal for Rgba { fn into_color_val(self) -> ColorVal { ColorVal::Rgba(self) } }
impl IntoColorVal for ThemeToken { fn into_color_val(self) -> ColorVal { ColorVal::Token(self) } }
impl IntoColorVal for ParamRef { fn into_color_val(self) -> ColorVal { ColorVal::Param(self.param_name()) } }
impl IntoColorVal for FieldBind<String> { fn into_color_val(self) -> ColorVal { ColorVal::Bind(self.bind) } }
impl IntoColorVal for FieldBind<Rgba> { fn into_color_val(self) -> ColorVal { ColorVal::Bind(self.bind) } }
impl IntoColorVal for FieldBind<ColorRef> { fn into_color_val(self) -> ColorVal { ColorVal::Bind(self.bind) } }
impl IntoColorVal for Bind { fn into_color_val(self) -> ColorVal { ColorVal::Bind(self) } }

pub trait IntoDimensionVal { fn into_dimension_val(self) -> DimensionVal; }
impl IntoDimensionVal for DimensionVal { fn into_dimension_val(self) -> DimensionVal { self } }
impl IntoDimensionVal for f64 { fn into_dimension_val(self) -> DimensionVal { px(self) } }

pub trait IntoFillPaint { fn into_fill_paint(self) -> FillPaint; }
impl IntoFillPaint for FillPaint { fn into_fill_paint(self) -> FillPaint { self } }
impl<T: IntoColorVal> IntoFillPaint for T {
    fn into_fill_paint(self) -> FillPaint { FillPaint::Solid(SolidFill { color: self.into_color_val() }) }
}

pub trait IntoStaticFillPaint { fn into_static_fill_paint(self) -> StaticFillPaint; }
impl IntoStaticFillPaint for StaticFillPaint { fn into_static_fill_paint(self) -> StaticFillPaint { self } }
impl IntoStaticFillPaint for ColorRef { fn into_static_fill_paint(self) -> StaticFillPaint { StaticFillPaint::Solid(StaticSolidFill { color: self }) } }
impl IntoStaticFillPaint for Rgba { fn into_static_fill_paint(self) -> StaticFillPaint { StaticFillPaint::Solid(StaticSolidFill { color: ColorRef::Rgba(self) }) } }
impl IntoStaticFillPaint for ThemeToken { fn into_static_fill_paint(self) -> StaticFillPaint { StaticFillPaint::Solid(StaticSolidFill { color: ColorRef::Token(self) }) } }

pub trait IntoEdges { fn into_edges(self) -> Edges; }
impl IntoEdges for Edges { fn into_edges(self) -> Edges { self } }
impl<D: IntoDimensionVal> IntoEdges for D {
    fn into_edges(self) -> Edges {
        let d = self.into_dimension_val();
        Edges { top: d.clone(), right: d.clone(), bottom: d.clone(), left: d }
    }
}
impl<V: IntoDimensionVal, H: IntoDimensionVal> IntoEdges for (V, H) {
    fn into_edges(self) -> Edges {
        let (v, h) = (self.0.into_dimension_val(), self.1.into_dimension_val());
        Edges { top: v.clone(), right: h.clone(), bottom: v, left: h }
    }
}
impl<T: IntoDimensionVal, R: IntoDimensionVal, B: IntoDimensionVal, L: IntoDimensionVal> IntoEdges for (T, R, B, L) {
    fn into_edges(self) -> Edges {
        Edges { top: self.0.into_dimension_val(), right: self.1.into_dimension_val(), bottom: self.2.into_dimension_val(), left: self.3.into_dimension_val() }
    }
}

pub trait IntoCornerRadii { fn into_corner_radii(self) -> CornerRadii; }
impl IntoCornerRadii for CornerRadii { fn into_corner_radii(self) -> CornerRadii { self } }
impl<V: IntoValF64> IntoCornerRadii for V {
    fn into_corner_radii(self) -> CornerRadii {
        let r = self.into_val_f64();
        CornerRadii { tl: r.clone(), tr: r.clone(), br: r.clone(), bl: r }
    }
}
impl IntoCornerRadii for (f64, f64, f64, f64) {
    fn into_corner_radii(self) -> CornerRadii {
        CornerRadii { tl: self.0.into_val_f64(), tr: self.1.into_val_f64(), br: self.2.into_val_f64(), bl: self.3.into_val_f64() }
    }
}

pub trait IntoStaticCornerRadii { fn into_static_corner_radii(self) -> StaticCornerRadii; }
impl IntoStaticCornerRadii for StaticCornerRadii { fn into_static_corner_radii(self) -> StaticCornerRadii { self } }
impl IntoStaticCornerRadii for f64 {
    fn into_static_corner_radii(self) -> StaticCornerRadii {
        let n = NonNegF64::try_new(self).expect("radius >= 0");
        StaticCornerRadii { tl: n, tr: n, br: n, bl: n }
    }
}
impl IntoStaticCornerRadii for (f64, f64, f64, f64) {
    fn into_static_corner_radii(self) -> StaticCornerRadii {
        let nn = |v| NonNegF64::try_new(v).expect("radius >= 0");
        StaticCornerRadii { tl: nn(self.0), tr: nn(self.1), br: nn(self.2), bl: nn(self.3) }
    }
}

pub trait IntoCommandRef { fn into_command_ref(self) -> CommandRef; }
impl IntoCommandRef for CommandRef { fn into_command_ref(self) -> CommandRef { self } }
impl IntoCommandRef for &str { fn into_command_ref(self) -> CommandRef { command_ref(self) } }
impl IntoCommandRef for String { fn into_command_ref(self) -> CommandRef { command_ref(self) } }
impl IntoCommandRef for ParamRef { fn into_command_ref(self) -> CommandRef { CommandRef::Param(self.param_name()) } }

pub trait IntoOptionList { fn into_option_list(self) -> OptionList; }
impl IntoOptionList for OptionList { fn into_option_list(self) -> OptionList { self } }
impl IntoOptionList for Vec<SelectOption> {
    fn into_option_list(self) -> OptionList { OptionList::Literal(crate::LiteralOptions { options: self }) }
}
impl IntoOptionList for &[(&str, &str)] {
    fn into_option_list(self) -> OptionList {
        OptionList::Literal(crate::LiteralOptions {
            options: self.iter().map(|(v, l)| SelectOption { value: (*v).into(), label: (*l).into() }).collect(),
        })
    }
}
impl<const N: usize> IntoOptionList for [(&str, &str); N] {
    fn into_option_list(self) -> OptionList { self.as_slice().into_option_list() }
}

pub trait IntoVersion { fn into_version(self) -> Version; }
impl IntoVersion for Version { fn into_version(self) -> Version { self } }
impl IntoVersion for i64 { fn into_version(self) -> Version { Version::try_new(self).expect("Version >= 0") } }

pub fn px(value: impl IntoValF64) -> DimensionVal { DimensionVal::Px(DimensionValPx { value: value.into_val_f64() }) }
pub fn pct(value: impl IntoValF64) -> DimensionVal { DimensionVal::Percent(DimensionValPercent { value: value.into_val_f64() }) }
pub fn fr(value: impl IntoValF64) -> DimensionVal { DimensionVal::Fr(DimensionValFr { value: value.into_val_f64() }) }
pub fn auto() -> DimensionVal { DimensionVal::Auto }
pub fn content() -> DimensionVal { DimensionVal::Content }

pub fn rgba(r: u8, g: u8, b: u8, a: u8) -> ColorRef {
    ColorRef::Rgba(Rgba {
        r: crate::Channel::try_new(r).expect("channel"),
        g: crate::Channel::try_new(g).expect("channel"),
        b: crate::Channel::try_new(b).expect("channel"),
        a: crate::Channel::try_new(a).expect("channel"),
    })
}

pub fn try_hex(value: &str) -> Result<ColorRef, ThingDomainError> {
    let raw = value.strip_prefix('#').ok_or_else(|| ThingDomainError::new("Color", "hex", "hex color must start with '#'"))?;
    if (raw.len() != 6 && raw.len() != 8) || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ThingDomainError::new("Color", "hex", "expected #RRGGBB or #RRGGBBAA"));
    }
    let byte = |idx: usize| u8::from_str_radix(&raw[idx * 2..idx * 2 + 2], 16).expect("hex");
    Ok(rgba(byte(0), byte(1), byte(2), if raw.len() == 8 { byte(3) } else { 255 }))
}

pub fn hex(value: &str) -> ColorRef { try_hex(value).unwrap_or_else(|e| panic!("{e}")) }
pub fn token(name: impl Into<String>) -> ColorRef { ColorRef::Token(ThemeToken { name: name.into() }) }
pub fn solid(color: impl IntoColorVal) -> FillPaint { FillPaint::Solid(SolidFill { color: color.into_color_val() }) }

// ---------------------------------------------------------------------------
// Ui, SurfaceBuilder, CompositionBuilder, ProviderSurface
// ---------------------------------------------------------------------------

pub struct Ui;

impl Ui {
    pub fn surface(
        provider_id: impl Into<String>,
        label: impl Into<String>,
        version: impl IntoVersion,
        title: impl Into<String>,
    ) -> SurfaceBuilder {
        SurfaceBuilder {
            provider_id: provider_id.into(),
            label: Segment::try_new(label).expect("valid surface label segment"),
            version: version.into_version(),
            title: title.into(),
            root: None,
            commands: Vec::new(),
            shortcuts: Vec::new(),
            styles: Vec::new(),
        }
    }

    pub fn composition(publisher: impl Into<String>, name: impl Into<String>, version: impl IntoVersion) -> CompositionBuilder {
        CompositionBuilder {
            publisher: publisher.into(),
            name: Segment::try_new(name).expect("valid composition name segment"),
            version: version.into_version(),
            params: Vec::new(),
            body: None,
        }
    }

    pub fn col() -> BoxBuilder { col() }
    pub fn row() -> BoxBuilder { row() }
    pub fn grid() -> BoxBuilder { grid() }
    pub fn box_() -> BoxBuilder { box_() }
    pub fn text(content: impl IntoValString) -> TextBuilder { text(content) }
    pub fn text_span(text: impl IntoValString) -> TextSpanBuilder { text_span(text) }
    pub fn rich_text(spans: impl IntoIterator<Item = impl Into<crate::TextSpan>>) -> TextBuilder { rich_text(spans) }
    pub fn button(on_activate: impl IntoCommandRef, content: impl Into<Node>) -> ButtonBuilder { button(on_activate, content) }
    pub fn toggle(checked: impl IntoValBool, on_change: impl IntoCommandRef) -> ToggleBuilder { toggle(checked, on_change) }
    pub fn slider(min: f64, max: f64, step: f64, value: impl IntoValF64, commit: impl IntoCommandRef) -> SliderBuilder {
        slider(min, max, step, value, commit)
    }
    pub fn text_input(initial: impl IntoValString, submit: impl IntoCommandRef) -> TextInputBuilder { text_input(initial, submit) }
    pub fn select(options: impl IntoOptionList, value: impl Into<Bind>, on_change: impl IntoCommandRef) -> SelectBuilder {
        select(options, value, on_change)
    }
    pub fn image(catalog: impl Into<String>, asset: impl Into<String>) -> ImageBuilder { image(catalog, asset) }
    pub fn repeat(collection: impl Into<CollectionSource>, key_member: impl Into<MemberPath>, template: impl Into<Node>) -> RepeatBuilder {
        repeat(collection, key_member, template)
    }
    pub fn overlay(anchor: crate::Anchor, dismiss: impl IntoCommandRef) -> OverlayBuilder { overlay(anchor, dismiss) }
    pub fn plot(series: impl Into<Bind>, mark: crate::PlotMark) -> PlotBuilder { plot(series, mark) }
    pub fn plot_series(series: impl Into<Bind>, mark: crate::PlotMark) -> PlotSeriesBuilder { plot_series(series, mark) }
    pub fn linear_grad<C: IntoColorVal>(
        start_x: f64,
        start_y: f64,
        end_x: f64,
        end_y: f64,
        stops: impl IntoIterator<Item = (f64, C)>,
    ) -> GradientBuilder {
        linear_grad(start_x, start_y, end_x, end_y, stops)
    }
    pub fn radial_grad<C: IntoColorVal>(
        cx: f64,
        cy: f64,
        radius: f64,
        stops: impl IntoIterator<Item = (f64, C)>,
    ) -> GradientBuilder {
        radial_grad(cx, cy, radius, stops)
    }
    pub fn path(width: f64, height: f64) -> PathBuilder { path(width, height) }
    pub fn embed(slot_kind: impl Into<String>, slot_id: impl Into<String>, width: f64, height: f64) -> EmbedBuilder {
        embed(slot_kind, slot_id, width, height)
    }
    pub fn drag(payload: impl IntoValString, on_drop: impl IntoCommandRef) -> DragBuilder {
        drag(payload, on_drop)
    }
    pub fn use_(composition: crate::CompositionRef, args: impl IntoIterator<Item = crate::Arg>) -> UseBuilder { use_(composition, args) }
    pub fn slot(param_name: impl Into<String>) -> SlotBuilder { slot(param_name) }
}

pub struct SurfaceBuilder {
    provider_id: String,
    label: Segment,
    version: Version,
    title: String,
    root: Option<Node>,
    commands: Vec<CommandDecl>,
    shortcuts: Vec<ShortcutDecl>,
    styles: Vec<crate::StyleClass>,
}

impl SurfaceBuilder {
    pub fn style_class(
        mut self,
        name: impl Into<String>,
        f: impl FnOnce(StyleClassBuilder) -> StyleClassBuilder,
    ) -> Self {
        self.styles.push(f(StyleClassBuilder::new(name)).build());
        self
    }
    pub fn command(mut self, id: impl Into<String>, payload_schema: impl Into<String>, captures: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.commands.push(CommandDecl { id: id.into(), payload_schema: payload_schema.into(), captures: captures.into_iter().map(Into::into).collect(), confirm: None });
        self
    }
    pub fn command_confirm(mut self, id: impl Into<String>, payload_schema: impl Into<String>, captures: impl IntoIterator<Item = impl Into<String>>, confirm: impl Into<String>) -> Self {
        self.commands.push(CommandDecl { id: id.into(), payload_schema: payload_schema.into(), captures: captures.into_iter().map(Into::into).collect(), confirm: Some(confirm.into()) });
        self
    }
    pub fn shortcut(mut self, key: ShortcutKey, modifiers: KeyModifiers, command: impl Into<String>) -> Self {
        self.shortcuts.push(ShortcutDecl { key, modifiers, command: command.into(), allow_repeat: false });
        self
    }
    pub fn shortcut_repeat(mut self, key: ShortcutKey, modifiers: KeyModifiers, command: impl Into<String>, allow_repeat: bool) -> Self {
        self.shortcuts.push(ShortcutDecl { key, modifiers, command: command.into(), allow_repeat });
        self
    }
    pub fn root(mut self, root: impl Into<Node>) -> Self { self.root = Some(root.into()); self }
    pub fn build(self) -> SurfaceDocument {
        let mut root = self.root.unwrap_or_else(|| col().into());
        resolve_auto_ids_pre_order(&mut root);
        SurfaceDocument {
            provider_id: self.provider_id, label: self.label, version: self.version, title: self.title,
            root, commands: self.commands, shortcuts: self.shortcuts,
            styles: (!self.styles.is_empty()).then_some(self.styles),
        }
    }
    pub fn into_provider_surface(self) -> ProviderSurface { ProviderSurface::new(self.build()) }
}

pub struct CompositionBuilder {
    publisher: String,
    name: Segment,
    version: Version,
    params: Vec<ParamDecl>,
    body: Option<Node>,
}

impl CompositionBuilder {
    pub fn param(mut self, name: impl Into<String>, kind: ParamKind) -> Self { self.params.push(ParamDecl { name: name.into(), kind }); self }
    pub fn body(mut self, body: impl Into<Node>) -> Self { self.body = Some(body.into()); self }
    pub fn build(self) -> CompositionDocument {
        let mut body = self.body.unwrap_or_else(|| col().into());
        resolve_auto_ids_pre_order(&mut body);
        CompositionDocument { publisher: self.publisher, name: self.name, version: self.version, params: self.params, body }
    }
}

fn resolve_auto_ids_pre_order(node: &mut Node) {
    fn walk(node: &mut Node, counter: &mut u64) {
        let mut assign = |common: &mut crate::NodeCommon| {
            if common.id == AUTO_ID {
                common.id = format!("n{counter}");
                *counter += 1;
            }
        };
        match node {
            Node::Box(n) => {
                assign(&mut n.common);
                for c in &mut n.children {
                    walk(c, counter);
                }
                if let Some(tip) = &mut n.tooltip_node {
                    walk(tip, counter);
                }
            }
            Node::Button(n) => {
                assign(&mut n.common);
                for c in &mut n.content {
                    walk(c, counter);
                }
                if let Some(tip) = &mut n.tooltip_node {
                    walk(tip, counter);
                }
            }
            Node::Repeat(n) => {
                assign(&mut n.common);
                walk(&mut n.template, counter);
            }
            Node::Overlay(n) => {
                assign(&mut n.common);
                for c in &mut n.children {
                    walk(c, counter);
                }
            }
            Node::Text(n) => assign(&mut n.common),
            Node::Image(n) => {
                assign(&mut n.common);
                if let Some(tip) = &mut n.tooltip_node {
                    walk(tip, counter);
                }
            }
            Node::Toggle(n) => assign(&mut n.common),
            Node::Slider(n) => assign(&mut n.common),
            Node::TextInput(n) => assign(&mut n.common),
            Node::Select(n) => assign(&mut n.common),
            Node::Plot(n) => assign(&mut n.common),
            Node::Path(n) => {
                assign(&mut n.common);
                if let Some(tip) = &mut n.tooltip_node {
                    walk(tip, counter);
                }
            }
            Node::Embed(n) => assign(&mut n.common),
            Node::Use(n) => assign(&mut n.common),
            Node::Slot(_) => {}
        }
    }
    let mut counter = 0u64;
    walk(node, &mut counter);
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderSurface {
    document: SurfaceDocument,
}

impl ProviderSurface {
    pub fn new(document: SurfaceDocument) -> Self { Self { document } }
    pub fn document(&self) -> &SurfaceDocument { &self.document }
    pub fn into_document(self) -> SurfaceDocument { self.document }
    pub fn surface_key(&self) -> String { self.document.record_key() }
    pub fn provider_id(&self) -> &str { &self.document.provider_id }
    pub fn label(&self) -> &Segment { &self.document.label }
    pub fn version(&self) -> Version { self.document.version }
    pub fn title(&self) -> &str { &self.document.title }
}

impl From<SurfaceDocument> for ProviderSurface { fn from(document: SurfaceDocument) -> Self { Self::new(document) } }
impl From<ProviderSurface> for SurfaceDocument { fn from(surface: ProviderSurface) -> Self { surface.document } }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CursorIcon, DatabaseEntry, Fields};

    #[derive(Clone, Debug, PartialEq, DatabaseEntry, Fields)]
    #[cultcache(type = "demo.default_schema.v1")]
    struct DefaultSchemaRecord {
        #[cultcache(key = 0)]
        pub value: i64,
    }

    #[test]
    fn database_entry_and_state_record_coexist_with_no_e0034_and_matching_default_schema() {
        assert_eq!(
            <DefaultSchemaRecord as DatabaseEntry>::SCHEMA_NAME,
            <DefaultSchemaRecord as StateRecord>::RECORD_SCHEMA
        );
        assert_eq!(DefaultSchemaRecord::RECORD_SCHEMA, "DefaultSchemaRecord");
        let r = StateRef::<DefaultSchemaRecord>::new("k1");
        assert_eq!(r.schema(), "DefaultSchemaRecord");
        let _ = r.field(DefaultSchemaRecord::VALUE);
    }

    #[test]
    fn style_override_builder_default_builds_without_panicking() {
        let ov = StyleOverrideBuilder::default().bg(hex("#112233")).build();
        assert!(ov.background.is_some());
    }

    #[derive(Clone, Debug, PartialEq, DatabaseEntry, Fields)]
    #[cultcache(type = "ygg.host.v1", schema = "ygg.host.v1")]
    struct ParityHostTelemetry {
        #[cultcache(key = 0)]
        pub cpu_pct: f64,
        #[cultcache(key = 1)]
        pub bar_hex: String,
        #[cultcache(key = 2)]
        pub status_label: String,
        #[cultcache(key = 3)]
        pub arc_end: f64,
        #[cultcache(key = 4)]
        pub top_px: f64,
    }

    #[test]
    fn cross_language_authoring_defaults_and_parity_bytes_match_cs_and_ts() {
        let host = StateRef::<ParityHostTelemetry>::with_provider("ygg.dash", "host:main");
        let surface = Ui::surface("ygg.dash", "parity", 1, "Parity Card")
            .command("ping", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .shortcut(
                ShortcutKey::Char(crate::ShortcutKeyChar {
                    ch: crate::CharKey::try_new("p").unwrap(),
                }),
                KeyModifiers { shift: false, ctrl: true, alt: false, meta: false },
                "ping",
            )
            .root(
                col()
                    .padding(12.0)
                    .gap(8.0)
                    .child(
                        text(host.field(ParityHostTelemetry::STATUS_LABEL))
                            .style_token("thing.heading")
                            .tooltip("Service status")
                            .cursor(CursorIcon::Pointer),
                    )
                    .child(
                        box_()
                            .width(pct(host.field(ParityHostTelemetry::CPU_PCT)))
                            .height(12.0)
                            .bg(hex("#38bdf8"))
                            .inset(Some(px(4.0)), None, None, Some(pct(5.0)))
                            .hit_mode(crate::HitMode::DropTarget)
                            .hover(|s| s.bg(hex("#1e293b")).cursor(CursorIcon::Grabbing))
                            .active(|s| s.opacity(0.75))
                            .drag_over(|s| s.border(2.0, hex("#38bdf8"))),
                    )
                    .child(
                        path(120.0, 120.0)
                            .fill(hex("#0f172a"))
                            .stroke_styled(
                                crate::StrokeStyle {
                                    width: NonNegF64::try_new(3.0).unwrap(),
                                    cap: crate::StrokeCap::Round,
                                    join: crate::StrokeJoin::Miter,
                                    miter_limit: FiniteF64::try_new(4.0).unwrap(),
                                },
                                hex("#38bdf8"),
                            )
                            .arc(60.0, 60.0, 42.0, -1.5, host.field(ParityHostTelemetry::ARC_END), 6.0),
                    ),
            )
            .into_provider_surface();

        let (_, bytes) = crate::wire::encode_surface(surface.document()).expect("encode_surface");
        let actual_hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let expected_parity_hex =
            "98a87967672e64617368a670617269747901ab50617269747920436172649200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb4020000000000000920091920091cb402000000000000094920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb4028000000000000920091920091cb402800000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c09200909392019b9da26e31920091c3920091cb3ff0000000000000c0920091ae5365727669636520737461747573920090920190c0c0c0c0c0c0920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091ab5374617475734c6162656cc0c0ad7468696e672e68656164696e67c3c0c29090c0c0c09200989da26e32920091c3920091cb3ff0000000000000c0c092029092009097999200919201941e293bccffc0c0c0c0c0c0c092069099c0c0c0c0cb3fe8000000000000c0c0c0c0c0c099c09292009192019438ccbdccf8ccffcb4000000000000000c0c0c0c0c0c0c0c0c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920191920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6437075506374c0c0920091920091cb4028000000000000929203909203909292039092039092009094920091920091cb4010000000000000c0c0920191920091cb4014000000000000920090920490920090920090920190cb0000000000000000cb3ff0000000000000920390909092009092039092039001019492009192019438ccbdccf8ccffc094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0c0920e9c9da26e33920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb405e000000000000cb405e00000000000091920996cb404e000000000000cb404e000000000000cb4045000000000000cbbff8000000000000920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6417263456e64c0c0920091cb4018000000000000c09200919201940f172accff94cb4008000000000000920290920090cb401000000000000092009192019438ccbdccf8ccffc0c0c0c0c0c0c09194a470696e67b867616d6563756c742e7468696e67332e656d7074792e763190c09194921091a17094c2c3c2c2a470696e67c2c0";
        assert_eq!(actual_hex, expected_parity_hex);

        let defaults_doc = Ui::surface("ygg.dash", "defaults", 1, "Defaults")
            .command("dismiss", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .root(
                col()
                    .child(box_().child(grid().child(text("hello"))))
                    .child(overlay(crate::Anchor::Viewport, "dismiss").child(text("modal"))),
            )
            .build();
        let Node::Box(ref root) = defaults_doc.root else { panic!("root box") };
        assert_eq!(root.common.id, "n0");
        let Node::Box(ref bx) = root.children[0] else { panic!("box") };
        assert_eq!(bx.common.id, "n1");
        assert_eq!(bx.style.display, crate::Display::Flex);
        assert_eq!(bx.style.direction, crate::Direction::Column);
        assert_eq!(bx.style.align_content, crate::ContentAlign::Auto);
        assert_eq!((bx.style.grid_column_span.get(), bx.style.grid_row_span.get()), (1, 1));
        let Node::Box(ref gr) = bx.children[0] else { panic!("grid") };
        assert_eq!(gr.common.id, "n2");
        assert_eq!(gr.style.display, crate::Display::Grid);
        assert_eq!(gr.style.direction, crate::Direction::Row);
        assert_eq!(gr.style.align_content, crate::ContentAlign::Auto);
        assert_eq!((gr.style.grid_column_span.get(), gr.style.grid_row_span.get()), (1, 1));
        let Node::Text(ref tx) = gr.children[0] else { panic!("text") };
        assert_eq!(tx.common.id, "n3");
        assert!(tx.wrap);
        let Node::Overlay(ref ov) = root.children[1] else { panic!("overlay") };
        assert_eq!(ov.common.id, "n4");
        assert!(ov.modal);
        let Node::Text(ref ov_tx) = ov.children[0] else { panic!("ov text") };
        assert_eq!(ov_tx.common.id, "n5");
    }

    #[derive(Clone, Debug, PartialEq, DatabaseEntry, Fields)]
    #[cultcache(type = "aetheria.hud.v1", schema = "aetheria.hud.v1")]
    struct ParityHudTelemetry {
        #[cultcache(key = 0)]
        pub screen_x: f64,
        #[cultcache(key = 1)]
        pub screen_y: f64,
        #[cultcache(key = 2)]
        pub sort_depth: f64,
        #[cultcache(key = 3)]
        pub search_query: String,
        #[cultcache(key = 4)]
        pub master_volume: f64,
        #[cultcache(key = 5)]
        pub item_id: String,
    }

    #[test]
    fn h2b_bridge_authoring_and_drag_event_wire_roundtrip() {
        let hud = StateRef::<ParityHudTelemetry>::with_provider("aetheria.hud", "hud:main");
        let surface = Ui::surface("aetheria.hud", "h2b_parity", 1, "H2b Parity")
            .command("search.submit", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .command("search.change", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .command("vol.commit", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .command("vol.scrub", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .command("inv.drag_start", crate::DRAG_EVENT_SCHEMA, Vec::<String>::new())
            .command("inv.drop", crate::DRAG_EVENT_SCHEMA, Vec::<String>::new())
            .command("inv.drag_cancel", crate::DRAG_EVENT_SCHEMA, Vec::<String>::new())
            .root(
                col()
                    .child(
                        box_()
                            .position(crate::Position::Absolute)
                            .translate(hud.field(ParityHudTelemetry::SCREEN_X), hud.field(ParityHudTelemetry::SCREEN_Y))
                            .z_order(hud.field(ParityHudTelemetry::SORT_DEPTH))
                            .hit_mode(crate::HitMode::Ignore)
                            .bg(hex("#0f172a")),
                    )
                    .child(
                        text_input(hud.field(ParityHudTelemetry::SEARCH_QUERY), "search.submit")
                            .placeholder("Search...")
                            .on_change("search.change"),
                    )
                    .child(
                        slider(0.0, 1.0, 0.01, hud.field(ParityHudTelemetry::MASTER_VOLUME), "vol.commit")
                            .on_scrub("vol.scrub"),
                    )
                    .child(
                        box_()
                            .hit_mode(crate::HitMode::DropTarget)
                            .dragging(|s| s.opacity(0.4))
                            .drag_over(|s| s.border(2.0, hex("#38bdf8")))
                            .drag(
                                drag(hud.field(ParityHudTelemetry::ITEM_ID), "inv.drop")
                                    .hide_off_surface(true)
                                    .threshold_px(4.0)
                                    .ghost_opacity(0.6)
                                    .on_drag_start("inv.drag_start")
                                    .on_cancel("inv.drag_cancel"),
                            ),
                    ),
            )
            .build();

        let (_, bytes) = crate::wire::encode_surface(&surface).expect("encode_surface");
        let actual_hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let expected_h2b_parity_hex =
            "98ac61657468657269612e687564aa6832625f70617269747901aa483262205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c0920090949200989da26e31920091c3920091cb3ff0000000000000c0c0920190920090c092920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a753637265656e58c0c0920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a753637265656e59c0c0920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a9536f72744465707468c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092019094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff000000000000092039090909200909203909203900101949200919201940f172accffc094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0c092069a9da26e32920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0c2920090920091a95365617263682e2e2e920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091ab5365617263685175657279c0c0920091ad7365617263682e7375626d6974920091ad7365617263682e6368616e6765c0c0c09205989da26e33920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb0000000000000000cb3ff0000000000000cb3f847ae147ae147b920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091ac4d6173746572566f6c756d65c0c0920091aa766f6c2e636f6d6d6974920091a9766f6c2e7363727562c09200989da26e34920091c3920091cb3ff0000000000000c0c092029092009097c0c0c0c099c09292009192019438ccbdccf8ccffcb4000000000000000c0c0c0c0c0c0c099c0c0c0c0cb3fd999999999999ac0c0c0c0c0c0c097920194920093ac61657468657269612e687564af61657468657269612e6875642e7631a86875643a6d61696e9191920091a64974656d4964c0c0c3cb4010000000000000920091a8696e762e64726f70cb3fe3333333333333920091ae696e762e647261675f7374617274920091af696e762e647261675f63616e63656cc0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c092009090c0c0c0c0c0c09794ad7365617263682e7375626d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094ad7365617263682e6368616e6765b867616d6563756c742e7468696e67332e656d7074792e763190c094aa766f6c2e636f6d6d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094a9766f6c2e7363727562b867616d6563756c742e7468696e67332e656d7074792e763190c094ae696e762e647261675f7374617274bd67616d6563756c742e7468696e67332e647261675f6576656e742e763190c094a8696e762e64726f70bd67616d6563756c742e7468696e67332e647261675f6576656e742e763190c094af696e762e647261675f63616e63656cbd67616d6563756c742e7468696e67332e647261675f6576656e742e763190c090c0";
        assert_eq!(actual_hex, expected_h2b_parity_hex);

        let path_drag = path(24.0, 24.0)
            .translate(1.0, 2.0)
            .z_order(3.0)
            .dragging(|s| s.opacity(0.5))
            .drag(drag("badge", "drop"))
            .build();
        let Node::Path(pnode) = path_drag else { panic!("expected path node") };
        assert!(pnode.common.translate.is_some());
        assert!(pnode.common.z_order.is_some());
        assert!(pnode.common.drag.is_some());
        assert!(pnode.common.states.as_ref().and_then(|s| s.dragging.as_ref()).is_some());

        let drag_ev = crate::DragEventPayload {
            phase: crate::DragPhase::Drop,
            payload: "item:sword".into(),
            surface_x: FiniteF64::try_new(140.0).unwrap(),
            surface_y: FiniteF64::try_new(40.0).unwrap(),
            over_surface: true,
            target: Some(crate::PointerHitTarget {
                node: "drop_slot".into(),
                items: vec!["slot_0".into()],
                x: FiniteF64::try_new(100.0).unwrap(),
                y: FiniteF64::try_new(0.0).unwrap(),
                local_x: FiniteF64::try_new(40.0).unwrap(),
                local_y: FiniteF64::try_new(40.0).unwrap(),
                width: FiniteF64::try_new(100.0).unwrap(),
                height: FiniteF64::try_new(80.0).unwrap(),
            }),
            modifiers: KeyModifiers { shift: true, ctrl: false, alt: false, meta: false },
        };
        let encoded = crate::encode_drag_event(&drag_ev).expect("encode_drag_event");
        assert_eq!(encoded.schema, crate::DRAG_EVENT_SCHEMA);
        let decoded = crate::decode_drag_event(&encoded).expect("decode_drag_event");
        assert_eq!(decoded, drag_ev);
    }

    #[test]
    fn h3a_gradient_units_and_plot_builder_roundtrip() {
        let host = StateRef::<ParityHostTelemetry>::with_provider("ygg.dash", "host:main");
        let surface = Ui::surface("ygg.dash", "h3a_parity", 1, "H3a Parity")
            .root(
                col()
                    .bg(linear_grad(0.0, 0.0, 1.0, 1.0, vec![(0.0, hex("#0f172a")), (1.0, hex("#1e293b"))]))
                    .border(
                        1.0,
                        radial_grad(0.5, 0.5, 0.5, vec![(0.0, hex("#38bdf8")), (1.0, hex("#0ea5e9"))])
                            .user_space(),
                    )
                    .child(
                        plot(host.field(ParityHostTelemetry::CPU_PCT), crate::PlotMark::Area)
                            .width(pct(100.0))
                            .height(48.0)
                            .stroke_paint(hex("#38bdf8"))
                            .fill_paint(linear_grad(
                                0.0,
                                0.0,
                                0.0,
                                1.0,
                                vec![(0.0, rgba(56, 189, 248, 140)), (1.0, rgba(56, 189, 248, 10))],
                            ))
                            .stroke_width(2.0)
                            .glow(0.0, 0.0, 5.0, rgba(56, 189, 248, 145))
                            .guides(rgba(125, 211, 252, 28))
                            .peak_marker(true)
                            .extra_series(
                                plot_series(host.field(ParityHostTelemetry::ARC_END), crate::PlotMark::Line)
                                    .stroke_paint(hex("#fbbf24"))
                                    .stroke_width(1.5),
                            ),
                    ),
            )
            .build();
        let (_, bytes) = crate::wire::encode_surface(&surface).expect("encode_surface");
        let decoded: SurfaceDocument = cultcache_rs::decode_payload(&bytes).expect("decode_surface");
        assert_eq!(decoded, surface);
    }

    #[test]
    fn h3b_style_class_selected_and_ellipsis_roundtrip() {
        let host = StateRef::<ParityHostTelemetry>::with_provider("ygg.dash", "host:main");
        let surface = Ui::surface("ygg.dash", "h3b_parity", 1, "H3b Parity")
            .command("select_tab", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .style_class("tab-btn", |c| {
                c.cursor(CursorIcon::Pointer)
                    .bg(hex("#0f172a"))
                    .radius(6.0)
                    .hover(|s| s.bg(hex("#1f3b5c")).border(1.0, hex("#7dd3fc99")))
                    .selected(|s| s.bg(rgba(56, 189, 248, 36)).border(1.0, rgba(125, 211, 252, 190)))
                    .active(|s| s.bg(hex("#0f2540")))
            })
            .root(
                col().child(
                    button(
                        "select_tab",
                        text(host.field(ParityHostTelemetry::STATUS_LABEL))
                            .wrap(false)
                            .ellipsis(true),
                    )
                    .style_class("tab-btn")
                    .selected(true)
                    .selected_style(|s| s.opacity(0.9)),
                ),
            )
            .build();
        let (_, bytes) = crate::wire::encode_surface(&surface).expect("encode_surface");
        let decoded: SurfaceDocument = cultcache_rs::decode_payload(&bytes).expect("decode_surface");
        assert_eq!(decoded, surface);
        assert_eq!(decoded.styles.as_ref().map(Vec::len), Some(1));
        let Node::Box(root) = &decoded.root else { panic!("root") };
        let Node::Button(btn) = &root.children[0] else { panic!("button") };
        assert_eq!(btn.common.style_class.as_deref(), Some("tab-btn"));
        assert!(btn.common.selected.is_some());
        assert!(btn.common.states.as_ref().and_then(|s| s.selected.as_ref()).is_some());
        let Node::Text(lbl) = &btn.content[0] else { panic!("text") };
        assert_eq!(lbl.ellipsis, Some(true));
    }

    #[test]
    fn h8d_rich_text_spans_cross_language_parity_and_roundtrip() {
        let host = StateRef::<ParityHostTelemetry>::with_provider("ygg.dash", "host:main");
        let surface = Ui::surface("ygg.dash", "h8d_parity", 1, "H8d Parity")
            .root(
                col().child(
                    rich_text([
                        text_span("HP: ")
                            .style_token("body.muted")
                            .bold(false)
                            .italic(false)
                            .underline(false),
                        text_span("100")
                            .color(rgba(255, 165, 0, 255))
                            .bold(true)
                            .underline(true),
                        text_span(" / ").italic(true),
                        text_span(host.field(ParityHostTelemetry::STATUS_LABEL))
                            .style_token("body.accent")
                            .color(host.field(ParityHostTelemetry::BAR_HEX)),
                    ])
                    .wrap(true)
                    .max_lines(3)
                    .ellipsis(true),
                ),
            )
            .build();
        let (_, bytes) = crate::wire::encode_surface(&surface).expect("encode_surface");
        let decoded: SurfaceDocument = cultcache_rs::decode_payload(&bytes).expect("decode_surface");
        assert_eq!(decoded, surface);
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        const EXPECTED_H8D_PARITY_HEX: &str = "98a87967672e64617368aa6838645f70617269747901aa483864205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c09200909192019b9da26e31920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091a0a4626f6479c303c29090c0c39496920091a448503a20aa626f64792e6d75746564c0c2c2c296920091a3313030c0920194ccffcca500ccffc3c0c396920091a3202f20c0c0c0c3c096920194920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091ab5374617475734c6162656cc0c0ab626f64792e616363656e74920294920093a87967672e64617368ab7967672e686f73742e7631a9686f73743a6d61696e9191920091a6426172486578c0c0c0c0c0c0c0c09090c0";
        assert_eq!(hex, EXPECTED_H8D_PARITY_HEX);
    }

    #[test]
    #[should_panic(expected = "LinearMap in_min and in_max must be distinct")]
    fn map_range_rejects_equal_in_bounds() {
        let host = StateRef::<ParityHostTelemetry>::with_provider("ygg.dash", "host:main");
        let _ = host.field(ParityHostTelemetry::CPU_PCT).map_range(50.0, 50.0, 0.0, 1.0);
    }

    #[test]
    #[should_panic(expected = "LinearMap bound must be finite")]
    fn map_range_rejects_non_finite_bound() {
        let host = StateRef::<ParityHostTelemetry>::with_provider("ygg.dash", "host:main");
        let _ = host.field(ParityHostTelemetry::CPU_PCT).map_range_unclamped(0.0, f64::NAN, 0.0, 1.0);
    }

    #[derive(Clone, Debug, PartialEq, DatabaseEntry, Fields)]
    #[cultcache(type = "ygg.h15a_form.v1", schema = "ygg.h15a_form.v1")]
    struct H15aFormState {
        #[cultcache(key = 0)]
        pub can_edit: bool,
        #[cultcache(key = 1)]
        pub volume: f64,
        #[cultcache(key = 2)]
        pub choice: String,
    }

    #[test]
    fn h15a_form_controls_authoring_and_three_language_parity_roundtrip() {
        let form = StateRef::<H15aFormState>::with_provider("ygg.dash", "form:main");
        let surface = Ui::surface("ygg.dash", "h15a_parity", 1, "H15a Parity")
            .command("tog.change", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .command("sld.commit", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .command("pw.submit", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .command("sel.change", crate::EMPTY_PAYLOAD_SCHEMA, Vec::<String>::new())
            .root(
                col()
                    .child(toggle(false, "tog.change").enabled(false))
                    .child(
                        slider(0.0, 100.0, 1.0, form.field(H15aFormState::VOLUME), "sld.commit")
                            .enabled(form.field(H15aFormState::CAN_EDIT)),
                    )
                    .child(
                        text_input("", "pw.submit")
                            .password()
                            .read_only(true)
                            .max_length(32)
                            .enabled(true),
                    )
                    .child(
                        select(
                            [("a", "Alpha"), ("b", "Beta")],
                            form.field(H15aFormState::CHOICE),
                            "sel.change",
                        )
                        .enabled(false),
                    ),
            )
            .build();

        let (_, bytes) = crate::wire::encode_surface(&surface).expect("encode_surface");
        let actual_hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        const EXPECTED_H15A_PARITY_HEX: &str = "98a87967672e64617368ab683135615f70617269747901ab48313561205061726974799200989da26e30920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0dc001a92009092019092009092920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000094920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb0000000000000000920091920091cb000000000000000092920390920390929203909203909292039092039092009094c0c0c0c0920090920490920090920090920190cb0000000000000000cb3ff00000000000009203909090920090920390920390010194c0c094920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000920091cb0000000000000000c0920090949204949da26e31920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0920091c2920091aa746f672e6368616e6765920091c29205989da26e32920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0cb0000000000000000cb4059000000000000cb3ff0000000000000920194920093a87967672e64617368b07967672e683135615f666f726d2e7631a9666f726d3a6d61696e9191920091a6566f6c756d65c0c0920091aa736c642e636f6d6d6974c0920194920093a87967672e64617368b07967672e683135615f666f726d2e7631a9666f726d3a6d61696e9191920091a743616e45646974c0c092069a9da26e33920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c0c2920290920091a0920091a0920091a970772e7375626d6974c0920091c3c3209207959da26e34920091c3920091cb3ff0000000000000c0c0920090920090c0c0c0c0c0c09200919292a161a5416c70686192a162a44265746194920093a87967672e64617368b07967672e683135615f666f726d2e7631a9666f726d3a6d61696e9191920091a643686f696365c0c0920091aa73656c2e6368616e6765920091c2c0c0c09494aa746f672e6368616e6765b867616d6563756c742e7468696e67332e656d7074792e763190c094aa736c642e636f6d6d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094a970772e7375626d6974b867616d6563756c742e7468696e67332e656d7074792e763190c094aa73656c2e6368616e6765b867616d6563756c742e7468696e67332e656d7074792e763190c090c0";
        assert_eq!(actual_hex, EXPECTED_H15A_PARITY_HEX);
        let decoded: SurfaceDocument = cultcache_rs::decode_payload(&bytes).expect("decode_surface");
        assert_eq!(decoded, surface);

        let Node::Box(root) = &decoded.root else { panic!("expected Box root") };
        let Node::Toggle(tog) = &root.children[0] else { panic!("expected Toggle") };
        assert_eq!(tog.enabled, Some(ValBool::Const(ValBoolConst { value: false })));
        let Node::Slider(sld) = &root.children[1] else { panic!("expected Slider") };
        assert!(matches!(sld.enabled, Some(ValBool::Bind(_))));
        let Node::TextInput(inp) = &root.children[2] else { panic!("expected TextInput") };
        assert_eq!(inp.input_kind, crate::InputKind::Password);
        assert_eq!(inp.read_only, Some(true));
        assert_eq!(inp.max_length.map(|c| c.get()), Some(32));
        assert_eq!(inp.enabled, Some(ValBool::Const(ValBoolConst { value: true })));
        let Node::Select(sel) = &root.children[3] else { panic!("expected Select") };
        assert_eq!(sel.enabled, Some(ValBool::Const(ValBoolConst { value: false })));

        // Also exercise explicit input_kind(InputKind::Password) and max_length boundaries (0 and i32::MAX)
        let Node::TextInput(explicit_pw) = text_input("", "pw.submit")
            .input_kind(crate::InputKind::Password)
            .max_length(0)
            .into()
        else {
            panic!("expected TextInput");
        };
        assert_eq!(explicit_pw.input_kind, crate::InputKind::Password);
        assert_eq!(explicit_pw.max_length.map(|c| c.get()), Some(0));

        let Node::TextInput(max_pw) = text_input("", "pw.submit").max_length(i32::MAX).into() else {
            panic!("expected TextInput");
        };
        assert_eq!(max_pw.max_length.map(|c| c.get()), Some(i32::MAX));
    }

    #[test]
    #[should_panic(expected = "max_length >= 0")]
    fn text_input_max_length_rejects_negative() {
        let _ = text_input("", "pw.submit").max_length(-1);
    }
}
