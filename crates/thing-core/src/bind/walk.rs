//! The walk: every source site of a node, read from the state port, a member path and a terminal
//! type. Nothing here keeps a value: the port is the truth.

use std::collections::{HashMap, HashSet};

use thing_contract::*;

use super::format;
use super::{BindError, BindKey, Bound, Field, Instance, TextOverrides};
use crate::diagnostic::Code;
use crate::layout::{FontAxis as LayoutFontAxis, FontFeature as LayoutFontFeature, FontTag as LayoutFontTag};
use crate::port::{Address, Entry, Interest, Lookup, Record, StatePort, StateValue};
use crate::resolve::{Limits, grow};

#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) enum UnitKey {
    Field(Field),
    Repeat,
    Reactive(Want, BindKey),
}

/// What a surface's values are re-evaluated by: one site, one reactive style/paint/path bind, or one outermost Repeat.
pub(super) type Unit = (String, UnitKey);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct SiteFlags {
    pub(super) needs_layout: bool,
    pub(super) in_tooltip: bool,
}

/// What one unit bound: its values, reactive style/paint/path values, its instance lists, its Repeat faults,
/// the ids and node count its instances take, and the interests it read.
#[derive(Default)]
pub(super) struct Part {
    pub values: Vec<((String, Field), Bound, SiteFlags)>,
    pub reactive: Vec<((String, Want, BindKey), Bound, SiteFlags)>,
    pub instances: Vec<(String, Vec<Instance>, SiteFlags)>,
    pub errors: Vec<(String, BindError)>,
    pub text_overrides: Vec<(String, TextOverrides)>,
    pub ids: Vec<String>,
    pub nodes: usize,
    pub interests: HashSet<Interest>,
}

/// The value a Repeat's template reads through `Item`.
pub(super) enum Item {
    Value(StateValue),
    Fault(BindError),
}

