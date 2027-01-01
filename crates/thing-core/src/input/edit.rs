//! Pure TextInput editor over grapheme clusters and UAX #29 word bounds.
//! No text copy lives here: `shown` reads `Drafts` over bound `Initial`, and `apply` mutates an
//! `Edit` row (selection and composition) while returning any replacement text for `Drafts`.

use thing_contract::{InputKind, InputValue, Node, TextInputNode, TextValue};
use unicode_segmentation::UnicodeSegmentation;

use super::caret;
use super::drafts::{Compose, Drafts, Edit, RunKind, Snapshot, current};
use crate::bind::{Bound, BoundTree, Field};
use crate::layout::{Measure, Rect, TextRequest};
use crate::render::{FocusView, Rendered};

/// Maximum UTF-8 bytes mirrored on each side of the active span in [`ImeWindow`].
pub const IME_WINDOW: usize = 256;

/// Windowed display text and cluster-aligned ranges for a platform IME connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImeWindow {
    pub text: String,
    pub start: u32,
    pub selection: (u32, u32),
    pub composition: Option<(u32, u32)>,
}

/// Platform IME state for the focused `TextInput` of one frame: caret rectangle in logical px
/// (or cells) and a bounded UTF-8 window around the caret, selection, and composition.
#[derive(Clone, Debug, PartialEq)]
pub struct ImeRequest {
    pub node: String,
    pub multiline: bool,
    pub caret: Rect,
    pub window: ImeWindow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dir {
    Backward,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    Cluster,
    Word,
    Document,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VisualMove {
    LineEdge(Dir),
    Lines(isize),
    Page(isize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Display {
    pub(crate) text: String,
    pub(crate) caret: usize,
    pub(crate) selection: Option<(usize, usize)>,
    pub(crate) composition: Option<(usize, usize)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op<'a> {
    Insert(&'a str),
    Backspace { word: bool },
    Delete { word: bool },
    Move { unit: Unit, dir: Dir, extend: bool },
    SelectAll,
}

/// The one reader of what a `TextInput` currently holds: its `Drafts` value over its bound `Initial`.
pub(crate) fn shown(tree: &BoundTree, drafts: Option<&Drafts>, node: &str) -> String {
    match current(tree, drafts, node, Field::Initial).as_deref() {
        Some(Bound::Text(text)) => text.clone(),
        _ => String::new(),
    }
}

pub(crate) fn max_length_of(input: &TextInputNode) -> Option<usize> {
    input.max_length.map(|c| c.get().max(0) as usize)
}

pub(crate) fn effective_multiline(input: &TextInputNode) -> bool {
    input.multiline && input.input_kind != InputKind::Password
}

/// Slice `s` to at most `max_chars` Unicode scalar values on a valid UTF-8 boundary.
pub(crate) fn truncate_chars(s: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct TextInputMeta {
    password: bool,
    read_only: bool,
    max_length: Option<usize>,
}

fn text_input_meta(tree: &BoundTree, node: &str) -> TextInputMeta {
    let key = node.to_string();
    match tree.index().get(&key).copied() {
        Some(Node::TextInput(ti)) => TextInputMeta {
            password: ti.input_kind == InputKind::Password,
            read_only: ti.read_only == Some(true),
            max_length: max_length_of(ti),
        },
        _ => TextInputMeta::default(),
    }
}

/// Unified `TextInput` reader clamping `shown` to `max_length` Unicode scalars without mutating `Drafts`.
pub(crate) fn shown_clamped(tree: &BoundTree, drafts: Option<&Drafts>, node: &str) -> String {
    let raw = shown(tree, drafts, node);
    match text_input_meta(tree, node).max_length {
        Some(limit) => truncate_chars(&raw, limit).to_string(),
        None => raw,
    }
}

/// Mask every Unicode scalar in `raw` uniformly to `'•'` (U+2022, 3 UTF-8 bytes).
pub(crate) fn mask_password(raw: &str) -> String {
    let mut out = String::with_capacity(raw.chars().count() * 3);
    for _ in raw.chars() {
        out.push('\u{2022}');
    }
    out
}

fn floor_char_boundary(text: &str, byte: usize) -> usize {
    let mut b = byte.min(text.len());
    while b > 0 && !text.is_char_boundary(b) {
        b -= 1;
    }
    b
}

/// Convert a UTF-8 byte offset in `raw` to the corresponding byte offset in `mask_password(raw)`.
pub(crate) fn raw_to_masked_byte(raw: &str, byte: usize) -> usize {
    let b = floor_char_boundary(raw, byte);
    raw[..b].chars().count() * 3
}

/// Convert a UTF-8 byte offset in `mask_password(raw)` back to a grapheme-aligned byte offset in `raw`.
pub(crate) fn masked_to_raw_byte(raw: &str, masked_byte: usize) -> usize {
    let char_idx = masked_byte / 3;
    let raw_byte = raw.char_indices().nth(char_idx).map_or(raw.len(), |(i, _)| i);
    clamp_boundary_usize(raw, raw_byte)
}

fn is_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Sanitize incoming committed text before insertion: single-line drops every line terminator,
/// multiline normalizes `\r\n` and `\r` to `\n`, and any input drops controls other than `\t` and `\n`.
pub(crate) fn sanitize(input: &str, multiline: bool) -> String {
    let mut out = String::with_capacity(input.len());
    if !multiline {
        for c in input.chars() {
            if !is_terminator(c) && (!c.is_control() || c == '\t') {
                out.push(c);
            }
        }
        return out;
    }
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else if c == '\n' || c == '\t' || !c.is_control() {
            out.push(c);
        }
    }
    out
}

fn floor_boundary(text: &str, offset: usize) -> usize {
    if offset >= text.len() {
        return text.len();
    }
    text.grapheme_indices(true).map(|(i, _)| i).take_while(|&i| i <= offset).last().unwrap_or(0)
}

/// Clamp a UTF-8 byte offset down to a valid extended grapheme cluster boundary of `text`.
pub(crate) fn clamp_boundary(text: &str, offset: u32) -> usize {
    floor_boundary(text, offset as usize)
}

/// Clamp a `usize` UTF-8 byte offset down to a valid extended grapheme cluster boundary of `text`.
pub(crate) fn clamp_boundary_usize(text: &str, offset: usize) -> usize {
    floor_boundary(text, offset)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectGranularity {
    Char,
    Word,
    Line,
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectRunClass {
    Word,
    Space,
    Punct,
    Newline,
}

fn classify_grapheme(g: &str) -> SelectRunClass {
    if g == "\n" || g == "\r" || g == "\r\n" {
        SelectRunClass::Newline
    } else if g.chars().any(is_word_char) {
        SelectRunClass::Word
    } else if g.chars().all(char::is_whitespace) {
        SelectRunClass::Space
    } else {
        SelectRunClass::Punct
    }
}

/// Word/run boundary enclosing `byte` for double-click selection.
/// Treats `c.is_alphanumeric() || c == '_'` as word characters, selects contiguous whitespace or
/// punctuation runs when clicked inside them, and selects the preceding run at `byte == text.len()`
/// or line breaks. Always returns valid UTF-8 grapheme boundaries `(start, end)` with
/// `start <= end <= text.len()`.
pub(crate) fn word_bounds_at(text: &str, byte: usize) -> (usize, usize) {
    if text.is_empty() {
        return (0, 0);
    }
    let b = floor_boundary(text, byte);
    let clusters: Vec<(usize, usize, SelectRunClass)> = text
        .grapheme_indices(true)
        .map(|(start, g)| (start, start + g.len(), classify_grapheme(g)))
        .collect();
    if clusters.is_empty() {
        return (0, 0);
    }
    let last = clusters.len() - 1;
    let target_idx = if b >= text.len() {
        if clusters[last].2 == SelectRunClass::Newline {
            if last > 0 && clusters[last - 1].2 != SelectRunClass::Newline {
                last - 1
            } else {
                return (text.len(), text.len());
            }
        } else {
            last
        }
    } else {
        let idx = clusters
            .iter()
            .position(|&(s, e, _)| b >= s && b < e)
            .unwrap_or(last);
        if clusters[idx].2 == SelectRunClass::Newline {
            if idx > 0 && clusters[idx - 1].2 != SelectRunClass::Newline {
                idx - 1
            } else {
                let pos = clusters[idx].0;
                return (pos, pos);
            }
        } else {
            idx
        }
    };
    let cls = clusters[target_idx].2;
    if cls == SelectRunClass::Newline {
        let pos = clusters[target_idx].1;
        return (pos, pos);
    }
    let mut start_idx = target_idx;
    while start_idx > 0 && clusters[start_idx - 1].2 == cls {
        start_idx -= 1;
    }
    let mut end_idx = target_idx;
    while end_idx + 1 < clusters.len() && clusters[end_idx + 1].2 == cls {
        end_idx += 1;
    }
    (clusters[start_idx].0, clusters[end_idx].1)
}

/// Line boundary enclosing `byte` for triple-click selection.
/// Returns `(0, text.len())` when `!multiline`, or the enclosing `'\n'`-delimited logical line
/// when `multiline`.
pub(crate) fn line_bounds_at(text: &str, byte: usize, multiline: bool) -> (usize, usize) {
    if !multiline {
        return (0, text.len());
    }
    let b = floor_boundary(text, byte);
    let start = text[..b].rfind('\n').map_or(0, |i| i + 1);
    let end = text[b..].find('\n').map_or(text.len(), |i| b + i);
    (clamp_boundary_usize(text, start), clamp_boundary_usize(text, end))
}

/// Compute `(anchor, caret)` when drag-extending from initial anchor bounds `(anchor_start, anchor_end)`.
pub(crate) fn extend_bounds_for_drag(
    granularity: SelectGranularity,
    anchor_start: usize,
    anchor_end: usize,
    cur: usize,
    cur_bounds: (usize, usize),
) -> (usize, usize) {
    match granularity {
        SelectGranularity::Char => (anchor_start, cur),
        SelectGranularity::Word | SelectGranularity::Line => {
            if cur < anchor_start {
                (anchor_end, cur_bounds.0)
            } else if cur >= anchor_end {
                (anchor_start, cur_bounds.1)
            } else {
                (anchor_start, anchor_end)
            }
        }
    }
}

fn prev_cluster(text: &str, pos: usize) -> usize {
    text.grapheme_indices(true).take_while(|&(i, _)| i < pos).last().map_or(0, |(i, _)| i)
}

fn next_cluster(text: &str, pos: usize) -> usize {
    text.grapheme_indices(true).find(|&(i, _)| i > pos).map_or(text.len(), |(i, _)| i)
}

fn is_word_segment(segment: &str) -> bool {
    segment.chars().any(char::is_alphanumeric)
}

fn word_runs(text: &str) -> Vec<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut active: Option<(usize, usize)> = None;
    for (start, segment) in text.split_word_bound_indices() {
        let end = start + segment.len();
        if is_word_segment(segment) {
            match &mut active {
                Some((_, run_end)) => *run_end = end,
                None => active = Some((start, end)),
            }
        } else if let Some(run) = active.take() {
            runs.push(run);
        }
    }
    if let Some(run) = active {
        runs.push(run);
    }
    runs
}

fn ceil_boundary(text: &str, offset: usize) -> usize {
    text.grapheme_indices(true).map(|(i, _)| i).find(|&i| i >= offset).unwrap_or(text.len())
}

fn prev_word(text: &str, pos: usize) -> usize {
    word_runs(text)
        .into_iter()
        .map(|(start, _)| clamp_boundary(text, start as u32))
        .filter(|&start| start < pos)
        .next_back()
        .unwrap_or(0)
}

fn next_word(text: &str, pos: usize) -> usize {
    word_runs(text)
        .into_iter()
        .map(|(_, end)| ceil_boundary(text, end))
        .find(|&end| end > pos)
        .unwrap_or(text.len())
}

fn move_target(text: &str, pos: usize, unit: Unit, dir: Dir, password: bool) -> usize {
    match (unit, dir) {
        (Unit::Cluster, Dir::Backward) => prev_cluster(text, pos),
        (Unit::Cluster, Dir::Forward) => next_cluster(text, pos),
        (Unit::Word, Dir::Backward) => if password { 0 } else { prev_word(text, pos) },
        (Unit::Word, Dir::Forward) => if password { text.len() } else { next_word(text, pos) },
        (Unit::Document, Dir::Backward) => 0,
        (Unit::Document, Dir::Forward) => text.len(),
    }
}

fn delete_range(text: &str, start: usize, end: usize) -> String {
    let mut out = String::with_capacity(text.len() - (end - start));
    out.push_str(&text[..start]);
    out.push_str(&text[end..]);
    out
}

/// Apply one editing operation against `text`, updating `edit` in place.
/// Returns `Some(new_text)` only when the committed text changed.
#[cfg(test)]
pub(crate) fn apply(text: &str, edit: &mut Edit, op: Op<'_>) -> Option<String> {
    apply_with_limit(text, edit, op, None, false)
}

pub(crate) fn apply_with_limit(
    text: &str,
    edit: &mut Edit,
    op: Op<'_>,
    max_length: Option<usize>,
    password: bool,
) -> Option<String> {
    edit.goal_x = None;
    let anchor = clamp_boundary(text, edit.anchor);
    let focus = clamp_boundary(text, edit.focus);
    let (sel_start, sel_end) = (anchor.min(focus), anchor.max(focus));
    let has_selection = sel_start != sel_end;

    match op {
        Op::Insert(ins) => {
            edit.compose = None;
            let ins = if let Some(max_chars) = max_length {
                let kept = text[..sel_start].chars().count() + text[sel_end..].chars().count();
                truncate_chars(ins, max_chars.saturating_sub(kept))
            } else {
                ins
            };
            if ins.is_empty() && !has_selection {
                edit.anchor = sel_start as u32;
                edit.focus = sel_start as u32;
                return None;
            }
            let mut out = String::with_capacity(text.len() - (sel_end - sel_start) + ins.len());
            out.push_str(&text[..sel_start]);
            out.push_str(ins);
            out.push_str(&text[sel_end..]);
            let caret = (sel_start + ins.len()) as u32;
            edit.anchor = caret;
            edit.focus = caret;
            Some(out)
        }
        Op::Backspace { word } => {
            if has_selection {
                let out = delete_range(text, sel_start, sel_end);
                edit.anchor = sel_start as u32;
                edit.focus = sel_start as u32;
                return Some(out);
            }
            if focus == 0 {
                edit.anchor = 0;
                edit.focus = 0;
                return None;
            }
            let del_start = if word {
                if password { 0 } else { prev_word(text, focus) }
            } else {
                prev_cluster(text, focus)
            };
            if del_start == focus {
                edit.anchor = focus as u32;
                edit.focus = focus as u32;
                return None;
            }
            let out = delete_range(text, del_start, focus);
            edit.anchor = del_start as u32;
            edit.focus = del_start as u32;
            Some(out)
        }
        Op::Delete { word } => {
            if has_selection {
                let out = delete_range(text, sel_start, sel_end);
                edit.anchor = sel_start as u32;
                edit.focus = sel_start as u32;
                return Some(out);
            }
            if focus >= text.len() {
                let end = text.len() as u32;
                edit.anchor = end;
                edit.focus = end;
                return None;
            }
            let del_end = if word {
                if password { text.len() } else { next_word(text, focus) }
            } else {
                next_cluster(text, focus)
            };
            if del_end == focus {
                edit.anchor = focus as u32;
                edit.focus = focus as u32;
                return None;
            }
            let out = delete_range(text, focus, del_end);
            edit.anchor = focus as u32;
            edit.focus = focus as u32;
            Some(out)
        }
        Op::Move { unit, dir, extend } => {
            if extend {
                let next = move_target(text, focus, unit, dir, password);
                edit.anchor = anchor as u32;
                edit.focus = next as u32;
            } else if unit == Unit::Cluster && has_selection {
                let edge = match dir {
                    Dir::Backward => sel_start,
                    Dir::Forward => sel_end,
                };
                edit.anchor = edge as u32;
                edit.focus = edge as u32;
            } else {
                let next = move_target(text, focus, unit, dir, password);
                edit.anchor = next as u32;
                edit.focus = next as u32;
            }
            None
        }
        Op::SelectAll => {
            edit.anchor = 0;
            edit.focus = text.len() as u32;
            None
        }
    }
}

fn draft_string(drafts: &Drafts, surface: &str, node: &str) -> Option<String> {
    match drafts.get(surface, node) {
        Some(InputValue::Text(t)) => Some(t.value.clone()),
        Some(InputValue::Number(n)) => Some(n.value.get().to_string()),
        _ => None,
    }
}

pub(crate) fn apply_on_node(tree: &BoundTree, drafts: &mut Drafts, node: &str, op: Op<'_>) -> bool {
    let meta = text_input_meta(tree, node);
    if meta.read_only && !matches!(op, Op::Move { .. } | Op::SelectAll) {
        return false;
    }
    let surface = tree.resolved().document().record_key();
    let text = shown_clamped(tree, Some(drafts), node);
    let mut edit = drafts.edit(&surface, node).cloned().unwrap_or_else(|| Edit::at_end(&text));
    let prior_anchor = clamp_boundary(&text, edit.anchor) as u32;
    let prior_focus = clamp_boundary(&text, edit.focus) as u32;
    let has_selection = prior_anchor != prior_focus;
    let was_composing = edit.compose.is_some();
    let run_kind = match &op {
        Op::Insert(ins) if !has_selection && !was_composing && ins.graphemes(true).count() == 1 => Some(RunKind::Insert),
        Op::Backspace { word: false } if !has_selection => Some(RunKind::Backspace),
        Op::Delete { word: false } if !has_selection => Some(RunKind::Delete),
        _ => None,
    };
    let is_break = matches!(op, Op::Move { .. } | Op::SelectAll);
    let mut changed = false;
    if let Some(next) = apply_with_limit(&text, &mut edit, op, meta.max_length, meta.password) {
        let coalesces = matches!((run_kind, edit.history.run), (Some(a), Some(b)) if a == b);
        if !coalesces {
            edit.history.push_undo(Snapshot {
                value: draft_string(drafts, &surface, node),
                anchor: prior_anchor,
                focus: prior_focus,
            });
        }
        edit.history.redo.clear();
        edit.history.run = run_kind;
        drafts.set(&surface, node, InputValue::Text(TextValue { value: next }));
        changed = true;
    } else if is_break {
        edit.history.break_run();
    }
    drafts.set_edit(&surface, node, Some(edit));
    changed
}

pub(crate) fn break_run(tree: &BoundTree, drafts: &mut Drafts, node: &str) {
    let surface = tree.resolved().document().record_key();
    if let Some(edit) = drafts.edit_mut(&surface, node) {
        edit.history.break_run();
    }
}

pub(crate) fn copy(tree: &BoundTree, drafts: &Drafts, node: &str) -> Option<String> {
    if text_input_meta(tree, node).password {
        return None;
    }
    let text = shown_clamped(tree, Some(drafts), node);
    let surface = tree.resolved().document().record_key();
    let edit = drafts.edit(&surface, node)?;
    let anchor = clamp_boundary(&text, edit.anchor);
    let focus = clamp_boundary(&text, edit.focus);
    let (sel_start, sel_end) = (anchor.min(focus), anchor.max(focus));
    (sel_start != sel_end).then(|| text[sel_start..sel_end].to_string())
}

pub(crate) fn cut(tree: &BoundTree, drafts: &mut Drafts, node: &str) -> Option<String> {
    let meta = text_input_meta(tree, node);
    if meta.password || meta.read_only {
        return None;
    }
    let surface = tree.resolved().document().record_key();
    let text = shown_clamped(tree, Some(drafts), node);
    let mut edit = drafts.edit(&surface, node)?.clone();
    let anchor = clamp_boundary(&text, edit.anchor);
    let focus = clamp_boundary(&text, edit.focus);
    let (sel_start, sel_end) = (anchor.min(focus), anchor.max(focus));
    if sel_start == sel_end {
        return None;
    }
    let copied = text[sel_start..sel_end].to_string();
    let prior_value = draft_string(drafts, &surface, node);
    let next = apply_with_limit(&text, &mut edit, Op::Delete { word: false }, meta.max_length, false)?;
    edit.compose = None;
    edit.history.push_undo(Snapshot {
        value: prior_value,
        anchor: anchor as u32,
        focus: focus as u32,
    });
    edit.history.redo.clear();
    edit.history.run = None;
    drafts.set(&surface, node, InputValue::Text(TextValue { value: next }));
    drafts.set_edit(&surface, node, Some(edit));
    Some(copied)
}

fn step_history(tree: &BoundTree, drafts: &mut Drafts, node: &str, redo: bool) -> bool {
    if text_input_meta(tree, node).read_only {
        return false;
    }
    let surface = tree.resolved().document().record_key();
    let Some(mut edit) = drafts.edit(&surface, node).cloned() else { return false };
    let snap = if redo { edit.history.redo.pop_back() } else { edit.history.undo.pop_back() };
    let Some(snap) = snap else { return false };
    let cur_text = shown_clamped(tree, Some(drafts), node);
    let cur_snap = Snapshot {
        value: draft_string(drafts, &surface, node),
        anchor: clamp_boundary(&cur_text, edit.anchor) as u32,
        focus: clamp_boundary(&cur_text, edit.focus) as u32,
    };
    if redo {
        edit.history.push_undo(cur_snap);
    } else {
        edit.history.push_redo(cur_snap);
    }
    drafts.restore(&surface, node, snap.value.map(|value| InputValue::Text(TextValue { value })));
    let next_text = shown_clamped(tree, Some(drafts), node);
    edit.anchor = clamp_boundary(&next_text, snap.anchor) as u32;
    edit.focus = clamp_boundary(&next_text, snap.focus) as u32;
    edit.compose = None;
    edit.goal_x = None;
    edit.history.break_run();
    drafts.set_edit(&surface, node, Some(edit));
    next_text != cur_text
}

pub(crate) fn undo(tree: &BoundTree, drafts: &mut Drafts, node: &str) -> bool {
    step_history(tree, drafts, node, false)
}

pub(crate) fn redo(tree: &BoundTree, drafts: &mut Drafts, node: &str) -> bool {
    step_history(tree, drafts, node, true)
}

pub(crate) fn insert_text(tree: &BoundTree, drafts: &mut Drafts, node: &str, multiline: bool, raw: &str) -> bool {
    let meta = text_input_meta(tree, node);
    if meta.read_only {
        return false;
    }
    let clean = sanitize(raw, multiline && !meta.password);
    apply_on_node(tree, drafts, node, Op::Insert(&clean))
}

pub(crate) fn compose(tree: &BoundTree, drafts: &mut Drafts, node: &str, raw: &str, cursor: Option<(u32, u32)>) {
    let meta = text_input_meta(tree, node);
    let surface = tree.resolved().document().record_key();
    if meta.password || meta.read_only || raw.is_empty() {
        drafts.end_compose(&surface, node);
        if let Some(edit) = drafts.edit_mut(&surface, node) {
            edit.goal_x = None;
        }
        return;
    }
    let text = shown_clamped(tree, Some(drafts), node);
    let mut edit = drafts.edit(&surface, node).cloned().unwrap_or_else(|| Edit::at_end(&text));
    let cursor = cursor.map(|(a, b)| (clamp_boundary(raw, a) as u32, clamp_boundary(raw, b) as u32));
    edit.compose = Some(Compose { text: raw.to_string(), cursor });
    edit.goal_x = None;
    edit.history.break_run();
    drafts.set_edit(&surface, node, Some(edit));
}

/// The single display builder for `TextInput`: reads `shown_clamped`, masks `Password` fields to
/// `'•'` bullets, splices active `Edit.compose` at `sel_start`, and maps `Edit` offsets into
/// display byte offsets so selection and composition spans never collide.
pub(crate) fn display_for(tree: &BoundTree, drafts: Option<&Drafts>, node: &str, password: bool) -> Display {
    let text = shown_clamped(tree, drafts, node);
    let surface = tree.resolved().document().record_key();
    let edit = drafts.and_then(|d| d.edit(&surface, node)).cloned().unwrap_or_else(|| Edit::at_end(&text));
    let anchor = clamp_boundary(&text, edit.anchor);
    let focus = clamp_boundary(&text, edit.focus);
    let (sel_start, sel_end) = (anchor.min(focus), anchor.max(focus));
    if password {
        let masked = mask_password(&text);
        let caret = raw_to_masked_byte(&text, focus);
        let selection = (sel_start != sel_end)
            .then(|| (raw_to_masked_byte(&text, sel_start), raw_to_masked_byte(&text, sel_end)));
        return Display { text: masked, caret, selection, composition: None };
    }
    match &edit.compose {
        Some(c) if !c.text.is_empty() => {
            let splice = sel_start;
            let preedit_len = c.text.len();
            let mut out = String::with_capacity(text.len() + preedit_len);
            out.push_str(&text[..splice]);
            out.push_str(&c.text);
            out.push_str(&text[splice..]);
            let composition = Some((splice, splice + preedit_len));
            let selection = (sel_start != sel_end).then_some((sel_start + preedit_len, sel_end + preedit_len));
            let caret = c.cursor.map_or(splice + preedit_len, |(_, b)| splice + clamp_boundary(&c.text, b));
            Display { text: out, caret, selection, composition }
        }
        _ => {
            let selection = (sel_start != sel_end).then_some((sel_start, sel_end));
            Display { text, caret: focus, selection, composition: None }
        }
    }
}

#[cfg(test)]
pub(crate) fn display(tree: &BoundTree, drafts: Option<&Drafts>, node: &str) -> Display {
    display_for(tree, drafts, node, text_input_meta(tree, node).password)
}

pub(crate) fn view(tree: &BoundTree, drafts: Option<&Drafts>, node: &str) -> (f32, f32) {
    let surface = tree.resolved().document().record_key();
    drafts.and_then(|d| d.edit(&surface, node)).map_or((0.0, 0.0), |e| e.view)
}

/// The single `TextRequest` builder for `TextInput` rendering, reveal, and visual key moves.
pub(crate) fn request<'a>(node: &'a str, multiline: bool, disp: &'a Display) -> TextRequest<'a> {
    TextRequest {
        node,
        text: &disp.text,
        style_token: "thing.text",
        wrap: multiline,
        max_lines: if multiline { None } else { Some(1) },
        ellipsis: false,
        geometry: true,
        axes: &[],
        features: &[],
        spans: &[],
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn move_visual(
    tree: &BoundTree,
    rendered: &Rendered,
    drafts: &mut Drafts,
    node: &str,
    multiline: bool,
    mv: VisualMove,
    extend: bool,
    measure: &mut dyn Measure,
) {
    let Some(content) = rendered.placed.iter().find(|p| p.id == node).and_then(|p| p.content) else {
        return;
    };
    let meta = text_input_meta(tree, node);
    let eff_multiline = multiline && !meta.password;
    let surface = tree.resolved().document().record_key();
    let text = shown_clamped(tree, Some(drafts), node);
    let mut edit = drafts.edit(&surface, node).cloned().unwrap_or_else(|| Edit::at_end(&text));
    let anchor = clamp_boundary(&text, edit.anchor);
    let focus = clamp_boundary(&text, edit.focus);
    let disp = display_for(tree, Some(drafts), node, meta.password);
    let req = request(node, eff_multiline, &disp);
    let layout = measure.text(&req, content.w);
    let disp_focus = if meta.password { raw_to_masked_byte(&text, focus) } else { focus };
    let disp_next = match mv {
        VisualMove::LineEdge(dir) => {
            edit.goal_x = None;
            caret::line_edge(&layout.lines, disp_focus, dir)
        }
        VisualMove::Lines(delta) => {
            let gx = edit.goal_x.unwrap_or_else(|| caret::caret_box(&layout.lines, disp_focus, 0.0).map_or(0.0, |r| r.x));
            edit.goal_x = Some(gx);
            caret::step_line(&layout.lines, disp_focus, delta, gx)
        }
        VisualMove::Page(sign) => {
            let gx = edit.goal_x.unwrap_or_else(|| caret::caret_box(&layout.lines, disp_focus, 0.0).map_or(0.0, |r| r.x));
            edit.goal_x = Some(gx);
            let line_h = layout.lines.first().map_or(1.0, |l| l.height);
            let step = if line_h > 0.0 { (content.h / line_h).floor().max(1.0) as isize } else { 1 };
            caret::step_line(&layout.lines, disp_focus, step * sign, gx)
        }
    };
    let next_focus = if meta.password { masked_to_raw_byte(&text, disp_next) } else { disp_next };
    let next = clamp_boundary(&text, next_focus as u32) as u32;
    if extend {
        edit.anchor = anchor as u32;
        edit.focus = next;
    } else {
        edit.anchor = next;
        edit.focus = next;
    }
    edit.history.break_run();
    drafts.set_edit(&surface, node, Some(edit));
}

#[allow(clippy::too_many_arguments)]
fn byte_at(
    tree: &BoundTree,
    rendered: &Rendered,
    drafts: &Drafts,
    node: &str,
    multiline: bool,
    password: bool,
    at: (f32, f32),
    view: (f32, f32),
    measure: &mut dyn Measure,
) -> Option<usize> {
    let placed = rendered.placed.iter().find(|p| p.id == node)?;
    let content = placed.content?;
    let local_at = placed.screen_to_local?.transform_point(at);
    if !local_at.0.is_finite() || !local_at.1.is_finite() {
        return None;
    }
    let text = shown_clamped(tree, Some(drafts), node);
    let disp = display_for(tree, Some(drafts), node, password);
    let req = request(node, multiline && !password, &disp);
    let layout = measure.text(&req, content.w);
    let local = (local_at.0 - content.x + view.0, local_at.1 - content.y + view.1);
    let disp_byte = caret::offset_at(&layout.lines, local);
    let raw_byte = if password {
        masked_to_raw_byte(&text, disp_byte)
    } else {
        clamp_boundary(&text, disp_byte as u32)
    };
    Some(raw_byte)
}

/// Place the caret on pointer press at `at`, extending from the existing anchor when `extend` is
/// true, or selecting by `granularity` (Word/Line) for multi-clicks. Returns the anchor bounds
/// `(anchor_start, anchor_end)` and effective granularity for subsequent drag-extension.
#[allow(clippy::too_many_arguments)]
pub(crate) fn place_at(
    tree: &BoundTree,
    rendered: &Rendered,
    drafts: &mut Drafts,
    node: &str,
    multiline: bool,
    at: (f32, f32),
    extend: bool,
    granularity: SelectGranularity,
    measure: &mut dyn Measure,
) -> Option<(u32, u32, SelectGranularity)> {
    let meta = text_input_meta(tree, node);
    let eff_multiline = multiline && !meta.password;
    let surface = tree.resolved().document().record_key();
    drafts.end_compose(&surface, node);
    let text = shown_clamped(tree, Some(drafts), node);
    let old_edit = drafts.edit(&surface, node).cloned();
    let view = old_edit.as_ref().map_or((0.0, 0.0), |e| e.view);
    let byte = byte_at(tree, rendered, drafts, node, eff_multiline, meta.password, at, view, measure)?;
    let (anchor, focus, anchor_start, anchor_end, eff_granularity) = match granularity {
        SelectGranularity::Char => {
            let a = if extend {
                old_edit.as_ref().map_or(text.len(), |e| clamp_boundary(&text, e.anchor))
            } else {
                byte
            };
            (a, byte, a, a, SelectGranularity::Char)
        }
        SelectGranularity::Word => {
            if meta.password {
                (0, text.len(), 0, text.len(), SelectGranularity::Line)
            } else {
                let (s, e) = word_bounds_at(&text, byte);
                (s, e, s, e, SelectGranularity::Word)
            }
        }
        SelectGranularity::Line => {
            let (s, e) = line_bounds_at(&text, byte, eff_multiline);
            (s, e, s, e, SelectGranularity::Line)
        }
    };
    let mut edit = old_edit.unwrap_or_else(|| Edit::at_end(&text));
    edit.anchor = anchor as u32;
    edit.focus = focus as u32;
    edit.compose = None;
    edit.view = view;
    edit.goal_x = None;
    edit.history.break_run();
    drafts.set_edit(&surface, node, Some(edit));
    Some((anchor_start as u32, anchor_end as u32, eff_granularity))
}

/// Extend selection on pointer drag from `anchor_bounds` to `at` preserving `granularity`,
/// ending any composition and clearing `goal_x`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn drag_to(
    tree: &BoundTree,
    rendered: &Rendered,
    drafts: &mut Drafts,
    node: &str,
    multiline: bool,
    granularity: SelectGranularity,
    anchor_bounds: (u32, u32),
    at: (f32, f32),
    measure: &mut dyn Measure,
) {
    let meta = text_input_meta(tree, node);
    let eff_multiline = multiline && !meta.password;
    let surface = tree.resolved().document().record_key();
    drafts.end_compose(&surface, node);
    let text = shown_clamped(tree, Some(drafts), node);
    let mut edit = drafts.edit(&surface, node).cloned().unwrap_or_else(|| Edit::at_end(&text));
    let view = edit.view;
    let Some(byte) = byte_at(tree, rendered, drafts, node, eff_multiline, meta.password, at, view, measure) else {
        return;
    };
    let a0 = clamp_boundary(&text, anchor_bounds.0);
    let a1 = clamp_boundary(&text, anchor_bounds.1);
    let (anchor_start, anchor_end) = (a0.min(a1), a0.max(a1));
    let cur_bounds = match granularity {
        SelectGranularity::Char => (byte, byte),
        SelectGranularity::Word => {
            if meta.password {
                (0, text.len())
            } else {
                word_bounds_at(&text, byte)
            }
        }
        SelectGranularity::Line => line_bounds_at(&text, byte, eff_multiline),
    };
    let (anchor, focus) = extend_bounds_for_drag(granularity, anchor_start, anchor_end, byte, cur_bounds);
    edit.anchor = anchor as u32;
    edit.focus = focus as u32;
    edit.compose = None;
    edit.goal_x = None;
    edit.history.break_run();
    drafts.set_edit(&surface, node, Some(edit));
}

/// Window `disp.text` to at most `IME_WINDOW` bytes on each side of the active span (caret,
/// selection, composition), snapped inward to extended grapheme cluster boundaries.
pub(crate) fn ime_window(disp: &Display) -> ImeWindow {
    let mut span_lo = disp.caret;
    let mut span_hi = disp.caret;
    if let Some((a, b)) = disp.selection {
        span_lo = span_lo.min(a);
        span_hi = span_hi.max(b);
    }
    if let Some((a, b)) = disp.composition {
        span_lo = span_lo.min(a);
        span_hi = span_hi.max(b);
    }
    let start = ceil_boundary(&disp.text, span_lo.saturating_sub(IME_WINDOW)).min(span_lo);
    let end = floor_boundary(&disp.text, span_hi.saturating_add(IME_WINDOW).min(disp.text.len())).max(span_hi);
    let selection = match disp.selection {
        Some((a, b)) => ((a - start) as u32, (b - start) as u32),
        None => ((disp.caret - start) as u32, (disp.caret - start) as u32),
    };
    let composition = disp.composition.map(|(a, b)| ((a - start) as u32, (b - start) as u32));
    ImeWindow {
        text: disp.text[start..end].to_string(),
        start: start as u32,
        selection,
        composition,
    }
}

fn rects_overlap(a: Rect, b: Rect) -> bool {
    let x0 = a.x.max(b.x);
    let x1 = (a.x + a.w).min(b.x + b.w);
    let y0 = a.y.max(b.y);
    let y1 = (a.y + a.h).min(b.y + b.h);
    x1 > x0 && y1 > y0
}

/// Reconcile `Edit.view` across laid `TextInput`s after rendering: reveal the focused caret (if
/// any) and clamp every non-zero `Edit.view` to `[0, max_view]` so shrunk text or widened
/// viewports never leave stale scroll offsets on focused or unfocused inputs.
/// Also builds `ImeRequest` for the focused `TextInput` when `focus.window` is true and the caret
/// overlaps `placed.visible`, reusing the same `TextLayout` pass. Returns `(changed, ime)`.
pub(crate) fn reconcile_views(
    tree: &BoundTree,
    rendered: &Rendered,
    drafts: &mut Drafts,
    focus: Option<FocusView<'_>>,
    scale: f32,
    measure: &mut dyn Measure,
) -> (bool, Option<ImeRequest>) {
    let surface = tree.resolved().document().record_key();
    let index = tree.index();
    let caret_w = caret::caret_width(scale);
    let mut changed = false;
    let mut ime = None;
    for placed in &rendered.placed {
        let Some(content) = placed.content else { continue };
        let is_focused = focus.is_some_and(|f| f.node == &placed.id);
        let existing = drafts.edit(&surface, &placed.id);
        if !is_focused && existing.is_none_or(|e| e.view == (0.0, 0.0)) {
            continue;
        }
        let Some(Node::TextInput(ti)) = index.get(&placed.id).copied() else {
            continue;
        };
        let is_password = ti.input_kind == InputKind::Password;
        let is_read_only = ti.read_only == Some(true);
        let is_enabled = super::hit::is_enabled(tree, &placed.id);
        let eff_multiline = effective_multiline(ti);
        let disp = display_for(tree, Some(drafts), &placed.id, is_password);
        let req = request(&placed.id, eff_multiline, &disp);
        let layout = measure.text(&req, content.w);
        let max = caret::max_view(&layout.lines, (content.w, content.h), caret_w);
        let mut edit = existing
            .cloned()
            .unwrap_or_else(|| Edit::at_end(&shown_clamped(tree, Some(drafts), &placed.id)));
        let cbox = if is_focused && is_enabled {
            caret::caret_box(&layout.lines, disp.caret, caret_w)
        } else {
            None
        };
        let target = match cbox {
            Some(cbox) => caret::reveal(edit.view, cbox, (content.w, content.h)),
            None => edit.view,
        };
        let next = (
            target.0.clamp(0.0, max.0),
            if eff_multiline { target.1.clamp(0.0, max.1) } else { 0.0 },
        );
        if next != edit.view {
            edit.view = next;
            drafts.set_edit(&surface, &placed.id, Some(edit));
            changed = true;
        }
        if is_focused
            && is_enabled
            && !is_password
            && !is_read_only
            && focus.is_some_and(|f| f.window)
            && !rendered.hidden_by_host.contains(&placed.id)
            && let Some(cbox) = cbox
            && let Some(visible) = placed.visible
        {
            let local_caret = Rect {
                x: content.x + cbox.x - next.0,
                y: content.y + cbox.y - next.1,
                w: cbox.w,
                h: cbox.h,
            };
            if rects_overlap(local_caret, visible) {
                let caret = crate::render::transform_rect_aabb(local_caret, placed.local_to_screen)
                    .unwrap_or(local_caret);
                ime = Some(ImeRequest {
                    node: placed.id.clone(),
                    multiline: eff_multiline,
                    caret,
                    window: ime_window(&disp),
                });
            }
        }
    }
    (changed, ime)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use thing_contract::{InputValue, TextValue};

    use super::*;

    use crate::input::drafts::{HISTORY_LIMIT, History};

    fn edit_at(anchor: u32, focus: u32) -> Edit {
        Edit { anchor, focus, compose: None, view: (0.0, 0.0), goal_x: None, history: History::default() }
    }

    #[test]
    fn clusters_zwj_cjk_combining_and_edges() {
        // ZWJ family emoji + CJK wide + combining acute accent
        let zwj = "👨\u{200d}👩\u{200d}👧";
        let cjk = "漢";
        let comb = "e\u{0301}";
        let mut text = format!("{zwj}{cjk}{comb}");
        let mut edit = Edit::at_end(&text);

        // Move backward across all three clusters
        apply(&text, &mut edit, Op::Move { unit: Unit::Cluster, dir: Dir::Backward, extend: false });
        assert_eq!(edit.focus as usize, zwj.len() + cjk.len());
        apply(&text, &mut edit, Op::Move { unit: Unit::Cluster, dir: Dir::Backward, extend: false });
        assert_eq!(edit.focus as usize, zwj.len());
        apply(&text, &mut edit, Op::Move { unit: Unit::Cluster, dir: Dir::Backward, extend: false });
        assert_eq!(edit.focus, 0);

        // Backspace at 0 does nothing; Delete at end does nothing
        assert_eq!(apply(&text, &mut edit, Op::Backspace { word: false }), None);
        assert_eq!(edit, edit_at(0, 0));

        // Delete removes exact first ZWJ cluster
        text = apply(&text, &mut edit, Op::Delete { word: false }).unwrap();
        assert_eq!(text, format!("{cjk}{comb}"));
        assert_eq!(edit, edit_at(0, 0));

        // Move right past CJK and combining mark, then Delete at end does nothing
        apply(&text, &mut edit, Op::Move { unit: Unit::Cluster, dir: Dir::Forward, extend: false });
        assert_eq!(edit.focus as usize, cjk.len());
        apply(&text, &mut edit, Op::Move { unit: Unit::Cluster, dir: Dir::Forward, extend: false });
        assert_eq!(edit.focus as usize, text.len());
        assert_eq!(apply(&text, &mut edit, Op::Delete { word: false }), None);

        // Backspace removes exact combining mark cluster
        text = apply(&text, &mut edit, Op::Backspace { word: false }).unwrap();
        assert_eq!(text, cjk);
        assert_eq!(edit.focus as usize, cjk.len());

        // Backspace removes CJK cluster
        text = apply(&text, &mut edit, Op::Backspace { word: false }).unwrap();
        assert_eq!(text, "");
        assert_eq!(edit, edit_at(0, 0));
    }

    #[test]
    fn selection_collapse_and_replace() {
        let text = "abcd";
        // Forward selection 1..3 ("bc"), Left collapses to 1, Right collapses to 3
        let mut e_left = edit_at(1, 3);
        assert_eq!(apply(text, &mut e_left, Op::Move { unit: Unit::Cluster, dir: Dir::Backward, extend: false }), None);
        assert_eq!(e_left, edit_at(1, 1));

        let mut e_right = edit_at(1, 3);
        assert_eq!(apply(text, &mut e_right, Op::Move { unit: Unit::Cluster, dir: Dir::Forward, extend: false }), None);
        assert_eq!(e_right, edit_at(3, 3));

        // Backward selection 3..1 ("bc"), Left collapses to 1, Right collapses to 3
        let mut e_back_left = edit_at(3, 1);
        apply(text, &mut e_back_left, Op::Move { unit: Unit::Cluster, dir: Dir::Backward, extend: false });
        assert_eq!(e_back_left, edit_at(1, 1));

        let mut e_back_right = edit_at(3, 1);
        apply(text, &mut e_back_right, Op::Move { unit: Unit::Cluster, dir: Dir::Forward, extend: false });
        assert_eq!(e_back_right, edit_at(3, 3));

        // Shift+Left/Right extends selection from anchor
        let mut e_ext = edit_at(2, 2);
        apply(text, &mut e_ext, Op::Move { unit: Unit::Cluster, dir: Dir::Backward, extend: true });
        assert_eq!(e_ext, edit_at(2, 1));
        apply(text, &mut e_ext, Op::Move { unit: Unit::Cluster, dir: Dir::Forward, extend: true });
        assert_eq!(e_ext, edit_at(2, 2));
        apply(text, &mut e_ext, Op::Move { unit: Unit::Cluster, dir: Dir::Forward, extend: true });
        assert_eq!(e_ext, edit_at(2, 3));

        // Backspace/Delete with selection removes only the selection
        let mut e_del = e_ext.clone();
        assert_eq!(apply(text, &mut e_del, Op::Backspace { word: false }).as_deref(), Some("abd"));
        assert_eq!(e_del, edit_at(2, 2));

        let mut e_del2 = edit_at(3, 1);
        assert_eq!(apply(text, &mut e_del2, Op::Delete { word: false }).as_deref(), Some("ad"));
        assert_eq!(e_del2, edit_at(1, 1));

        // SelectAll + Insert replaces whole text; empty Insert deletes selection or is a no-op
        let mut e_empty_noop = edit_at(1, 1);
        assert_eq!(apply(text, &mut e_empty_noop, Op::Insert("")), None);
        assert_eq!(e_empty_noop, edit_at(1, 1));

        let mut e_empty_sel = edit_at(1, 3);
        assert_eq!(apply(text, &mut e_empty_sel, Op::Insert("")).as_deref(), Some("ad"));
        assert_eq!(e_empty_sel, edit_at(1, 1));

        let mut e_all = edit_at(1, 1);
        apply(text, &mut e_all, Op::SelectAll);
        assert_eq!(e_all, edit_at(0, 4));
        assert_eq!(apply(text, &mut e_all, Op::Insert("xy")).as_deref(), Some("xy"));
        assert_eq!(e_all, edit_at(2, 2));
    }

    #[test]
    fn word_moves_and_deletes_skip_punctuation_and_spaces() {
        let text = "  hello, world!  ";
        let mut edit = edit_at(0, 0);

        // Forward skips leading spaces to end of "hello" (7), then ", " to end of "world" (14), then end (17)
        apply(text, &mut edit, Op::Move { unit: Unit::Word, dir: Dir::Forward, extend: false });
        assert_eq!(edit, edit_at(7, 7));
        apply(text, &mut edit, Op::Move { unit: Unit::Word, dir: Dir::Forward, extend: false });
        assert_eq!(edit, edit_at(14, 14));
        apply(text, &mut edit, Op::Move { unit: Unit::Word, dir: Dir::Forward, extend: false });
        assert_eq!(edit, edit_at(17, 17));

        // Backward skips trailing "!  " to start of "world" (9), then ", " to start of "hello" (2), then 0
        apply(text, &mut edit, Op::Move { unit: Unit::Word, dir: Dir::Backward, extend: false });
        assert_eq!(edit, edit_at(9, 9));
        apply(text, &mut edit, Op::Move { unit: Unit::Word, dir: Dir::Backward, extend: false });
        assert_eq!(edit, edit_at(2, 2));
        apply(text, &mut edit, Op::Move { unit: Unit::Word, dir: Dir::Backward, extend: false });
        assert_eq!(edit, edit_at(0, 0));

        // Word backspace & word delete
        let mut e_bs = edit_at(14, 14);
        assert_eq!(apply(text, &mut e_bs, Op::Backspace { word: true }).as_deref(), Some("  hello, !  "));
        assert_eq!(e_bs, edit_at(9, 9));

        let mut e_del = edit_at(7, 7);
        assert_eq!(apply(text, &mut e_del, Op::Delete { word: true }).as_deref(), Some("  hello!  "));
        assert_eq!(e_del, edit_at(7, 7));
    }

    #[test]
    fn document_edges() {
        let text = "one\ntwo\nthree";
        let mut edit = edit_at(5, 5); // inside "two"
        apply(text, &mut edit, Op::Move { unit: Unit::Document, dir: Dir::Forward, extend: true });
        assert_eq!(edit, edit_at(5, 13));
        apply(text, &mut edit, Op::Move { unit: Unit::Document, dir: Dir::Backward, extend: false });
        assert_eq!(edit, edit_at(0, 0));
    }

    #[test]
    fn display_splices_compose_and_separates_selection() {
        use crate::bind::Binder;
        use crate::port::{Address, Change, Interest, Ledger, Lookup, Prefix, StatePort, SubscriptionId};
        use crate::resolve::{Limits, resolve};
        use thing_contract::{
            BoxNode, CommandDecl, CommandIdRef, CommandRef, InputKind, Node, NodeCommon,
            Role, SurfaceDocument, TextInputNode, ValString, ValStringConst,
        };
        use thing_testkit::build::{lit_bool, lit_opacity, plain_paint, seg, style, ver};

        struct EmptyPort;
        impl StatePort for EmptyPort {
            fn read(&self, _: &Address) -> Lookup { Lookup::Absent }
            fn list(&self, _: &Prefix) -> Vec<Lookup> { Vec::new() }
            fn subscribe(&mut self, _: Interest) -> SubscriptionId { SubscriptionId(0) }
            fn unsubscribe(&mut self, _: SubscriptionId) {}
            fn drain(&mut self) -> Vec<Change> { Vec::new() }
        }

        let nid = "field".to_string();
        let common_of = |id: String| NodeCommon {
            id,
            visible: lit_bool(true),
            opacity: lit_opacity(1.0),
            a11y_label: None,
            tooltip: None,
            hit_mode: thing_contract::HitMode::Auto,
            cursor: thing_contract::CursorIcon::Default,
            states: None,
            translate: None,
            z_order: None,
            drag: None,
            selected: None,
            style_class: None,
        };
        let doc = SurfaceDocument {
            provider_id: "p.disp".into(),
            label: seg("s"),
            version: ver(1),
            title: "t".into(),
            root: Node::Box(BoxNode {
                common: common_of("root".into()),
                style: style(),
                paint: plain_paint(),
                role: Role::Group,
                children: vec![Node::TextInput(TextInputNode {
                    common: common_of(nid.clone()),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: ValString::Const(ValStringConst { value: String::new() }),
                    initial: ValString::Const(ValStringConst { value: "abcd".into() }),
                    submit: CommandRef::Id(CommandIdRef { id: "go".into() }),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                })],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            commands: vec![CommandDecl {
                id: "go".into(),
                payload_schema: "gamecult.thing3.test.go.v1".into(),
                captures: vec![],
                confirm: None,
            }],
            shortcuts: vec![],
            styles: None,
        };
        let mut port = EmptyPort;
        let resolved = resolve(&doc, &port, &Limits::default()).tree.unwrap();
        let mut binder = Binder::new(Limits::default());
        binder.bind(resolved, &mut port, &mut Ledger::new());
        let tree = binder.tree(&doc.record_key()).unwrap();
        let surface = tree.resolved().document().record_key();

        let mut drafts = Drafts::new();
        // Default Edit at end
        let d0 = display(&tree, Some(&drafts), &nid);
        assert_eq!(d0, Display { text: "abcd".into(), caret: 4, selection: None, composition: None });

        // Collapsed caret at 2 with compose "か" and cursor None -> caret at end of preedit (5)
        drafts.set_edit(&surface, &nid, Some(edit_at(2, 2)));
        compose(&tree, &mut drafts, &nid, "か", None);
        let d1 = display(&tree, Some(&drafts), &nid);
        assert_eq!(d1, Display { text: "abかcd".into(), caret: 5, selection: None, composition: Some((2, 5)) });

        // Collapsed caret at 2 with cursor inside preedit
        compose(&tree, &mut drafts, &nid, "漢", Some((0, 0)));
        let d2 = display(&tree, Some(&drafts), &nid);
        assert_eq!(d2, Display { text: "ab漢cd".into(), caret: 2, selection: None, composition: Some((2, 5)) });

        // Non-empty selection "bc" (1..3) with compose "漢" -> composition (1,4), selection (4,6), no collision
        drafts.set_edit(&surface, &nid, Some(edit_at(1, 3)));
        compose(&tree, &mut drafts, &nid, "漢", Some((3, 3)));
        let d3 = display(&tree, Some(&drafts), &nid);
        assert_eq!(
            d3,
            Display { text: "a漢bcd".into(), caret: 4, selection: Some((4, 6)), composition: Some((1, 4)) }
        );

        // Empty compose stored on Edit emits no composition span
        let mut empty_comp = edit_at(1, 3);
        empty_comp.compose = Some(Compose { text: String::new(), cursor: None });
        drafts.set_edit(&surface, &nid, Some(empty_comp));
        let d4 = display(&tree, Some(&drafts), &nid);
        assert_eq!(d4, Display { text: "abcd".into(), caret: 3, selection: Some((1, 3)), composition: None });
    }

    #[test]
    fn sanitization_rules() {
        assert_eq!(sanitize("a\nb\rc\r\nd\u{b}e\u{c}f\u{85}g\u{2028}h\u{2029}i", false), "abcdefghi");
        assert_eq!(sanitize("a\t\x00\x1b\x7fb", false), "a\tb");
        assert_eq!(sanitize("a\r\nb\rc\nd\t\x00\x1b\x7fe", true), "a\nb\nc\nd\te");
    }

    #[test]
    fn clamping_mid_cluster_and_past_end_never_panics() {
        let zwj = "👨\u{200d}👩\u{200d}👧";
        let comb = "e\u{0301}";
        let text = format!("a{zwj}{comb}z");
        assert_eq!(clamp_boundary(&text, 5), 1);
        assert_eq!(clamp_boundary(&text, 1 + zwj.len() as u32 + 1), 1 + zwj.len());
        // Test every possible byte offset from 0 up to text.len() + 20, plus u32::MAX
        for a in (0..=(text.len() as u32 + 20)).chain(std::iter::once(u32::MAX)) {
            let clamped = clamp_boundary(&text, a);
            assert!(text.is_char_boundary(clamped));
            assert!(text.grapheme_indices(true).any(|(i, _)| i == clamped) || clamped == text.len());
            for b in [0, 2, 5, 10, text.len() as u32 + 5, u32::MAX] {
                let mut edit = edit_at(a, b);
                let _ = apply(&text, &mut edit, Op::Move { unit: Unit::Cluster, dir: Dir::Backward, extend: false });
                let mut edit2 = edit_at(a, b);
                let _ = apply(&text, &mut edit2, Op::Backspace { word: false });
                let mut edit3 = edit_at(a, b);
                let _ = apply(&text, &mut edit3, Op::Delete { word: false });
                let mut edit4 = edit_at(a, b);
                let _ = apply(&text, &mut edit4, Op::Insert("x"));
            }
        }
    }

    #[test]
    fn drafts_rows_keep_len_is_empty_and_preserve_edit_on_clear_held() {
        let mut drafts = Drafts::new();
        let node = "field".to_string();
        let other = "other".to_string();
        let val = InputValue::Text(TextValue { value: "hello".into() });

        // Edit-only row keeps len == 0 and is_empty == true
        drafts.set_edit("s", &node, Some(Edit::at_end("hello")));
        assert_eq!(drafts.len(), 0);
        assert!(drafts.is_empty());
        assert_eq!(drafts.get("s", &node), None);
        assert!(drafts.edit("s", &node).is_some());

        // set preserves edit; len == 1
        drafts.set("s", &node, val.clone());
        assert_eq!(drafts.len(), 1);
        assert!(!drafts.is_empty());
        assert_eq!(drafts.edit("s", &node), Some(&Edit::at_end("hello")));

        // clear_held drops value while keeping edit; len drops back to 0
        drafts.clear_held("s", &[(node.clone(), val)]);
        assert_eq!(drafts.len(), 0);
        assert!(drafts.is_empty());
        assert_eq!(drafts.get("s", &node), None);
        assert_eq!(drafts.edit("s", &node), Some(&Edit::at_end("hello")));

        // set_edit(None) removes an empty row completely
        drafts.set_edit("s", &node, None);
        assert_eq!(drafts.edit("s", &node), None);

        // retain drops whole rows including edit-only rows
        drafts.set_edit("s", &node, Some(Edit::at_end("x")));
        drafts.set("s", &other, InputValue::Text(TextValue { value: "keep".into() }));
        let live: HashSet<String> = [other.clone()].into_iter().collect();
        drafts.retain("s", &live);
        assert_eq!(drafts.edit("s", &node), None);
        assert_eq!(drafts.len(), 1);
    }

    #[test]
    fn word_moves_and_deletes_prepend_format_and_bounds() {
        let prepend_dot = "a\u{0600}.";
        // "a" [0..1], "\u{0600}." [1..4]
        assert_eq!(next_word(prepend_dot, 0), 4);
        assert_eq!(next_word(prepend_dot, 1), 4);
        assert_eq!(next_word(prepend_dot, 4), 4);
        assert_eq!(prev_word(prepend_dot, 4), 0);
        assert_eq!(prev_word(prepend_dot, 1), 0);
        assert_eq!(prev_word(prepend_dot, 0), 0);

        let mut e_del = edit_at(1, 1);
        assert_eq!(apply(prepend_dot, &mut e_del, Op::Delete { word: true }).as_deref(), Some("a"));
        assert_eq!(e_del, edit_at(1, 1));

        let mut e_end_del = edit_at(4, 4);
        assert_eq!(apply(prepend_dot, &mut e_end_del, Op::Delete { word: true }), None);

        let mut e_bs = edit_at(4, 4);
        assert_eq!(apply(prepend_dot, &mut e_bs, Op::Backspace { word: true }).as_deref(), Some(""));
        assert_eq!(e_bs, edit_at(0, 0));

        // Symmetric Prepend+Format word-start check: "!\u{0600}a" -> [0..1 "!", 1..4 "\u{0600}a"]
        let prepend_start = "!\u{0600}a";
        assert_eq!(prev_word(prepend_start, 4), 1);
        assert_eq!(prev_word(prepend_start, 1), 0);
        assert_eq!(next_word(prepend_start, 0), 4);
        assert_eq!(next_word(prepend_start, 1), 4);

        let samples = [
            "a\u{0600}.",
            "a\u{0600} ",
            "a\u{06dd}.",
            "!\u{0600}a",
            "foo \u{0600}a",
            "a\u{0600}. b",
            "👨\u{200d}👩\u{200d}👧a",
            "🇺🇸🇨🇦",
            "e\u{0301}a\u{0600}.b",
        ];
        for text in samples {
            let mut bounds: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).collect();
            bounds.push(text.len());
            let bound_set: HashSet<usize> = bounds.iter().copied().collect();
            for &pos in &bounds {
                let nw = next_word(text, pos);
                let pw = prev_word(text, pos);
                assert!(bound_set.contains(&nw), "next_word({text:?}, {pos}) = {nw} not a grapheme boundary");
                assert!(bound_set.contains(&pw), "prev_word({text:?}, {pos}) = {pw} not a grapheme boundary");
                if pos < text.len() {
                    assert!(nw > pos, "next_word({text:?}, {pos}) stalled at {nw}");
                    let mut ed = edit_at(pos as u32, pos as u32);
                    let out = apply(text, &mut ed, Op::Delete { word: true });
                    assert_ne!(out.as_deref(), Some(text), "word delete at {pos} returned unchanged text");
                    assert!(out.is_some());
                } else {
                    assert_eq!(nw, text.len());
                }
                if pos > 0 {
                    assert!(pw < pos, "prev_word({text:?}, {pos}) stalled at {pw}");
                    let mut ed = edit_at(pos as u32, pos as u32);
                    let out = apply(text, &mut ed, Op::Backspace { word: true });
                    assert_ne!(out.as_deref(), Some(text), "word backspace at {pos} returned unchanged text");
                    assert!(out.is_some());
                } else {
                    assert_eq!(pw, 0);
                }
            }
        }
    }

    fn bound_single_input(initial: &str) -> (BoundTree, String, String) {
        use crate::bind::Binder;
        use crate::port::{Address, Change, Interest, Ledger, Lookup, Prefix, StatePort, SubscriptionId};
        use crate::resolve::{Limits, resolve};
        use thing_contract::{
            BoxNode, CommandDecl, CommandIdRef, CommandRef, InputKind, Node, NodeCommon,
            Role, SurfaceDocument, TextInputNode, ValString, ValStringConst,
        };
        use thing_testkit::build::{lit_bool, lit_opacity, plain_paint, seg, style, ver};

        struct EmptyPort;
        impl StatePort for EmptyPort {
            fn read(&self, _: &Address) -> Lookup { Lookup::Absent }
            fn list(&self, _: &Prefix) -> Vec<Lookup> { Vec::new() }
            fn subscribe(&mut self, _: Interest) -> SubscriptionId { SubscriptionId(0) }
            fn unsubscribe(&mut self, _: SubscriptionId) {}
            fn drain(&mut self) -> Vec<Change> { Vec::new() }
        }

        let nid = "field".to_string();
        let common_of = |id: String| NodeCommon {
            id,
            visible: lit_bool(true),
            opacity: lit_opacity(1.0),
            a11y_label: None,
            tooltip: None,
            hit_mode: thing_contract::HitMode::Auto,
            cursor: thing_contract::CursorIcon::Default,
            states: None,
            translate: None,
            z_order: None,
            drag: None,
            selected: None,
            style_class: None,
        };
        let doc = SurfaceDocument {
            provider_id: "p.hist".into(),
            label: seg("s"),
            version: ver(1),
            title: "t".into(),
            root: Node::Box(BoxNode {
                common: common_of("root".into()),
                style: style(),
                paint: plain_paint(),
                role: Role::Group,
                children: vec![Node::TextInput(TextInputNode {
                    common: common_of(nid.clone()),
                    multiline: false,
                    input_kind: InputKind::Text,
                    placeholder: ValString::Const(ValStringConst { value: String::new() }),
                    initial: ValString::Const(ValStringConst { value: initial.into() }),
                    submit: CommandRef::Id(CommandIdRef { id: "go".into() }),
                    on_change: None,
                    enabled: None,
                    read_only: None,
                    max_length: None,
                })],
                on_pointer: None,
                on_wheel: None,
                tooltip_node: None,
            }),
            commands: vec![CommandDecl {
                id: "go".into(),
                payload_schema: "gamecult.thing3.test.go.v1".into(),
                captures: vec![],
                confirm: None,
            }],
            shortcuts: vec![],
            styles: None,
        };
        let mut port = EmptyPort;
        let resolved = resolve(&doc, &port, &Limits::default()).tree.unwrap();
        let mut binder = Binder::new(Limits::default());
        binder.bind(resolved, &mut port, &mut Ledger::new());
        let tree = binder.tree(&doc.record_key()).unwrap().clone();
        let surface = tree.resolved().document().record_key();
        (tree, nid, surface)
    }

    #[test]
    fn history_coalesces_runs_and_caps_at_100() {
        let (tree, nid, surface) = bound_single_input("init");
        let mut drafts = Drafts::new();

        // Single-cluster insert run coalesces into one Snapshot with value: None
        apply_on_node(&tree, &mut drafts, &nid, Op::Insert("a"));
        apply_on_node(&tree, &mut drafts, &nid, Op::Insert("b"));
        apply_on_node(&tree, &mut drafts, &nid, Op::Insert("c"));
        let edit = drafts.edit(&surface, &nid).unwrap();
        assert_eq!(edit.history.undo.len(), 1);
        assert_eq!(edit.history.undo[0], Snapshot { value: None, anchor: 4, focus: 4 });
        assert_eq!(edit.history.run, Some(RunKind::Insert));

        // Backspace run breaks Insert run and coalesces consecutive single-cluster backspaces
        apply_on_node(&tree, &mut drafts, &nid, Op::Backspace { word: false });
        apply_on_node(&tree, &mut drafts, &nid, Op::Backspace { word: false });
        let edit = drafts.edit(&surface, &nid).unwrap();
        assert_eq!(edit.history.undo.len(), 2);
        assert_eq!(edit.history.undo[1], Snapshot { value: Some("initabc".into()), anchor: 7, focus: 7 });
        assert_eq!(edit.history.run, Some(RunKind::Backspace));

        // Move breaks run
        apply_on_node(&tree, &mut drafts, &nid, Op::Move { unit: Unit::Cluster, dir: Dir::Backward, extend: false });
        assert_eq!(drafts.edit(&surface, &nid).unwrap().history.run, None);

        // Delete run coalesces consecutive single-cluster deletes
        apply_on_node(&tree, &mut drafts, &nid, Op::Delete { word: false });
        assert_eq!(drafts.edit(&surface, &nid).unwrap().history.undo.len(), 3);
        assert_eq!(drafts.edit(&surface, &nid).unwrap().history.run, Some(RunKind::Delete));

        // Undo restores back through snapshots and clears drafts to None on first edit
        undo(&tree, &mut drafts, &nid);
        assert_eq!(shown(&tree, Some(&drafts), &nid), "inita");
        undo(&tree, &mut drafts, &nid);
        assert_eq!(shown(&tree, Some(&drafts), &nid), "initabc");
        undo(&tree, &mut drafts, &nid);
        assert_eq!(shown(&tree, Some(&drafts), &nid), "init");
        assert!(drafts.is_empty());

        // 101 separate non-coalescing edits cap undo stack at HISTORY_LIMIT (100), dropping oldest
        let mut drafts2 = Drafts::new();
        for i in 0..=HISTORY_LIMIT {
            apply_on_node(&tree, &mut drafts2, &nid, Op::Insert(&format!("{i:02}")));
        }
        let edit2 = drafts2.edit(&surface, &nid).unwrap();
        assert_eq!(edit2.history.undo.len(), HISTORY_LIMIT);
        assert_eq!(edit2.history.undo[0].value.as_deref(), Some("init00"));
        for _ in 0..HISTORY_LIMIT {
            undo(&tree, &mut drafts2, &nid);
        }
        assert_eq!(shown(&tree, Some(&drafts2), &nid), "init00");
        assert_eq!(drafts2.edit(&surface, &nid).unwrap().history.redo.len(), HISTORY_LIMIT);

        // 101st undo (after an extra edit) caps redo stack at HISTORY_LIMIT too, dropping oldest redo
        apply_on_node(&tree, &mut drafts2, &nid, Op::Insert("x"));
        assert_eq!(drafts2.edit(&surface, &nid).unwrap().history.redo.len(), 0);
        // Push 101 entries via undo: first add 101 edits and undo all 101 -> redo keeps newest 100
        let mut drafts3 = Drafts::new();
        for i in 0..=HISTORY_LIMIT {
            apply_on_node(&tree, &mut drafts3, &nid, Op::Insert(&format!("{i:02}")));
        }
        for _ in 0..HISTORY_LIMIT {
            undo(&tree, &mut drafts3, &nid);
        }
        assert_eq!(drafts3.edit(&surface, &nid).unwrap().history.redo.len(), HISTORY_LIMIT);
        for _ in 0..HISTORY_LIMIT {
            redo(&tree, &mut drafts3, &nid);
        }
        assert_eq!(drafts3.edit(&surface, &nid).unwrap().history.redo.len(), 0);
    }

    #[test]
    fn selection_backspace_delete_do_not_coalesce_and_number_draft_snapshot_restores() {
        use thing_contract::NumberValue;

        let (tree, nid, surface) = bound_single_input("abcdef");

        // Selection Backspace followed by single-cluster Backspace must be 2 separate undo steps
        let mut d_bs = Drafts::new();
        d_bs.set_edit(&surface, &nid, Some(edit_at(2, 4)));
        apply_on_node(&tree, &mut d_bs, &nid, Op::Backspace { word: false });
        assert_eq!(shown(&tree, Some(&d_bs), &nid), "abef");
        assert_eq!(d_bs.edit(&surface, &nid).unwrap().history.run, None);
        apply_on_node(&tree, &mut d_bs, &nid, Op::Backspace { word: false });
        assert_eq!(shown(&tree, Some(&d_bs), &nid), "aef");
        undo(&tree, &mut d_bs, &nid);
        assert_eq!(shown(&tree, Some(&d_bs), &nid), "abef");
        undo(&tree, &mut d_bs, &nid);
        assert_eq!(shown(&tree, Some(&d_bs), &nid), "abcdef");

        // Selection Delete followed by single-cluster Delete must be 2 separate undo steps
        let mut d_del = Drafts::new();
        d_del.set_edit(&surface, &nid, Some(edit_at(2, 4)));
        apply_on_node(&tree, &mut d_del, &nid, Op::Delete { word: false });
        assert_eq!(shown(&tree, Some(&d_del), &nid), "abef");
        assert_eq!(d_del.edit(&surface, &nid).unwrap().history.run, None);
        apply_on_node(&tree, &mut d_del, &nid, Op::Delete { word: false });
        assert_eq!(shown(&tree, Some(&d_del), &nid), "abf");
        undo(&tree, &mut d_del, &nid);
        assert_eq!(shown(&tree, Some(&d_del), &nid), "abef");
        undo(&tree, &mut d_del, &nid);
        assert_eq!(shown(&tree, Some(&d_del), &nid), "abcdef");

        // Pre-existing Number draft in Drafts is snapshotted as String and restored on undo
        let mut d_num = Drafts::new();
        d_num.set(&surface, &nid, InputValue::Number(NumberValue { value: crate::command::fin(42.0) }));
        apply_on_node(&tree, &mut d_num, &nid, Op::Insert("x"));
        assert_eq!(shown(&tree, Some(&d_num), &nid), "42x");
        undo(&tree, &mut d_num, &nid);
        assert_eq!(shown(&tree, Some(&d_num), &nid), "42");
        assert_eq!(d_num.get(&surface, &nid), Some(&InputValue::Text(TextValue { value: "42".into() })));
    }

    #[test]
    fn clear_held_and_retain_edits_manage_history_lifecycle() {
        let (tree, nid, surface) = bound_single_input("a");
        let mut drafts = Drafts::new();
        apply_on_node(&tree, &mut drafts, &nid, Op::Insert("b"));
        let sent_val = drafts.get(&surface, &nid).unwrap().clone();

        // Non-matching clear_held leaves newer draft and history intact
        apply_on_node(&tree, &mut drafts, &nid, Op::Move { unit: Unit::Cluster, dir: Dir::Backward, extend: false });
        apply_on_node(&tree, &mut drafts, &nid, Op::Insert("c"));
        drafts.clear_held(&surface, &[(nid.clone(), sent_val)]);
        assert!(!drafts.is_empty());
        assert_eq!(drafts.edit(&surface, &nid).unwrap().history.undo.len(), 2);

        // Matching clear_held clears draft value AND history while keeping Edit geometry
        let current_val = drafts.get(&surface, &nid).unwrap().clone();
        drafts.clear_held(&surface, &[(nid.clone(), current_val)]);
        assert!(drafts.is_empty());
        let edit = drafts.edit(&surface, &nid).unwrap();
        assert!(edit.history.undo.is_empty());
        assert!(edit.history.redo.is_empty());
        assert_eq!(edit.history.run, None);

        // retain_edits drops Edit + history for non-TextInput rows while preserving kept rows
        let other = "other".to_string();
        drafts.set(&surface, &other, InputValue::Text(TextValue { value: "keep-val".into() }));
        drafts.set_edit(&surface, &other, Some(Edit::at_end("keep-val")));
        drafts.retain_edits(&surface, |id| id == &nid);
        assert!(drafts.edit(&surface, &nid).is_some());
        assert!(drafts.edit(&surface, &other).is_none());
        assert_eq!(drafts.get(&surface, &other), Some(&InputValue::Text(TextValue { value: "keep-val".into() })));
    }

    #[test]
    fn cut_does_not_coalesce_with_delete_and_step_history_clamps_offsets() {
        // Ctrl+X cut followed immediately by single-cluster Delete must create 2 separate undo steps
        let (tree_cut, nid_cut, surface_cut) = bound_single_input("abcd");
        let mut d_cut = Drafts::new();
        d_cut.set_edit(&surface_cut, &nid_cut, Some(edit_at(0, 2)));
        assert_eq!(cut(&tree_cut, &mut d_cut, &nid_cut).as_deref(), Some("ab"));
        assert_eq!(shown(&tree_cut, Some(&d_cut), &nid_cut), "cd");
        assert_eq!(d_cut.edit(&surface_cut, &nid_cut).unwrap().history.run, None);

        apply_on_node(&tree_cut, &mut d_cut, &nid_cut, Op::Delete { word: false });
        assert_eq!(shown(&tree_cut, Some(&d_cut), &nid_cut), "d");
        undo(&tree_cut, &mut d_cut, &nid_cut);
        assert_eq!(shown(&tree_cut, Some(&d_cut), &nid_cut), "cd");
        undo(&tree_cut, &mut d_cut, &nid_cut);
        assert_eq!(shown(&tree_cut, Some(&d_cut), &nid_cut), "abcd");

        // step_history restoring None onto shrunk Initial (including mid-UTF-8 / mid-grapheme) re-clamps anchor/focus
        let (tree_long, nid, surface) = bound_single_input("abcdef");
        let mut drafts = Drafts::new();
        drafts.set_edit(&surface, &nid, Some(edit_at(2, 4)));
        apply_on_node(&tree_long, &mut drafts, &nid, Op::Insert("x"));
        assert_eq!(shown(&tree_long, Some(&drafts), &nid), "abxef");

        // Bytes 1..5 in "a😀z" are '😀'; snapshot (2, 4) falls mid-UTF-8 and must clamp down to (1, 1)
        let (tree_emoji, _, _) = bound_single_input("a😀z");
        undo(&tree_emoji, &mut drafts, &nid);
        let edit_emoji = drafts.edit(&surface, &nid).unwrap();
        assert_eq!((edit_emoji.anchor, edit_emoji.focus), (1, 1));

        // Redo restores "abxef" at (3, 3); undo onto empty "" clamps to (0, 0)
        redo(&tree_emoji, &mut drafts, &nid);
        assert_eq!(shown(&tree_emoji, Some(&drafts), &nid), "abxef");
        let (tree_empty, _, _) = bound_single_input("");
        undo(&tree_empty, &mut drafts, &nid);
        let edit_empty = drafts.edit(&surface, &nid).unwrap();
        assert_eq!((edit_empty.anchor, edit_empty.focus), (0, 0));
    }

    #[test]
    fn word_and_line_bounds_and_drag_extend() {
        // Identifiers with '_', whitespace runs, punctuation runs, trailing end, multi-byte UTF-8
        let s = "foo_bar   --- café\u{0301}\nsecond line";
        // "foo_bar" (0..7)
        assert_eq!(word_bounds_at(s, 0), (0, 7));
        assert_eq!(word_bounds_at(s, 3), (0, 7));
        assert_eq!(word_bounds_at(s, 6), (0, 7));
        // Whitespace run "   " (7..10)
        assert_eq!(word_bounds_at(s, 7), (7, 10));
        assert_eq!(word_bounds_at(s, 8), (7, 10));
        // Punctuation run "---" (10..13)
        assert_eq!(word_bounds_at(s, 11), (10, 13));
        // Multi-byte UTF-8 + combining mark "café\u{0301}" (14..21)
        let cafe_start = s.find("caf").unwrap();
        let nl = s.find('\n').unwrap();
        assert_eq!(word_bounds_at(s, cafe_start + 3), (cafe_start, nl));
        // Clicking at '\n' selects the preceding run on that line
        assert_eq!(word_bounds_at(s, nl), (cafe_start, nl));
        // Clicking at text.len() selects the preceding run
        assert_eq!(word_bounds_at(s, s.len()), (s.len() - 4, s.len()));
        assert_eq!(word_bounds_at("abc\n", 4), (0, 3));
        assert_eq!(word_bounds_at("abc\r\n", 5), (0, 3));
        assert_eq!(word_bounds_at("\n\n", 1), (1, 1));
        assert_eq!(word_bounds_at("\n\n", 2), (2, 2));
        assert_eq!(word_bounds_at("", 0), (0, 0));

        // Line bounds: single-line vs multiline
        assert_eq!(line_bounds_at(s, 5, false), (0, s.len()));
        assert_eq!(line_bounds_at(s, 5, true), (0, nl));
        assert_eq!(line_bounds_at(s, nl, true), (0, nl));
        assert_eq!(line_bounds_at(s, nl + 1, true), (nl + 1, s.len()));
        assert_eq!(line_bounds_at("a\n\nb", 2, true), (2, 2));

        // Drag-extend preserves anchor word/line in both directions
        // Anchor word = "bar" (4..7) in "foo bar baz"
        let t = "foo bar baz";
        assert_eq!(extend_bounds_for_drag(SelectGranularity::Word, 4, 7, 1, word_bounds_at(t, 1)), (7, 0));
        assert_eq!(extend_bounds_for_drag(SelectGranularity::Word, 4, 7, 5, word_bounds_at(t, 5)), (4, 7));
        assert_eq!(extend_bounds_for_drag(SelectGranularity::Word, 4, 7, 9, word_bounds_at(t, 9)), (4, 11));
    }
}
