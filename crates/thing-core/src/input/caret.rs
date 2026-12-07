//! Pure TextInput view geometry over engine-supplied `TextLine` stops in text-local 0-based
//! coordinates (logical px in Pixels, cells in Cells). Nothing here shapes text or re-derives scale.

use super::edit::Dir;
use crate::layout::{Metrics, Rect, Run, Stop, TextLine};
use crate::render::device_scale;

/// Caret width in text-local units: 1 cell in Cells, 1 device pixel (`1 / device_scale`) in Pixels.
pub(crate) fn caret_width(metrics: Metrics, scale: f32) -> f32 {
    match metrics {
        Metrics::Cells => 1.0,
        Metrics::Pixels => 1.0 / device_scale(metrics, scale),
    }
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

fn stop_x_at_or_before(stops: &[Stop], byte: usize) -> f32 {
    stops
        .iter()
        .rfind(|s| (s.byte as usize) <= byte)
        .or_else(|| stops.first())
        .map_or(0.0, |s| s.x)
}

fn line_end_x(line: &TextLine) -> f32 {
    if line.stops.last().is_some_and(|s| s.byte == line.source.1) {
        return line.stops.last().map_or(0.0, |s| s.x);
    }
    match &line.run {
        Run::Cells { text, .. } => text.width() as f32,
        Run::Glyphs { size, .. } => {
            let last = line.stops.last().map_or(0.0, |s| s.x);
            let advance = if line.stops.len() >= 2 {
                let n = line.stops.len();
                (line.stops[n - 1].x - line.stops[n - 2].x).max(0.0)
            } else {
                (*size * 0.5).max(0.0)
            };
            last + advance
        }
    }
}

#[cfg_attr(not(test), allow(dead_code))]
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

/// Selection rectangles in text-local coordinates: one rect per overlapping line, skipping
/// zero-width spans (such as hanging spaces or bare paragraph terminators).
pub(crate) fn selection_rects(lines: &[TextLine], from: usize, to: usize) -> Vec<Rect> {
    let (lo, hi) = (from.min(to), from.max(to));
    if lo == hi {
        return Vec::new();
    }
    let mut rects = Vec::new();
    for line in lines {
        if line.stops.is_empty() {
            continue;
        }
        let (s0, s1) = (line.source.0 as usize, line.source.1 as usize);
        if s1 <= lo || s0 >= hi {
            continue;
        }
        let start = lo.max(s0);
        let end = hi.min(s1);
        if start >= end {
            continue;
        }
        let x0 = stop_x_at_or_before(&line.stops, start);
        let x1 = if end >= line.source.1 as usize {
            line_end_x(line)
        } else {
            stop_x_at_or_before(&line.stops, end)
        };
        if x1 > x0 {
            rects.push(Rect { x: x0, y: line.y, w: x1 - x0, h: line.height });
        }
    }
    rects
}

/// UTF-8 byte offset nearest to text-local `point`: clamps line by `y` and picks the nearest stop,
/// breaking ties toward smaller byte before terminators and hanging spaces.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn offset_at(lines: &[TextLine], point: (f32, f32)) -> usize {
    if lines.is_empty() {
        return 0;
    }
    let idx = line_index_at_y(lines, point.1);
    let stops = usable_stops(lines, idx);
    nearest_stop(stops, point.0).map_or(lines[idx].source.0 as usize, |s| s.byte as usize)
}

