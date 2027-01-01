//! Pure TextInput view geometry over engine-supplied `TextLine` stops in text-local 0-based
//! logical px coordinates. Nothing here shapes text or re-derives scale.

use super::edit::Dir;
use crate::layout::{Rect, Stop, TextDir, TextLine, TextRunSpan};
use crate::render::device_scale;

/// Caret width in text-local logical px: 1 device pixel (`1 / device_scale`).
pub(crate) fn caret_width(scale: f32) -> f32 {
    1.0 / device_scale(scale)
}

/// Stops on `lines[idx]` usable for cursor placement and line edges. On a non-final line, a trailing
/// stop whose byte equals the next line's `source.0` belongs to the next line's start by downstream
/// affinity, so excluding it prevents End and vertical moves onto paragraph or empty lines from
/// jumping to the following line.
fn usable_stops(lines: &[TextLine], idx: usize) -> &[Stop] {
    let stops = &lines[idx].stops;
    if idx + 1 < lines.len()
        && stops.len() > 1
        && stops.last().is_some_and(|s| s.byte == lines[idx + 1].source.0)
    {
        &stops[..stops.len() - 1]
    } else {
        stops
    }
}

fn line_for_byte(lines: &[TextLine], byte: usize) -> Option<(usize, &Stop)> {
    if lines.is_empty() {
        return None;
    }
    if let Some(found) = lines.iter().enumerate().rev().find_map(|(i, line)| {
        line.stops.iter().rfind(|s| s.byte as usize == byte).map(|s| (i, s))
    }) {
        return Some(found);
    }
    if let Some(found) = lines.iter().enumerate().rev().find_map(|(i, line)| {
        line.stops.iter().rfind(|s| (s.byte as usize) <= byte).map(|s| (i, s))
    }) {
        return Some(found);
    }
    lines.iter().enumerate().find_map(|(i, line)| line.stops.first().map(|s| (i, s)))
}

fn nearest_stop(stops: &[Stop], target_x: f32) -> Option<&Stop> {
    stops.iter().min_by(|a, b| {
        let da = (a.x - target_x).abs();
        let db = (b.x - target_x).abs();
        da.total_cmp(&db).then_with(|| a.byte.cmp(&b.byte))
    })
}

fn span_edge_x(span: &TextRunSpan, is_end: bool) -> f32 {
    match (span.dir, is_end) {
        (TextDir::Ltr, false) | (TextDir::Rtl, true) => span.x_min,
        (TextDir::Ltr, true) | (TextDir::Rtl, false) => span.x_max,
    }
}

fn span_stop_x(stops: &[Stop], span: &TextRunSpan, byte: usize, is_end: bool) -> f32 {
    let (r0, r1) = (span.byte_range.0 as usize, span.byte_range.1 as usize);
    if byte <= r0 {
        return span_edge_x(span, false);
    }
    if byte >= r1 {
        return span_edge_x(span, true);
    }
    stops
        .iter()
        .rfind(|s| {
            let b = s.byte as usize;
            b >= r0 && b < r1 && b <= byte && s.x.is_finite()
        })
        .map_or_else(|| span_edge_x(span, is_end), |s| s.x)
}

fn line_index_at_y(lines: &[TextLine], y: f32) -> usize {
    if !y.is_finite() || y < lines[0].y {
        return 0;
    }
    lines
        .iter()
        .position(|l| y < l.y + l.height)
        .unwrap_or(lines.len() - 1)
}

/// Caret rectangle in text-local coordinates for UTF-8 `byte`. Picks the last line matching `byte`
/// in `stops` for downstream affinity on paragraph breaks, falling back cleanly if `lines` is empty
/// or `byte` lies past `max_lines = 1`.
pub(crate) fn caret_box(lines: &[TextLine], byte: usize, caret_w: f32) -> Option<Rect> {
    let (idx, stop) = line_for_byte(lines, byte)?;
    let line = &lines[idx];
    Some(Rect { x: stop.x, y: line.y, w: caret_w, h: line.height })
}

