//! Pure TextInput editor over grapheme clusters and UAX #29 word bounds.
//! No text copy lives here: `shown` reads `Drafts` over bound `Initial`, and `apply` mutates an
//! `Edit` row (selection and composition) while returning any replacement text for `Drafts`.

use thing_contract::{InputValue, NodeId, TextValue};
use unicode_segmentation::UnicodeSegmentation;

use super::drafts::{Compose, Drafts, Edit, current};
use crate::bind::{Bound, BoundTree, Field};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dir {
    Backward,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    Cluster,
    Word,
    LineEdge,
    Document,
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
pub(crate) fn shown(tree: &BoundTree, drafts: Option<&Drafts>, node: &NodeId) -> String {
    match current(tree, drafts, node, Field::Initial).as_deref() {
        Some(Bound::Text(text)) => text.clone(),
        _ => String::new(),
    }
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

/// Clamp a UTF-8 byte offset down to a valid extended grapheme cluster boundary of `text`.
pub(crate) fn clamp_boundary(text: &str, offset: u32) -> usize {
    let raw = offset as usize;
    if raw >= text.len() {
        return text.len();
    }
    text.grapheme_indices(true).map(|(i, _)| i).take_while(|&i| i <= raw).last().unwrap_or(0)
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

fn line_start(text: &str, pos: usize) -> usize {
    let start = text[..pos].rfind('\n').map_or(0, |i| i + 1);
    clamp_boundary(text, start as u32)
}

fn line_end(text: &str, pos: usize) -> usize {
    let end = text[pos..].find('\n').map_or(text.len(), |i| pos + i);
    clamp_boundary(text, end as u32)
}

fn move_target(text: &str, pos: usize, unit: Unit, dir: Dir) -> usize {
    match (unit, dir) {
        (Unit::Cluster, Dir::Backward) => prev_cluster(text, pos),
        (Unit::Cluster, Dir::Forward) => next_cluster(text, pos),
        (Unit::Word, Dir::Backward) => prev_word(text, pos),
        (Unit::Word, Dir::Forward) => next_word(text, pos),
        (Unit::LineEdge, Dir::Backward) => line_start(text, pos),
        (Unit::LineEdge, Dir::Forward) => line_end(text, pos),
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
pub(crate) fn apply(text: &str, edit: &mut Edit, op: Op<'_>) -> Option<String> {
    let anchor = clamp_boundary(text, edit.anchor);
    let focus = clamp_boundary(text, edit.focus);
    let (sel_start, sel_end) = (anchor.min(focus), anchor.max(focus));
    let has_selection = sel_start != sel_end;

    match op {
        Op::Insert(ins) => {
            edit.compose = None;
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
            let del_start = if word { prev_word(text, focus) } else { prev_cluster(text, focus) };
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
            let del_end = if word { next_word(text, focus) } else { next_cluster(text, focus) };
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
                let next = move_target(text, focus, unit, dir);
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
                let next = move_target(text, focus, unit, dir);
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

pub(crate) fn apply_on_node(tree: &BoundTree, drafts: &mut Drafts, node: &NodeId, op: Op<'_>) {
    let surface = tree.resolved().document().record_key();
    let text = shown(tree, Some(drafts), node);
    let mut edit = drafts.edit(&surface, node).cloned().unwrap_or_else(|| Edit::at_end(&text));
    if let Some(next) = apply(&text, &mut edit, op) {
        drafts.set(&surface, node, InputValue::Text(TextValue { value: next }));
    }
    drafts.set_edit(&surface, node, Some(edit));
}

pub(crate) fn insert_text(tree: &BoundTree, drafts: &mut Drafts, node: &NodeId, multiline: bool, raw: &str) {
    let clean = sanitize(raw, multiline);
    apply_on_node(tree, drafts, node, Op::Insert(&clean));
}

pub(crate) fn compose(tree: &BoundTree, drafts: &mut Drafts, node: &NodeId, raw: &str, cursor: Option<(u32, u32)>) {
    let surface = tree.resolved().document().record_key();
    if raw.is_empty() {
        drafts.end_compose(&surface, node);
        return;
    }
    let text = shown(tree, Some(drafts), node);
    let mut edit = drafts.edit(&surface, node).cloned().unwrap_or_else(|| Edit::at_end(&text));
    let cursor = cursor.map(|(a, b)| (clamp_boundary(raw, a) as u32, clamp_boundary(raw, b) as u32));
    edit.compose = Some(Compose { text: raw.to_string(), cursor });
    drafts.set_edit(&surface, node, Some(edit));
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use thing_contract::{InputValue, NodeId, TextValue};

    use super::*;

    fn edit_at(anchor: u32, focus: u32) -> Edit {
        Edit { anchor, focus, compose: None }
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
    fn line_and_document_edges() {
        let text = "one\ntwo\nthree";
        let mut edit = edit_at(5, 5); // inside "two"
        apply(text, &mut edit, Op::Move { unit: Unit::LineEdge, dir: Dir::Backward, extend: false });
        assert_eq!(edit, edit_at(4, 4));
        apply(text, &mut edit, Op::Move { unit: Unit::LineEdge, dir: Dir::Forward, extend: false });
        assert_eq!(edit, edit_at(7, 7));

        apply(text, &mut edit, Op::Move { unit: Unit::Document, dir: Dir::Forward, extend: true });
        assert_eq!(edit, edit_at(7, 13));
        apply(text, &mut edit, Op::Move { unit: Unit::Document, dir: Dir::Backward, extend: false });
        assert_eq!(edit, edit_at(0, 0));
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
        let node = NodeId::new("field");
        let other = NodeId::new("other");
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
        let live: HashSet<NodeId> = [other.clone()].into_iter().collect();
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
}