pub(super) fn fault(code: Code, detail: impl Into<String>) -> BindError {
    BindError { code, detail: detail.into() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Want {
    Text,
    Number,
    Bool,
    Series,
    Color,
}

enum Site<'n> {
    Bool(&'n ValBool),
    Text(&'n ValString),
    Number(&'n ValFiniteF64),
    Opacity(&'n ValOpacity),
    Bind(&'n Bind, Want),
    Options(&'n OptionList),
    Asset(&'n ImageNode),
}

fn kind(value: &StateValue) -> &'static str {
    match value {
        StateValue::Nil => "nil",
        StateValue::Bool(_) => "bool",
        StateValue::Int(_) => "int",
        StateValue::Float(_) => "float",
        StateValue::Text(_) => "text",
        StateValue::Bytes(_) => "bytes",
        StateValue::List(_) => "list",
        StateValue::Record(_) => "record",
    }
}

fn number_of(value: &StateValue) -> Option<f64> {
    match value {
        StateValue::Int(n) => Some(*n as f64),
        StateValue::Float(n) => Some(*n),
        _ => None,
    }
}

fn parse_hex_color(s: &str) -> Option<Rgba> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'#') {
        return None;
    }
    let hex = &bytes[1..];
    if hex.len() != 6 && hex.len() != 8 {
        return None;
    }
    if !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(&s[1 + i * 2..1 + i * 2 + 2], 16).ok();
    let r = byte(0)?;
    let g = byte(1)?;
    let b = byte(2)?;
    let a = if hex.len() == 8 { byte(3)? } else { 255 };
    Some(Rgba {
        r: Channel::try_new(r).ok()?,
        g: Channel::try_new(g).ok()?,
        b: Channel::try_new(b).ok()?,
        a: Channel::try_new(a).ok()?,
    })
}

fn parse_channel(value: &StateValue) -> Option<Channel> {
    let StateValue::Int(n) = value else { return None };
    let byte = u8::try_from(*n).ok()?;
    Channel::try_new(byte).ok()
}

fn parse_rgba_list(items: &[StateValue]) -> Option<Rgba> {
    let [r, g, b, a] = items else { return None };
    Some(Rgba {
        r: parse_channel(r)?,
        g: parse_channel(g)?,
        b: parse_channel(b)?,
        a: parse_channel(a)?,
    })
}

fn parse_rgba_record(members: &[(String, StateValue)]) -> Option<Rgba> {
    if members.len() != 4 {
        return None;
    }
    let mut r = None;
    let mut g = None;
    let mut b = None;
    let mut a = None;
    for (name, val) in members {
        let ch = parse_channel(val)?;
        match name.as_str() {
            "r" if r.is_none() => r = Some(ch),
            "g" if g.is_none() => g = Some(ch),
            "b" if b.is_none() => b = Some(ch),
            "a" if a.is_none() => a = Some(ch),
            _ => return None,
        }
    }
    Some(Rgba { r: r?, g: g?, b: b?, a: a? })
}

/// Walk `path` from `value`. `Ok(None)` is a Nil reached, which is absence.
pub(super) fn walk<'v>(mut value: &'v StateValue, path: &MemberPath) -> Result<Option<&'v StateValue>, BindError> {
    for step in &path.steps {
        if matches!(value, StateValue::Nil) {
            return Ok(None);
        }
        value = match (step, value) {
            (MemberStep::Name(step), StateValue::Record(_)) => value
                .member(&step.name)
                .ok_or_else(|| fault(Code::BindMemberMissing, format!("the record has no member {}", step.name)))?,
            (MemberStep::Index(step), StateValue::List(items)) => items.get(step.index.get() as usize).ok_or_else(|| {
                fault(Code::BindMemberMissing, format!("the list has no index {}", step.index.get()))
            })?,
            (MemberStep::Name(step), other) => {
                return Err(fault(Code::BindTypeMismatch, format!("member {} asked of a {}", step.name, kind(other))));
            }
            (MemberStep::Index(step), other) => {
                return Err(fault(Code::BindTypeMismatch, format!("index {} asked of a {}", step.index.get(), kind(other))));
            }
        };
    }
    Ok(if matches!(value, StateValue::Nil) { None } else { Some(value) })
}

fn apply_compare_op(ord: std::cmp::Ordering, op: CompareOp) -> bool {
    use std::cmp::Ordering::*;
    match op {
        CompareOp::Gt => ord == Greater,
        CompareOp::Gte => ord != Less,
        CompareOp::Lt => ord == Less,
        CompareOp::Lte => ord != Greater,
        CompareOp::Eq => ord == Equal,
        CompareOp::Neq => ord != Equal,
    }
}

fn compare_int_f64(i: i128, target: f64, op: CompareOp) -> bool {
    use std::cmp::Ordering;
    const MIN_EXACT: f64 = -170141183460469231731687303715884105728.0; // -2^127 == i128::MIN as f64
    const SUP_EXACT: f64 = 170141183460469231731687303715884105728.0; // +2^127
    let ord = if target < MIN_EXACT {
        Ordering::Greater
    } else if target >= SUP_EXACT {
        Ordering::Less
    } else if target.fract() == 0.0 {
        i.cmp(&(target as i128))
    } else {
        // |target| < 2^52 whenever fract() != 0.0, so floor() fits in i128 without loss.
        let floor_i = target.floor() as i128;
        if i <= floor_i { Ordering::Less } else { Ordering::Greater }
    };
    apply_compare_op(ord, op)
}

fn apply_transform(value: &StateValue, want: Want, tx: &ValueTransform) -> Result<Bound, BindError> {
    match tx {
        ValueTransform::LinearMap(lm) => {
            if want != Want::Number {
                return Err(fault(Code::BindTypeMismatch, "LinearMap transform requires a number site"));
            }
            let Some(in_val) = number_of(value) else {
                return Err(fault(
                    Code::BindTypeMismatch,
                    format!("LinearMap requires a numeric value, got {}", kind(value)),
                ));
            };
            let in_min = lm.in_min.get();
            let in_max = lm.in_max.get();
            let out_min = lm.out_min.get();
            let out_max = lm.out_max.get();
            if !in_val.is_finite()
                || !in_min.is_finite()
                || !in_max.is_finite()
                || !out_min.is_finite()
                || !out_max.is_finite()
            {
                return Err(fault(Code::BindTypeMismatch, "LinearMap requires finite input and bounds"));
            }
            if in_min == in_max {
                return Err(fault(Code::BindTypeMismatch, "LinearMap requires in_min != in_max"));
            }
            let t = crate::render::plot::halved(in_val, (in_min, in_max));
            if !t.is_finite() {
                return Err(fault(Code::BindTypeMismatch, "LinearMap normalized factor is not finite"));
            }
            let raw = out_min + t * (out_max - out_min);
            let raw = if raw.is_finite() {
                raw
            } else {
                (out_min / 2.0 + t * (out_max / 2.0 - out_min / 2.0)) * 2.0
            };
            if !raw.is_finite() {
                return Err(fault(Code::BindTypeMismatch, "LinearMap produced non-finite output"));
            }
            let (lo, hi) = (out_min.min(out_max), out_min.max(out_max));
            let out = if lm.clamp { raw.clamp(lo, hi) } else { raw };
            Ok(Bound::Number(out))
        }
        ValueTransform::ThresholdColor(tc) => {
            if want != Want::Color {
                return Err(fault(Code::BindTypeMismatch, "ThresholdColor transform requires a color site"));
            }
            let Some(in_val) = number_of(value) else {
                return Err(fault(
                    Code::BindTypeMismatch,
                    format!("ThresholdColor requires a numeric value, got {}", kind(value)),
                ));
            };
            if !in_val.is_finite() {
                return Err(fault(Code::BindTypeMismatch, "ThresholdColor requires a finite number"));
            }
            let mut best: Option<(f64, Rgba)> = None;
            for stop in &tc.stops {
                let min = stop.min.get();
                if !min.is_finite() {
                    return Err(fault(Code::BindTypeMismatch, "ThresholdColor stop min must be finite"));
                }
                if in_val >= min {
                    match best {
                        None => best = Some((min, stop.color)),
                        Some((best_min, _)) if min >= best_min => best = Some((min, stop.color)),
                        _ => {}
                    }
                }
            }
            Ok(Bound::Color(best.map_or(tc.default_color, |(_, c)| c)))
        }
        ValueTransform::CompareBool(cb) => {
            if want != Want::Bool {
                return Err(fault(Code::BindTypeMismatch, "CompareBool transform requires a bool site"));
            }
            let target = cb.value.get();
            if !target.is_finite() {
                return Err(fault(Code::BindTypeMismatch, "CompareBool target must be finite"));
            }
            let matched = match value {
                StateValue::Int(i) => compare_int_f64(*i, target, cb.op),
                StateValue::Float(f) => {
                    if !f.is_finite() {
                        return Err(fault(Code::BindTypeMismatch, "CompareBool requires a finite number"));
                    }
                    let ord = f.partial_cmp(&target).expect("finite f64s order");
                    apply_compare_op(ord, cb.op)
                }
                other => {
                    return Err(fault(
                        Code::BindTypeMismatch,
                        format!("CompareBool requires a numeric value, got {}", kind(other)),
                    ));
                }
            };
            Ok(Bound::Bool(matched))
        }
        ValueTransform::StringEq(se) => {
            if want != Want::Bool {
                return Err(fault(Code::BindTypeMismatch, "StringEq transform requires a bool site"));
            }
            let StateValue::Text(s) = value else {
                return Err(fault(
                    Code::BindTypeMismatch,
                    format!("StringEq requires a string value, got {}", kind(value)),
                ));
            };
            let eq = s == &se.value;
            Ok(Bound::Bool(if se.invert { !eq } else { eq }))
        }
    }
}

/// A value at the type its site takes. No value is coerced; a Format is the only road from a
/// number to text, and a ValueTransform is a closed non-VM projection.
fn terminal(
    value: &StateValue,
    want: Want,
    format: Option<&Format>,
    transform: Option<&ValueTransform>,
) -> Result<Bound, BindError> {
    if format.is_some() && transform.is_some() {
        return Err(fault(Code::BindTypeMismatch, "Bind cannot set both format and transform"));
    }
    if let Some(tx) = transform {
        return apply_transform(value, want, tx);
    }
    let mismatch = |why: &str| Err(fault(Code::BindTypeMismatch, format!("{why}: a {} value", kind(value))));
    if want != Want::Text && format.is_some() {
        return mismatch("a Format on a site that is not text");
    }
    match want {
        Want::Number => match number_of(value) {
            Some(n) if n.is_finite() => Ok(Bound::Number(n)),
            Some(_) => Err(fault(Code::BindTypeMismatch, "a number site requires a finite number")),
            None => mismatch("a number site"),
        },
        Want::Bool => match value {
            StateValue::Bool(b) => Ok(Bound::Bool(*b)),
            _ => mismatch("a bool site"),
        },
        Want::Series => match value {
            StateValue::List(items) => match items.iter().map(number_of).collect::<Option<Vec<f64>>>() {
                Some(series) => Ok(Bound::Series(series)),
                None => Err(fault(Code::BindTypeMismatch, "a series holds a member that is not a number")),
            },
            _ => mismatch("a series site"),
        },
        Want::Color => match value {
            StateValue::Text(s) => parse_hex_color(s)
                .map(Bound::Color)
                .ok_or_else(|| fault(Code::BindTypeMismatch, "a color site requires #RRGGBB or #RRGGBBAA hex")),
            StateValue::List(items) => parse_rgba_list(items)
                .map(Bound::Color)
                .ok_or_else(|| fault(Code::BindTypeMismatch, "a color site requires 4 byte channels [r, g, b, a]")),
            StateValue::Record(members) => parse_rgba_record(members)
                .map(Bound::Color)
                .ok_or_else(|| fault(Code::BindTypeMismatch, "a color site requires 4 byte channels {r, g, b, a}")),
            _ => mismatch("a color site"),
        },
        Want::Text => {
            let text = match (value, format) {
                (StateValue::Text(text), None) => Ok(text.clone()),
                (StateValue::Text(text), Some(Format::Affix(affix))) => Ok(format::affix(text, affix)),
                (StateValue::Text(text), Some(Format::Timestamp)) => format::stamp(text),
                (StateValue::Int(_) | StateValue::Float(_), Some(Format::Number(spec))) => {
                    Ok(format::number(number_of(value).unwrap(), spec))
                }
                (StateValue::Int(_) | StateValue::Float(_), Some(Format::Duration)) => {
                    format::duration(number_of(value).unwrap())
                }
                (StateValue::Int(_) | StateValue::Float(_), Some(Format::Timestamp)) => {
                    format::timestamp(number_of(value).unwrap())
                }
                _ => Err("the value does not fit the text site and its Format"),
            };
            text.map(Bound::Text).map_err(|why| fault(Code::BindTypeMismatch, format!("{why}: a {} value", kind(value))))
        }
    }
}

/// The Text at `path` of an item, for an option's value or label.
pub(super) fn item_text(value: &StateValue, path: &MemberPath) -> Result<String, BindError> {
    match walk(value, path)? {
        Some(StateValue::Text(text)) => Ok(text.clone()),
        Some(other) => Err(fault(Code::BindTypeMismatch, format!("an option member is a {}", kind(other)))),
        None => Err(fault(Code::BindTypeMismatch, "an option member is nil")),
    }
}

/// The sites of one node, in Field order.
fn sites(node: &Node) -> Vec<(Field, Site<'_>)> {
    let mut found = Vec::new();
    let Some(common) = common(node) else { return found };
    found.push((Field::Visible, Site::Bool(&common.visible)));
    found.push((Field::Opacity, Site::Opacity(&common.opacity)));
    if let Some(label) = &common.a11y_label {
        found.push((Field::A11yLabel, Site::Text(label)));
    }
    if let Some(tip) = &common.tooltip {
        found.push((Field::Tooltip, Site::Text(tip)));
    }
    if let Some(tr) = &common.translate {
        found.push((Field::TranslateX, Site::Number(&tr.x)));
        found.push((Field::TranslateY, Site::Number(&tr.y)));
    }
    if let Some(z) = &common.z_order {
        found.push((Field::ZOrder, Site::Number(z)));
    }
    if let Some(drag) = &common.drag {
        found.push((Field::DragPayload, Site::Text(&drag.payload)));
    }
    if let Some(sel) = &common.selected {
        found.push((Field::NodeSelected, Site::Bool(sel)));
    }
    match node {
        Node::Text(n) => {
            if let Some(spans) = n.spans.as_ref().filter(|s| !s.is_empty()) {
                for (idx, sp) in spans.iter().enumerate() {
                    found.push((Field::SpanText(idx), Site::Text(&sp.text)));
                }
            } else {
                found.push((Field::Content, Site::Text(&n.content)));
            }
        }
        Node::Image(n) => {
            found.push((Field::Alt, Site::Text(&n.alt)));
            found.push((Field::Asset, Site::Asset(n)));
        }
        Node::Button(n) => {
            found.push((Field::Enabled, Site::Bool(&n.enabled)));
            if let Some(active) = &n.active {
                found.push((Field::Active, Site::Bool(active)));
            }
            if let Some(arg) = &n.arg {
                found.push((Field::ButtonArg, Site::Text(arg)));
            }
        }
        Node::Toggle(n) => {
            found.push((Field::Checked, Site::Bool(&n.checked)));
            if let Some(enabled) = &n.enabled {
                found.push((Field::Enabled, Site::Bool(enabled)));
            }
        }
        Node::Slider(n) => {
            found.push((Field::Value, Site::Number(&n.value)));
            if let Some(enabled) = &n.enabled {
                found.push((Field::Enabled, Site::Bool(enabled)));
            }
        }
        Node::TextInput(n) => {
            found.push((Field::Placeholder, Site::Text(&n.placeholder)));
            found.push((Field::Initial, Site::Text(&n.initial)));
            if let Some(enabled) = &n.enabled {
                found.push((Field::Enabled, Site::Bool(enabled)));
            }
        }
        Node::Select(n) => {
            found.push((Field::Options, Site::Options(&n.options)));
            found.push((Field::Selected, Site::Bind(&n.value, Want::Text)));
            if let Some(enabled) = &n.enabled {
                found.push((Field::Enabled, Site::Bool(enabled)));
            }
        }
        Node::Plot(n) => found.push((Field::Series, Site::Bind(&n.series, Want::Series))),
        _ => {}
    }
    found
}

fn push_val_f64_bind<'n>(v: &'n ValFiniteF64, needs_layout: bool, out: &mut Vec<(Want, &'n Bind, bool)>) {
    if let ValFiniteF64::Bind(b) = v {
        out.push((Want::Number, b, needs_layout));
    }
}

fn push_dim_bind<'n>(d: &'n DimensionVal, needs_layout: bool, out: &mut Vec<(Want, &'n Bind, bool)>) {
    match d {
        DimensionVal::Px(p) => push_val_f64_bind(&p.value, needs_layout, out),
        DimensionVal::Percent(p) => push_val_f64_bind(&p.value, needs_layout, out),
        DimensionVal::Fr(f) => push_val_f64_bind(&f.value, needs_layout, out),
        DimensionVal::Auto | DimensionVal::Content => {}
    }
}

fn push_color_bind<'n>(c: &'n ColorVal, out: &mut Vec<(Want, &'n Bind, bool)>) {
    if let ColorVal::Bind(b) = c {
        out.push((Want::Color, b, false));
    }
}

fn push_fill_bind<'n>(fill: &'n FillPaint, out: &mut Vec<(Want, &'n Bind, bool)>) {
    match fill {
        FillPaint::Solid(s) => push_color_bind(&s.color, out),
        FillPaint::Gradient(g) => {
            for stop in &g.stops {
                push_color_bind(&stop.color, out);
            }
        }
    }
}

fn push_radii_bind<'n>(r: &'n CornerRadii, out: &mut Vec<(Want, &'n Bind, bool)>) {
    push_val_f64_bind(&r.tl, false, out);
    push_val_f64_bind(&r.tr, false, out);
    push_val_f64_bind(&r.br, false, out);
    push_val_f64_bind(&r.bl, false, out);
}

fn push_shadow_bind<'n>(s: &'n DropShadow, out: &mut Vec<(Want, &'n Bind, bool)>) {
    push_val_f64_bind(&s.offset_x, false, out);
    push_val_f64_bind(&s.offset_y, false, out);
    push_val_f64_bind(&s.blur_px, false, out);
    push_color_bind(&s.color, out);
}

/// Every reactive `Bind` in style/paint/dimension/path positions on `node`, deduplicated per `(Want, Bind)`
/// while preserving `needs_layout = true` if any occurrence affects layout.
fn reactive_binds(node: &Node) -> Vec<(Want, &Bind, bool)> {
    let mut raw = Vec::new();
    match node {
        Node::Text(t) => {
            if let Some(spans) = &t.spans {
                for sp in spans {
                    if let Some(color) = &sp.color {
                        push_color_bind(color, &mut raw);
                    }
                }
            }
        }
        Node::Box(b) => {
            push_dim_bind(&b.style.gap.width, true, &mut raw);
            push_dim_bind(&b.style.gap.height, true, &mut raw);
            push_dim_bind(&b.style.padding.top, true, &mut raw);
            push_dim_bind(&b.style.padding.right, true, &mut raw);
            push_dim_bind(&b.style.padding.bottom, true, &mut raw);
            push_dim_bind(&b.style.padding.left, true, &mut raw);
            push_dim_bind(&b.style.margin.top, true, &mut raw);
            push_dim_bind(&b.style.margin.right, true, &mut raw);
            push_dim_bind(&b.style.margin.bottom, true, &mut raw);
            push_dim_bind(&b.style.margin.left, true, &mut raw);
            push_dim_bind(&b.style.size.width, true, &mut raw);
            push_dim_bind(&b.style.size.height, true, &mut raw);
            push_dim_bind(&b.style.min_size.width, true, &mut raw);
            push_dim_bind(&b.style.min_size.height, true, &mut raw);
            push_dim_bind(&b.style.max_size.width, true, &mut raw);
            push_dim_bind(&b.style.max_size.height, true, &mut raw);
            if let Some(d) = &b.style.inset.top {
                push_dim_bind(d, true, &mut raw);
            }
            if let Some(d) = &b.style.inset.right {
                push_dim_bind(d, true, &mut raw);
            }
            if let Some(d) = &b.style.inset.bottom {
                push_dim_bind(d, true, &mut raw);
            }
            if let Some(d) = &b.style.inset.left {
                push_dim_bind(d, true, &mut raw);
            }
            push_dim_bind(&b.style.basis, true, &mut raw);
            for d in &b.style.grid_columns {
                push_dim_bind(d, true, &mut raw);
            }
            for d in &b.style.grid_rows {
                push_dim_bind(d, true, &mut raw);
            }
            push_dim_bind(&b.style.grid_auto_rows, true, &mut raw);
            push_dim_bind(&b.style.grid_auto_fill_min, true, &mut raw);

            if let Some(bg) = &b.paint.background {
                push_fill_bind(bg, &mut raw);
            }
            if let Some(border) = &b.paint.border {
                push_fill_bind(&border.fill, &mut raw);
                push_val_f64_bind(&border.width, true, &mut raw);
            }
            push_radii_bind(&b.paint.radii, &mut raw);
            if let Some(shadow) = &b.paint.shadow {
                push_shadow_bind(shadow, &mut raw);
            }
        }
        Node::Plot(p) => {
            if let Some(w) = &p.width {
                push_dim_bind(w, true, &mut raw);
            }
            if let Some(h) = &p.height {
                push_dim_bind(h, true, &mut raw);
            }
            if let Some(sp) = &p.stroke_paint {
                push_fill_bind(sp, &mut raw);
            }
            if let Some(fp) = &p.fill_paint {
                push_fill_bind(fp, &mut raw);
            }
            if let Some(sw) = &p.stroke_width {
                push_val_f64_bind(sw, false, &mut raw);
            }
            if let Some(glow) = &p.glow {
                push_shadow_bind(glow, &mut raw);
            }
            if let Some(gc) = &p.guide_color {
                push_color_bind(gc, &mut raw);
            }
            if let Some(extra) = &p.extra_series {
                for es in extra {
                    raw.push((Want::Series, &es.series, false));
                    if let Some(sp) = &es.stroke_paint {
                        push_fill_bind(sp, &mut raw);
                    }
                    if let Some(fp) = &es.fill_paint {
                        push_fill_bind(fp, &mut raw);
                    }
                    if let Some(sw) = &es.stroke_width {
                        push_val_f64_bind(sw, false, &mut raw);
                    }
                }
            }
        }
        Node::Path(p) => {
            for op in &p.ops {
                match op {
                    PathOp::RoundedRect(rr) => push_radii_bind(&rr.radii, &mut raw),
                    PathOp::Arc(a) => {
                        push_val_f64_bind(&a.end_rad, false, &mut raw);
                        if let Some(sw) = &a.stroke_width {
                            push_val_f64_bind(sw, false, &mut raw);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(fill) = &p.fill {
                push_fill_bind(fill, &mut raw);
            }
            if let Some(sp) = &p.stroke_paint {
                push_fill_bind(sp, &mut raw);
            }
            if let Some(shadow) = &p.shadow {
                push_shadow_bind(shadow, &mut raw);
            }
        }
        _ => {}
    }
    let mut dedup: Vec<(Want, &Bind, bool)> = Vec::new();
    let mut seen: HashMap<(Want, BindKey), usize> = HashMap::new();
    for (want, bind, nl) in raw {
        let key = (want, BindKey(bind.clone()));
        if let Some(&idx) = seen.get(&key) {
            dedup[idx].2 |= nl;
        } else {
            seen.insert(key, dedup.len());
            dedup.push((want, bind, nl));
        }
    }
    dedup
}

pub(crate) fn common(node: &Node) -> Option<&NodeCommon> {
    Some(match node {
        Node::Box(n) => &n.common,
        Node::Text(n) => &n.common,
        Node::Image(n) => &n.common,
        Node::Button(n) => &n.common,
        Node::Toggle(n) => &n.common,
        Node::Slider(n) => &n.common,
        Node::TextInput(n) => &n.common,
        Node::Select(n) => &n.common,
        Node::Repeat(n) => &n.common,
        Node::Overlay(n) => &n.common,
        Node::Plot(n) => &n.common,
        Node::Embed(n) => &n.common,
        Node::Use(n) => &n.common,
        Node::Path(n) => &n.common,
        Node::Slot(_) => return None,
    })
}

/// The children a walk visits: a Repeat's template is instantiated, never visited as itself.
pub(super) fn children(node: &Node) -> &[Node] {
    match node {
        Node::Box(n) => &n.children,
        Node::Button(n) => &n.content,
        Node::Overlay(n) => &n.children,
        _ => &[],
    }
}

/// Optional rich tooltip subtree attached to `Box`, `Image`, `Button`, or `Path`.
pub(crate) fn tooltip_node(node: &Node) -> Option<&Node> {
    match node {
        Node::Box(n) => n.tooltip_node.as_deref(),
        Node::Image(n) => n.tooltip_node.as_deref(),
        Node::Button(n) => n.tooltip_node.as_deref(),
        Node::Path(n) => n.tooltip_node.as_deref(),
        _ => None,
    }
}

pub(super) struct Walker<'a> {
    pub(super) port: &'a dyn StatePort,
    pub(super) provider: &'a str,
    pub(super) limits: &'a Limits,
    /// Every id of the bound tree outside the units being walked, and the ones walked so far.
    pub(super) taken: HashSet<String>,
    /// Instance nodes still allowed.
    pub(super) budget: usize,
    only: Option<&'a HashSet<Unit>>,
    pub(super) part: Part,
    done: Vec<(Unit, Part)>,
}

impl<'a> Walker<'a> {
    pub(super) fn new(
        port: &'a dyn StatePort,
        provider: &'a str,
        limits: &'a Limits,
        taken: HashSet<String>,
        budget: usize,
        only: Option<&'a HashSet<Unit>>,
    ) -> Self {
        Self { port, provider, limits, taken, budget, only, part: Part::default(), done: Vec::new() }
    }

    /// Walk the resolved root, binding every unit `only` selects (all when `None`).
    pub(super) fn run(mut self, root: &Node) -> Vec<(Unit, Part)> {
        self.top(root, false);
        self.done
    }

    fn selects(&self, unit: &Unit) -> bool {
        self.only.is_none_or(|only| only.contains(unit))
    }

    fn end(&mut self, unit: Unit) {
        let part = std::mem::take(&mut self.part);
        self.done.push((unit, part));
    }

    fn top(&mut self, node: &Node, in_tooltip: bool) {
        grow(|| {
            let Some(id) = common(node).map(|common| common.id.clone()) else { return };
            for (field, site) in sites(node) {
                let unit = (id.clone(), UnitKey::Field(field));
                if self.selects(&unit) {
                    let value = self.eval(site, None);
                    self.part.values.push(((id.clone(), field), value, SiteFlags { needs_layout: !in_tooltip && field.needs_layout(), in_tooltip }));
                    if field == Field::Visible
                        && let Node::Text(text_node) = node
                    {
                        self.part.text_overrides.push((id.clone(), convert_text_overrides(text_node)));
                    }
                    self.end(unit);
                }
            }
            for (want, bind, needs_layout) in reactive_binds(node) {
                let bind_key = BindKey(bind.clone());
                let unit = (id.clone(), UnitKey::Reactive(want, bind_key.clone()));
                if self.selects(&unit) {
                    let value = self.bind(bind, want, None);
                    self.part.reactive.push(((id.clone(), want, bind_key), value, SiteFlags { needs_layout: !in_tooltip && needs_layout, in_tooltip }));
                    self.end(unit);
                }
            }
            if let Node::Repeat(repeat) = node {
                let unit = (id, UnitKey::Repeat);
                if self.selects(&unit) {
                    self.repeat(repeat, None, in_tooltip);
                    self.end(unit);
                }
            } else {
                children(node).iter().for_each(|child| self.top(child, in_tooltip));
                if let Some(tip) = tooltip_node(node) {
                    self.top(tip, true);
                }
            }
        })
    }

    /// An instance's nodes: every site binds, with `item` as the Item.
    pub(super) fn instance(&mut self, node: &Node, item: &Item, in_tooltip: bool) {
        grow(|| {
            let Some(id) = common(node).map(|common| common.id.clone()) else { return };
            for (field, site) in sites(node) {
                let value = self.eval(site, Some(item));
                self.part.values.push(((id.clone(), field), value, SiteFlags { needs_layout: !in_tooltip && field.needs_layout(), in_tooltip }));
            }
            for (want, bind, needs_layout) in reactive_binds(node) {
                let value = self.bind(bind, want, Some(item));
                self.part.reactive.push(((id.clone(), want, BindKey(bind.clone())), value, SiteFlags { needs_layout: !in_tooltip && needs_layout, in_tooltip }));
            }
            if let Node::Text(text_node) = node {
                self.part.text_overrides.push((id.clone(), convert_text_overrides(text_node)));
            }
            if let Node::Repeat(repeat) = node {
                self.repeat(repeat, Some(item), in_tooltip);
            } else {
                children(node).iter().for_each(|child| self.instance(child, item, in_tooltip));
                if let Some(tip) = tooltip_node(node) {
                    self.instance(tip, item, true);
                }
            }
        })
    }

    fn eval(&mut self, site: Site<'_>, item: Option<&Item>) -> Bound {
        let unresolved = || Bound::Error(fault(Code::BindTypeMismatch, "a parameter that resolve left in the tree"));
        match site {
            Site::Bool(ValBool::Const(literal)) => Bound::Bool(literal.value),
            Site::Bool(ValBool::Bind(bind)) => self.bind(bind, Want::Bool, item),
            Site::Text(ValString::Const(literal)) => Bound::Text(literal.value.clone()),
            Site::Text(ValString::Bind(bind)) => self.bind(bind, Want::Text, item),
            Site::Number(ValFiniteF64::Const(literal)) => Bound::Number(literal.value.get()),
            Site::Number(ValFiniteF64::Bind(bind)) => self.bind(bind, Want::Number, item),
            Site::Opacity(ValOpacity::Const(literal)) => Bound::Number(literal.value.get()),
            Site::Opacity(ValOpacity::Bind(bind)) => self.bind(bind, Want::Number, item),
            Site::Bool(ValBool::Param(_))
            | Site::Text(ValString::Param(_))
            | Site::Number(ValFiniteF64::Param(_))
            | Site::Opacity(ValOpacity::Param(_)) => unresolved(),
            Site::Bind(bind, want) => self.bind(bind, want, item),
            Site::Options(OptionList::Literal(literal)) => Bound::Options(literal.options.clone()),
            Site::Options(OptionList::Bound(bound)) => self.options(bound, item),
            Site::Asset(image) => self.asset(image),
        }
    }

    /// Hand `then` what `source` holds: a fault, absence, or the value. Records the interest a
    /// Record source reads.
    pub(super) fn with_source<R>(
        &mut self,
        source: &StateSource,
        item: Option<&Item>,
        then: impl FnOnce(Result<Option<&StateValue>, BindError>) -> R,
    ) -> R {
        match source {
            StateSource::Item => match item {
                Some(Item::Value(value)) => then(Ok(Some(value))),
                Some(Item::Fault(error)) => then(Err(error.clone())),
                None => then(Err(fault(Code::BindTypeMismatch, "an Item source outside a Repeat"))),
            },
            StateSource::Record(reference) => {
                let provider = reference.provider.clone().unwrap_or_else(|| self.provider.to_string());
                let address = Address { provider, schema: reference.schema.clone(), key: reference.key.clone() };
                self.part.interests.insert(Interest::Record(address.clone()));
                match self.port.read(&address) {
                    Lookup::Present(Entry { record: Record::State { schema, value }, .. }) if schema == reference.schema => {
                        then(Ok(Some(&value)))
                    }
                    Lookup::Present(_) => then(Err(fault(
                        Code::BindSchemaMismatch,
                        format!("the record is not held under {}", reference.schema),
                    ))),
                    Lookup::Absent => then(Ok(None)),
                    Lookup::Refused(refusal) => then(Err(fault(Code::DecodeRefused, refusal.detail))),
                }
            }
        }
    }

    fn bind(&mut self, bind: &Bind, want: Want, item: Option<&Item>) -> Bound {
        self.with_source(&bind.source, item, |held| match held {
            Err(error) => Bound::Error(error),
            Ok(None) => Bound::Absent,
            Ok(Some(value)) => match walk(value, &bind.member) {
                Err(error) => Bound::Error(error),
                Ok(None) => Bound::Absent,
                Ok(Some(value)) => terminal(value, want, bind.format.as_ref(), bind.transform.as_ref())
                    .unwrap_or_else(Bound::Error),
            },
        })
    }

    /// The catalog entry an Image names: the catalog record is one more interest of the Image.
    fn asset(&mut self, image: &ImageNode) -> Bound {
        let Ok(catalog) = Segment::try_new(image.catalog.as_str()) else {
            return Bound::Error(fault(Code::AssetMissing, "catalog id is not one segment"));
        };
        let address = Address {
            provider: self.provider.to_string(),
            schema: AssetCatalog::SCHEMA_NAME.into(),
            key: asset_catalog_key(self.provider, &catalog),
        };
        self.part.interests.insert(Interest::Record(address.clone()));
        match self.port.read(&address) {
            Lookup::Present(Entry { record: Record::Catalog(held), .. }) => {
                match held.assets.into_iter().find(|entry| entry.id == image.asset) {
                    Some(entry) => Bound::Asset(entry),
                    None => Bound::Error(fault(Code::AssetMissing, format!("no asset {} in the catalog", image.asset))),
                }
            }
            Lookup::Present(_) => Bound::Error(fault(
                Code::BindSchemaMismatch,
                format!("the record is not held under {}", AssetCatalog::SCHEMA_NAME),
            )),
            Lookup::Absent => Bound::Absent,
            Lookup::Refused(refusal) => Bound::Error(fault(Code::DecodeRefused, refusal.detail)),
        }
    }

    fn options(&mut self, bound: &BoundOptions, item: Option<&Item>) -> Bound {
        let entries = match self.collection(&bound.collection, item) {
            Ok(entries) => entries,
            Err(error) => return Bound::Error(error),
        };
        let mut options = Vec::with_capacity(entries.len());
        for entry in entries {
            let value = match entry.item {
                Item::Value(value) => value,
                Item::Fault(error) => return Bound::Error(error),
            };
            match (item_text(&value, &bound.value_member), item_text(&value, &bound.label_member)) {
                (Ok(value), Ok(label)) => options.push(SelectOption { value, label }),
                (Err(error), _) | (_, Err(error)) => return Bound::Error(error),
            }
        }
        Bound::Options(options)
    }
}

fn convert_text_overrides(node: &TextNode) -> TextOverrides {
    let mut axes = Vec::with_capacity(node.axes.len());
    let mut features = Vec::with_capacity(node.features.len());
    let mut had_invalid = false;
    for axis in &node.axes {
        let raw = axis.value.get();
        let v = raw as f32;
        let v = if v == 0.0 { 0.0 } else { v };
        let scaled = (v as f64 * 16.0).round();
        if !raw.is_finite() || !v.is_finite() || scaled < (i32::MIN as f64) || scaled > (i32::MAX as f64) {
            had_invalid = true;
        } else {
            let tag: [u8; 4] = axis.tag.as_bytes().try_into().expect("FontTag is 4 bytes");
            axes.push(LayoutFontAxis { tag: LayoutFontTag(tag), value: v });
        }
    }
    for feat in &node.features {
        let start = feat.start.get() as u32;
        let end = feat.end.map_or(u32::MAX, |e| e.get() as u32);
        if start > end {
            had_invalid = true;
        } else {
            let tag: [u8; 4] = feat.tag.as_bytes().try_into().expect("FontTag is 4 bytes");
            features.push(LayoutFontFeature {
                tag: LayoutFontTag(tag),
                value: feat.value.get() as u32,
                start,
                end,
            });
        }
    }
    let palette = node.palette.map(|c| c.get() as u32);
    TextOverrides { axes, features, palette, had_invalid }
}