/// Visual edge of the line holding `byte` (`Home` / `End`).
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
    let max_stop_x = lines.iter().filter_map(|l| l.stops.last()).map(|s| s.x).fold(0.0_f32, f32::max);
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

    use thing_contract::NodeId;

    use super::*;
    use crate::layout::{CellStyle, FontId, Glyph, Measure, TextRequest};
    use crate::text::CellMeasure;

    fn layout_cells(text: &str, wrap: bool, max_lines: Option<u32>, width: f32) -> Vec<TextLine> {
        let node = NodeId::new("n");
        CellMeasure
            .text(&TextRequest { node: &node, text, style_token: "thing.text", wrap, max_lines, geometry: true }, width)
            .lines
    }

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
                out.push(TextLine {
                    y: out.len() as f32 * height,
                    height,
                    run: Run::Glyphs { font: FontId(0), size: 16.0, glyphs },
                    source,
                    stops,
                });
                let _ = CellStyle::default();
            }
        }
        if let Some(cap) = max_lines {
            out.truncate(cap as usize);
        }
        out
    }

    #[test]
    fn caret_width_respects_metrics_and_scale() {
        assert_eq!(caret_width(Metrics::Cells, 1.0), 1.0);
        assert_eq!(caret_width(Metrics::Cells, 1.5), 1.0);
        assert_eq!(caret_width(Metrics::Pixels, 1.0), 1.0);
        assert!((caret_width(Metrics::Pixels, 1.5) - 1.0 / 1.5).abs() < 1e-6);
        assert_eq!(caret_width(Metrics::Pixels, 0.0), 1.0);
    }

    #[test]
    fn caret_geometry_cells_and_pixels() {
        // Wide CJK, combining mark, ZWJ, tab, wrapped, paragraph break, empty middle line
        let wide = "a漢b\tc";
        let cell_lines = layout_cells(wide, false, None, 80.0);
        // 'a'(0..1, w=1), '漢'(1..4, w=2 -> x=3), 'b'(4..5 -> x=4), '\t'(5..6 -> tab stop 8), 'c'(6..7 -> x=9)
        assert_eq!(caret_box(&cell_lines, 0, 1.0), Some(Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 }));
        assert_eq!(caret_box(&cell_lines, 1, 1.0), Some(Rect { x: 1.0, y: 0.0, w: 1.0, h: 1.0 }));
        assert_eq!(caret_box(&cell_lines, 4, 1.0), Some(Rect { x: 3.0, y: 0.0, w: 1.0, h: 1.0 }));
        assert_eq!(caret_box(&cell_lines, 5, 1.0), Some(Rect { x: 4.0, y: 0.0, w: 1.0, h: 1.0 }));
        assert_eq!(caret_box(&cell_lines, 6, 1.0), Some(Rect { x: 8.0, y: 0.0, w: 1.0, h: 1.0 }));
        assert_eq!(caret_box(&cell_lines, 7, 1.0), Some(Rect { x: 9.0, y: 0.0, w: 1.0, h: 1.0 }));
        // Selecting the tab covers cols 4..8 (width 4)
        assert_eq!(selection_rects(&cell_lines, 5, 6), vec![Rect { x: 4.0, y: 0.0, w: 4.0, h: 1.0 }]);

        // Soft-wrap boundary: "hello world" at width 5 -> byte 5 at end of line 0, byte 6 at start of line 1
        let wrapped = layout_cells("hello world", true, None, 5.0);
        assert_eq!(caret_box(&wrapped, 5, 1.0), Some(Rect { x: 5.0, y: 0.0, w: 1.0, h: 1.0 }));
        assert_eq!(caret_box(&wrapped, 6, 1.0), Some(Rect { x: 0.0, y: 1.0, w: 1.0, h: 1.0 }));
        assert_eq!(
            selection_rects(&wrapped, 3, 8),
            vec![
                Rect { x: 3.0, y: 0.0, w: 2.0, h: 1.0 },
                Rect { x: 0.0, y: 1.0, w: 2.0, h: 1.0 },
            ]
        );
        // Hanging space alone (5..6) is zero-width on line 0 and skipped
        assert!(selection_rects(&wrapped, 5, 6).is_empty());

        // Paragraph break & empty middle line: "a\n\nb"
        let para = layout_cells("a\n\nb", true, None, 10.0);
        // Byte 1: before first \n (line 0 end)
        assert_eq!(caret_box(&para, 1, 1.0), Some(Rect { x: 1.0, y: 0.0, w: 1.0, h: 1.0 }));
        // Byte 2: downstream affinity -> empty middle line 1 at x=0, y=1
        assert_eq!(caret_box(&para, 2, 1.0), Some(Rect { x: 0.0, y: 1.0, w: 1.0, h: 1.0 }));
        // Byte 3: downstream affinity -> line 2 at x=0, y=2
        assert_eq!(caret_box(&para, 3, 1.0), Some(Rect { x: 0.0, y: 2.0, w: 1.0, h: 1.0 }));
        // Selecting across empty middle line skips the zero-width middle line
        assert_eq!(
            selection_rects(&para, 0, 4),
            vec![
                Rect { x: 0.0, y: 0.0, w: 1.0, h: 1.0 },
                Rect { x: 0.0, y: 2.0, w: 1.0, h: 1.0 },
            ]
        );

        // Same paragraph & wrap checks in Pixels at scales 1.0 and 1.5
        for scale in [1.0_f32, 1.5] {
            let cw = caret_width(Metrics::Pixels, scale);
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
        let single_cap = layout_cells("a\nb", false, Some(1), 80.0);
        assert_eq!(caret_box(&single_cap, 3, 1.0), Some(Rect { x: 1.0, y: 0.0, w: 1.0, h: 1.0 }));
    }

    #[test]
    fn offset_at_round_trip_cells_and_pixels() {
        // f02 ("username"), f04 ("8080"), f12 samples (cjk, combining, emoji-zwj, long-wrap, bidi)
        let f12_cjk = "\u{65e5}\u{672c}\u{8a9e}\u{30c6}\u{30b9}\u{30c8} \u{4f60}\u{597d}\u{4e16}\u{754c}";
        let f12_comb = "e\u{301} a\u{308} n\u{303} o\u{302}\u{323} z\u{35b}\u{34f}\u{300}";
        let f12_zwj = "\u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467}\u{200d}\u{1f466} \u{1f468}\u{1f3fd}\u{200d}\u{1f4bb}";
        let cell_samples = [
            ("username", false, 80.0),
            ("8080", false, 80.0),
            (f12_cjk, true, 8.0),
            (f12_comb, true, 6.0),
            (f12_zwj, true, 5.0),
            ("a\n\nbcdef\nxy", true, 4.0),
            ("a\tb\tc", false, 80.0),
        ];
        for (text, wrap, width) in cell_samples {
            let lines = layout_cells(text, wrap, None, width);
            // Collect non-collapsed boundary bytes: unique x per line (skipping hanging/post-terminator ties)
            let mut seen_pos = HashSet::new();
            for (li, _line) in lines.iter().enumerate() {
                for stop in usable_stops(&lines, li) {
                    let key = (li, stop.x.to_bits());
                    if seen_pos.insert(key) {
                        let b = stop.byte as usize;
                        let rect = caret_box(&lines, b, 1.0).expect("caret box");
                        let centre = (rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
                        assert_eq!(offset_at(&lines, centre), b, "Cells round-trip failed on {text:?} width={width} byte={b}");
                    }
                }
            }
        }

        let px_samples = [
            ("username", false, 200.0),
            ("8080", false, 200.0),
            ("abcdefg", true, 24.0),
            ("a\n\nbcdef\nxy", true, 32.0),
        ];
        for scale in [1.0_f32, 1.5] {
            let cw = caret_width(Metrics::Pixels, scale);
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

        let two = layout_cells("abcde\nfghij", true, None, 10.0);
        assert_eq!(offset_at(&two, (2.5, -5.0)), 2);
        assert_eq!(offset_at(&two, (2.5, 999.0)), 8);
        assert_eq!(offset_at(&two, (2.5, 1.0)), 8);
        assert_eq!(offset_at(&two, (2.5, f32::NAN)), 2);
        assert_eq!(offset_at(&two, (2.5, f32::INFINITY)), 2);
        assert_eq!(offset_at(&two, (2.5, f32::NEG_INFINITY)), 2);
    }

    #[test]
    fn line_edge_and_step_line_preserve_paragraph_and_empty_lines() {
        let lines = layout_cells("abcde\n\nfghij", true, None, 10.0);
        // Line 0: "abcde\n" (0..6), Line 1: "\n" (6..7), Line 2: "fghij" (7..12)
        // End on line 0 stays at 5 (before \n), never jumps to 6
        assert_eq!(line_edge(&lines, 0, Dir::Forward), 5);
        assert_eq!(line_edge(&lines, 5, Dir::Backward), 0);
        // Empty middle line 1: Home and End stay at 6, never jump to 7
        assert_eq!(line_edge(&lines, 6, Dir::Backward), 6);
        assert_eq!(line_edge(&lines, 6, Dir::Forward), 6);
        // Step down from col 4 on line 0 -> lands on empty line 1 (6), then down to line 2 col 4 (11) using goal_x=4.0
        let b1 = step_line(&lines, 4, 1, 4.0);
        assert_eq!(b1, 6);
        let b2 = step_line(&lines, b1, 1, 4.0);
        assert_eq!(b2, 11);
        // Step up back across empty line 1 -> line 0 col 4 (5? wait col 4 is byte 4)
        let u1 = step_line(&lines, b2, -1, 4.0);
        assert_eq!(u1, 6);
        let u2 = step_line(&lines, u1, -1, 4.0);
        assert_eq!(u2, 4);
    }

    #[test]
    fn reveal_and_shrink_clamping() {
        // 10-cell content box; caret at cell 10 (width 1) forces view.x = 1.0
        let lines = layout_cells("0123456789", false, None, 10.0);
        let cbox = caret_box(&lines, 10, 1.0).unwrap();
        let v1 = reveal((0.0, 0.0), cbox, (10.0, 1.0));
        let max1 = max_view(&lines, (10.0, 1.0), 1.0);
        assert_eq!(v1, (1.0, 0.0));
        assert_eq!(max1, (1.0, 0.0));

        // Deleting one char pulls dead air back to 0.0
        let shrunk = layout_cells("012345678", false, None, 10.0);
        let max2 = max_view(&shrunk, (10.0, 1.0), 1.0);
        assert_eq!(max2, (0.0, 0.0));
        assert_eq!((v1.0.clamp(0.0, max2.0), v1.1.clamp(0.0, max2.1)), (0.0, 0.0));
        assert_eq!(reveal((3.0, 4.0), cbox, (0.0, 1.0)), (0.0, 0.0));
        assert_eq!(reveal((3.0, 4.0), Rect { x: 4.0, y: 4.0, w: 1.0, h: 1.0 }, (10.0, f32::NAN)), (3.0, 0.0));
        // When 0 < room < len, lo > hi and reveal clamps cleanly without panicking
        assert_eq!(reveal((0.0, 0.0), Rect { x: 2.0, y: 3.0, w: 1.0, h: 2.0 }, (0.5, 1.0)), (2.0, 3.0));
    }
}