/// Selection rectangles in text-local coordinates: visual, left-to-right, finite, coalesced
/// intervals derived from `line.spans` and `line.stops`, skipping zero-width or empty spans.
pub(crate) fn selection_rects(lines: &[TextLine], from: usize, to: usize) -> Vec<Rect> {
    const MERGE_EPS: f32 = 1e-4;
    let (lo, hi) = (from.min(to), from.max(to));
    if lo == hi {
        return Vec::new();
    }
    let mut rects = Vec::new();
    for line in lines {
        if line.spans.is_empty() {
            continue;
        }
        let (s0, s1) = (line.source.0 as usize, line.source.1 as usize);
        let line_start = lo.max(s0);
        let line_end = hi.min(s1);
        if line_start >= line_end {
            continue;
        }
        let mut intervals: Vec<(f32, f32)> = Vec::new();
        for span in &line.spans {
            if !span.x_min.is_finite() || !span.x_max.is_finite() || span.x_max <= span.x_min {
                continue;
            }
            let seg_start = line_start.max(span.byte_range.0 as usize);
            let seg_end = line_end.min(span.byte_range.1 as usize);
            if seg_start >= seg_end {
                continue;
            }
            let x0 = span_stop_x(&line.stops, span, seg_start, false);
            let x1 = span_stop_x(&line.stops, span, seg_end, true);
            let x_lo = x0.min(x1).clamp(span.x_min, span.x_max);
            let x_hi = x0.max(x1).clamp(span.x_min, span.x_max);
            let w = x_hi - x_lo;
            if x_lo.is_finite() && x_hi.is_finite() && w.is_finite() && w > 0.0 {
                intervals.push((x_lo, x_hi));
            }
        }
        if intervals.is_empty() {
            continue;
        }
        intervals.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
        let mut merged: Vec<(f32, f32)> = Vec::with_capacity(intervals.len());
        for (x_lo, x_hi) in intervals {
            if let Some(prev) = merged.last_mut()
                && x_lo <= prev.1 + MERGE_EPS
            {
                prev.1 = prev.1.max(x_hi);
            } else {
                merged.push((x_lo, x_hi));
            }
        }
        for (x_lo, x_hi) in merged {
            let w = x_hi - x_lo;
            if x_lo.is_finite() && x_hi.is_finite() && w.is_finite() && w > 0.0 {
                rects.push(Rect { x: x_lo, y: line.y, w, h: line.height });
            }
        }
    }
    rects
}

/// UTF-8 byte offset nearest to text-local `point`: clamps line by `y` and picks the nearest stop,
/// breaking ties toward smaller byte before terminators and hanging spaces.
pub(crate) fn offset_at(lines: &[TextLine], point: (f32, f32)) -> usize {
    if lines.is_empty() {
        return 0;
    }
    let idx = line_index_at_y(lines, point.1);
    let stops = usable_stops(lines, idx);
    nearest_stop(stops, point.0).map_or(lines[idx].source.0 as usize, |s| s.byte as usize)
}

/// Logical start or end byte of the line holding `byte` (`Home` / `End`).
pub(crate) fn line_edge(lines: &[TextLine], byte: usize, dir: Dir) -> usize {
    let Some((idx, _)) = line_for_byte(lines, byte) else { return byte };
    let stops = usable_stops(lines, idx);
    match dir {
        Dir::Backward => stops.first().map_or(byte, |s| s.byte as usize),
        Dir::Forward => stops.last().map_or(byte, |s| s.byte as usize),
    }
}

/// Move vertically by `delta_lines` from `byte` targeting `goal_x`, clamped to `[0, lines.len() - 1]`.
pub(crate) fn step_line(lines: &[TextLine], byte: usize, delta_lines: isize, goal_x: f32) -> usize {
    let Some((idx, _)) = line_for_byte(lines, byte) else { return byte };
    let target = (idx as isize + delta_lines).clamp(0, lines.len() as isize - 1) as usize;
    if target == idx {
        return byte;
    }
    let stops = usable_stops(lines, target);
    nearest_stop(stops, goal_x).map_or(byte, |s| s.byte as usize)
}

fn reveal_axis(offset: f32, start: f32, len: f32, room: f32) -> f32 {
    if !room.is_finite() || room <= 0.0 {
        return 0.0;
    }
    let lo = start + len - room;
    let hi = start;
    if lo > hi {
        start.max(0.0)
    } else {
        offset.clamp(lo, hi).max(0.0)
    }
}

/// Least movement of `view` that keeps `caret` inside `[0..content_size.0, 0..content_size.1]`.
pub(crate) fn reveal(view: (f32, f32), caret: Rect, content_size: (f32, f32)) -> (f32, f32) {
    (
        reveal_axis(view.0, caret.x, caret.w, content_size.0),
        reveal_axis(view.1, caret.y, caret.h, content_size.1),
    )
}

/// Maximum view offset `(max_x, max_y)` for `lines` inside `content_size`, leaving room for a
/// trailing caret of width `caret_w` so clamping pulls back dead air when text shrinks.
pub(crate) fn max_view(lines: &[TextLine], content_size: (f32, f32), caret_w: f32) -> (f32, f32) {
    let max_stop_x = lines
        .iter()
        .flat_map(|l| l.stops.iter().map(|s| s.x).chain(l.spans.iter().map(|sp| sp.x_max)))
        .filter(|x| x.is_finite())
        .fold(0.0_f32, f32::max);
    let total_w = max_stop_x + caret_w;
    let total_h = lines.last().map_or(0.0, |l| l.y + l.height);
    (
        (total_w - content_size.0.max(0.0)).max(0.0),
        (total_h - content_size.1.max(0.0)).max(0.0),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::layout::{FontId, Glyph, Run};

    fn layout_pixels(text: &str, wrap: bool, max_lines: Option<u32>, width: f32) -> Vec<TextLine> {
        let cw = 8.0;
        let height = 16.0;
        let capacity = (width / cw).floor().max(1.0) as usize;
        let mut out = Vec::new();
        let mut from = 0usize;
        let mut paras = Vec::new();
        for (idx, _) in text.match_indices('\n') {
            let end = idx + 1;
            if end < text.len() {
                paras.push((from, &text[from..idx], end));
                from = end;
            }
        }
        let rest = &text[from..];
        paras.push((from, rest.strip_suffix('\n').unwrap_or(rest), text.len()));
        for (p_start, p_content, p_end) in paras {
            let content_end = (p_start + p_content.len()) as u32;
            let para_end = p_end as u32;
            let chars: Vec<(usize, char)> = p_content.char_indices().collect();
            let chunks: Vec<(String, (u32, u32), bool)> = if !wrap || chars.is_empty() {
                vec![(p_content.to_string(), (p_start as u32, para_end), true)]
            } else {
                let num = chars.len().div_ceil(capacity);
                chars
                    .chunks(capacity)
                    .enumerate()
                    .map(|(i, chunk)| {
                        let start = (p_start + chunk[0].0) as u32;
                        let is_last = i + 1 == num;
                        let end = if is_last { para_end } else { (p_start + chars[(i + 1) * capacity].0) as u32 };
                        (chunk.iter().map(|&(_, c)| c).collect(), (start, end), is_last)
                    })
                    .collect()
            };
            for (line_text, source, is_last) in chunks {
                let mut stops: Vec<Stop> = line_text
                    .char_indices()
                    .enumerate()
                    .map(|(col, (rel, _))| Stop { byte: source.0 + rel as u32, x: cw * col as f32 })
                    .collect();
                if is_last {
                    let end_x = cw * line_text.chars().count() as f32;
                    stops.push(Stop { byte: content_end, x: end_x });
                    if para_end > content_end {
                        stops.push(Stop { byte: para_end, x: end_x });
                    }
                }
                let glyphs = line_text
                    .chars()
                    .enumerate()
                    .map(|(col, c)| Glyph { id: c as u32, x: cw * col as f32, y: 0.0 })
                    .collect();
                let spans = if !line_text.is_empty() {
                    vec![TextRunSpan {
                        dir: TextDir::Ltr,
                        byte_range: source,
                        x_min: 0.0,
                        x_max: cw * line_text.chars().count() as f32,
                        span_index: None,
                    }]
                } else {
                    Vec::new()
                };
                out.push(TextLine {
                    y: out.len() as f32 * height,
                    height,
                    runs: vec![Run::Glyphs { font: FontId(0), size: 16.0, axes: None, glyphs, synth: 0, span_index: None }],
                    source,
                    stops,
                    spans,
                });
            }
        }
        if let Some(cap) = max_lines {
            out.truncate(cap as usize);
        }
        out
    }

    #[test]
    fn caret_width_respects_scale() {
        assert_eq!(caret_width(1.0), 1.0);
        assert!((caret_width(1.5) - 1.0 / 1.5).abs() < 1e-6);
        assert_eq!(caret_width(0.0), 1.0);
    }

    #[test]
    fn caret_geometry_pixels() {
        // Paragraph breaks, soft wraps, empty middle lines at scales 1.0 and 1.5
        for scale in [1.0_f32, 1.5] {
            let cw = caret_width(scale);
            let px_para = layout_pixels("a\n\nb", true, None, 40.0);
            assert_eq!(caret_box(&px_para, 1, cw), Some(Rect { x: 8.0, y: 0.0, w: cw, h: 16.0 }));
            assert_eq!(caret_box(&px_para, 2, cw), Some(Rect { x: 0.0, y: 16.0, w: cw, h: 16.0 }));
            assert_eq!(caret_box(&px_para, 3, cw), Some(Rect { x: 0.0, y: 32.0, w: cw, h: 16.0 }));
            assert_eq!(
                selection_rects(&px_para, 0, 4),
                vec![
                    Rect { x: 0.0, y: 0.0, w: 8.0, h: 16.0 },
                    Rect { x: 0.0, y: 32.0, w: 8.0, h: 16.0 },
                ]
            );

            let px_wrap = layout_pixels("abcdef", true, None, 24.0);
            assert_eq!(caret_box(&px_wrap, 2, cw), Some(Rect { x: 16.0, y: 0.0, w: cw, h: 16.0 }));
            assert_eq!(caret_box(&px_wrap, 3, cw), Some(Rect { x: 0.0, y: 16.0, w: cw, h: 16.0 }));
            assert_eq!(
                selection_rects(&px_wrap, 1, 5),
                vec![
                    Rect { x: 8.0, y: 0.0, w: 16.0, h: 16.0 },
                    Rect { x: 0.0, y: 16.0, w: 16.0, h: 16.0 },
                ]
            );
            let px_wrap2 = layout_pixels("abcd", true, None, 16.0);
            assert_eq!(
                selection_rects(&px_wrap2, 0, 3),
                vec![
                    Rect { x: 0.0, y: 0.0, w: 16.0, h: 16.0 },
                    Rect { x: 0.0, y: 16.0, w: 8.0, h: 16.0 },
                ]
            );
            let px_wrap1 = layout_pixels("ab", true, None, 8.0);
            assert_eq!(
                selection_rects(&px_wrap1, 0, 2),
                vec![
                    Rect { x: 0.0, y: 0.0, w: 8.0, h: 16.0 },
                    Rect { x: 0.0, y: 16.0, w: 8.0, h: 16.0 },
                ]
            );
        }

        // Empty lines and max_lines=1 fallback
        assert_eq!(caret_box(&[], 0, 1.0), None);
        let single_cap = layout_pixels("a\nb", false, Some(1), 640.0);
        assert_eq!(caret_box(&single_cap, 3, 1.0), Some(Rect { x: 8.0, y: 0.0, w: 1.0, h: 16.0 }));
    }

    #[test]
    fn offset_at_round_trip_pixels() {
        let px_samples = [
            ("username", false, 200.0),
            ("8080", false, 200.0),
            ("abcdefg", true, 24.0),
            ("a\n\nbcdef\nxy", true, 32.0),
        ];
        for scale in [1.0_f32, 1.5] {
            let cw = caret_width(scale);
            for (text, wrap, width) in px_samples {
                let lines = layout_pixels(text, wrap, None, width);
                let mut seen_pos = HashSet::new();
                for (li, _line) in lines.iter().enumerate() {
                    for stop in usable_stops(&lines, li) {
                        let key = (li, stop.x.to_bits());
                        if seen_pos.insert(key) {
                            let b = stop.byte as usize;
                            let rect = caret_box(&lines, b, cw).expect("caret box");
                            let centre = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
                            assert_eq!(offset_at(&lines, centre), b, "Pixels@{scale} round-trip failed on {text:?} width={width} byte={b}");
                        }
                    }
                }
            }
        }

        let two = layout_pixels("abcde\nfghij", true, None, 80.0);
        assert_eq!(offset_at(&two, (16.0, -5.0)), 2);
        assert_eq!(offset_at(&two, (16.0, 999.0)), 8);
        assert_eq!(offset_at(&two, (16.0, 16.0)), 8);
        assert_eq!(offset_at(&two, (16.0, f32::NAN)), 2);
        assert_eq!(offset_at(&two, (16.0, f32::INFINITY)), 2);
        assert_eq!(offset_at(&two, (16.0, f32::NEG_INFINITY)), 2);
    }

    #[test]
    fn line_edge_and_step_line_preserve_paragraph_and_empty_lines() {
        let lines = layout_pixels("abcde\n\nfghij", true, None, 80.0);
        // Line 0: "abcde\n" (0..6), Line 1: "\n" (6..7), Line 2: "fghij" (7..12)
        // End on line 0 stays at 5 (before \n), never jumps to 6
        assert_eq!(line_edge(&lines, 0, Dir::Forward), 5);
        assert_eq!(line_edge(&lines, 5, Dir::Backward), 0);
        // Empty middle line 1: Home and End stay at 6, never jump to 7
        assert_eq!(line_edge(&lines, 6, Dir::Backward), 6);
        assert_eq!(line_edge(&lines, 6, Dir::Forward), 6);
        // Step down from col 4 (x=32) on line 0 -> lands on empty line 1 (6), then down to line 2 col 4 (11) using goal_x=32.0
        let b1 = step_line(&lines, 4, 1, 32.0);
        assert_eq!(b1, 6);
        let b2 = step_line(&lines, b1, 1, 32.0);
        assert_eq!(b2, 11);
        // Step up back across empty line 1 -> line 0 col 4
        let u1 = step_line(&lines, b2, -1, 32.0);
        assert_eq!(u1, 6);
        let u2 = step_line(&lines, u1, -1, 32.0);
        assert_eq!(u2, 4);
    }

    #[test]
    fn reveal_and_shrink_clamping() {
        // 80px content box (10 chars * 8px); caret at x=80 (width 1) forces view.x = 1.0
        let lines = layout_pixels("0123456789", false, None, 80.0);
        let cbox = caret_box(&lines, 10, 1.0).unwrap();
        let v1 = reveal((0.0, 0.0), cbox, (80.0, 16.0));
        let max1 = max_view(&lines, (80.0, 16.0), 1.0);
        assert_eq!(v1, (1.0, 0.0));
        assert_eq!(max1, (1.0, 0.0));

        // Deleting one char pulls dead air back to 0.0
        let shrunk = layout_pixels("012345678", false, None, 80.0);
        let max2 = max_view(&shrunk, (80.0, 16.0), 1.0);
        assert_eq!(max2, (0.0, 0.0));
        assert_eq!((v1.0.clamp(0.0, max2.0), v1.1.clamp(0.0, max2.1)), (0.0, 0.0));
        assert_eq!(reveal((3.0, 4.0), cbox, (0.0, 16.0)), (0.0, 0.0));
        assert_eq!(reveal((3.0, 4.0), Rect { x: 4.0, y: 4.0, w: 1.0, h: 16.0 }, (80.0, f32::NAN)), (3.0, 0.0));
        // When 0 < room < len, lo > hi and reveal clamps cleanly without panicking
        assert_eq!(reveal((0.0, 0.0), Rect { x: 2.0, y: 3.0, w: 1.0, h: 2.0 }, (0.5, 1.0)), (2.0, 3.0));
    }

    fn rtl_line(
        y: f32,
        height: f32,
        source: (u32, u32),
        stops: Vec<Stop>,
        spans: Vec<TextRunSpan>,
    ) -> TextLine {
        TextLine {
            y,
            height,
            runs: vec![Run::Glyphs { font: FontId(0), size: 16.0, axes: None, glyphs: Vec::new(), synth: 0, span_index: None }],
            source,
            stops,
            spans,
        }
    }

    #[test]
    fn bidi_rtl_selection_rects_and_max_view_edge_cases() {
        // 1. Pure RTL line ("אבגד", 8 bytes, 40px wide, stops run right-to-left: 40 -> 0)
        let pure_rtl = vec![rtl_line(
            0.0,
            16.0,
            (0, 8),
            vec![
                Stop { byte: 0, x: 40.0 },
                Stop { byte: 2, x: 30.0 },
                Stop { byte: 4, x: 20.0 },
                Stop { byte: 6, x: 10.0 },
                Stop { byte: 8, x: 0.0 },
            ],
            vec![TextRunSpan { dir: TextDir::Rtl, byte_range: (0, 8), x_min: 0.0, x_max: 40.0, span_index: None }],
        )];
        assert_eq!(selection_rects(&pure_rtl, 0, 8), vec![Rect { x: 0.0, y: 0.0, w: 40.0, h: 16.0 }]);
        assert_eq!(selection_rects(&pure_rtl, 2, 6), vec![Rect { x: 10.0, y: 0.0, w: 20.0, h: 16.0 }]);
        // max_view uses span.x_max (40.0), not stops.last().x (0.0)
        assert_eq!(max_view(&pure_rtl, (20.0, 16.0), 1.0), (21.0, 0.0));

        // 2. Mixed BiDi ("Hello שלום end": 0..6 LTR [0..60], 6..14 RTL [60..100], 14..18 LTR [100..140])
        // Notice seam stop(6) == 100.0 and stop(14) == 100.0!
        let mixed = vec![rtl_line(
            0.0,
            16.0,
            (0, 18),
            vec![
                Stop { byte: 0, x: 0.0 },
                Stop { byte: 3, x: 30.0 },
                Stop { byte: 6, x: 100.0 },
                Stop { byte: 8, x: 90.0 },
                Stop { byte: 10, x: 80.0 },
                Stop { byte: 12, x: 70.0 },
                Stop { byte: 14, x: 100.0 },
                Stop { byte: 18, x: 140.0 },
            ],
            vec![
                TextRunSpan { dir: TextDir::Ltr, byte_range: (0, 6), x_min: 0.0, x_max: 60.0, span_index: None },
                TextRunSpan { dir: TextDir::Rtl, byte_range: (6, 14), x_min: 60.0, x_max: 100.0, span_index: None },
                TextRunSpan { dir: TextDir::Ltr, byte_range: (14, 18), x_min: 100.0, x_max: 140.0, span_index: None },
            ],
        )];
        // Selecting the RTL middle span (6..14) must not collapse on seam stop(6) == stop(14).
        assert_eq!(selection_rects(&mixed, 6, 14), vec![Rect { x: 60.0, y: 0.0, w: 40.0, h: 16.0 }]);
        // Cross-boundary logical selection (3..10) emits two discontinuous visual rects.
        assert_eq!(
            selection_rects(&mixed, 3, 10),
            vec![
                Rect { x: 30.0, y: 0.0, w: 30.0, h: 16.0 },
                Rect { x: 80.0, y: 0.0, w: 20.0, h: 16.0 },
            ]
        );
        // Selecting full line coalesces all three touching spans into one rect.
        assert_eq!(selection_rects(&mixed, 0, 18), vec![Rect { x: 0.0, y: 0.0, w: 140.0, h: 16.0 }]);

        // 3. Missing-stop fallback uses span_edge_x(span, is_end) (never 0.0) and coalesces adjacent spans
        let no_stops = vec![rtl_line(
            0.0,
            16.0,
            (10, 30),
            Vec::new(),
            vec![
                TextRunSpan { dir: TextDir::Rtl, byte_range: (20, 30), x_min: 50.0, x_max: 100.0, span_index: None },
                TextRunSpan { dir: TextDir::Ltr, byte_range: (10, 20), x_min: 100.0, x_max: 140.0, span_index: None },
            ],
        )];
        assert_eq!(
            selection_rects(&no_stops, 12, 28),
            vec![Rect { x: 50.0, y: 0.0, w: 90.0, h: 16.0 }]
        );

        // 4. Non-finite stops, non-finite/inverted spans, and negative x_min (RTL hanging whitespace)
        let poisoned = vec![rtl_line(
            0.0,
            16.0,
            (0, 12),
            vec![
                Stop { byte: 0, x: f32::NAN },
                Stop { byte: 4, x: 10.0 },
                Stop { byte: 8, x: f32::INFINITY },
            ],
            vec![
                TextRunSpan { dir: TextDir::Rtl, byte_range: (0, 6), x_min: -12.0, x_max: 30.0, span_index: None },
                TextRunSpan { dir: TextDir::Ltr, byte_range: (6, 8), x_min: f32::NAN, x_max: 40.0, span_index: None },
                TextRunSpan { dir: TextDir::Ltr, byte_range: (8, 12), x_min: 50.0, x_max: 40.0, span_index: None },
            ],
        )];
        // Negative x_min is preserved (not clamped to 0.0); non-finite stop at 0 falls back to span_edge_x(false) = 30.0.
        assert_eq!(
            selection_rects(&poisoned, 2, 12),
            vec![Rect { x: -12.0, y: 0.0, w: 42.0, h: 16.0 }]
        );
        // max_view ignores NaN/Inf stops and NaN spans.
        assert_eq!(max_view(&poisoned, (10.0, 16.0), 1.0), (31.0, 0.0));
    }
}
