//! The Cells text engine: `CellText` is the one constructor of terminal text and `CellMeasure` the
//! one `Measure` for Cells. Every width and every break a cell backend advances by is decided
//! here, per extended grapheme cluster, and no backend computes either.
//!
//! Order is sanitize, then segment and measure: the text is cleaned once (controls become U+FFFD,
//! zero-width clusters are dropped while coalescing non-RI extensions across dropped boundaries)
//! and `emit` builds `CellText` directly from those kept clusters, so every width and break is
//! owned once and every emitted cluster re-segments to itself.
//!
//! Breaking is CSS `white-space: pre-wrap` with `overflow-wrap: break-word`: mandatory breaks
//! always break, soft breaks are UAX #14 Allowed positions on a cluster boundary, trailing spaces
//! at a soft break hang (are not emitted), and an unbreakable segment wider than the line breaks
//! between clusters. A line takes at least one cluster, so at width 0 every cluster sits on its
//! own line. Text is laid out in logical order; bidi reordering is Pixels-only.

use unicode_linebreak::{BreakOpportunity, linebreaks};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::bind::Bound;
use crate::layout::{Avail, CELL_PX, CellStyle, Constraint, Leaf, Measure, Run, Stop, TextDir, TextLayout, TextLine, TextRequest, TextRunSpan};

/// The tab stop, in columns (CSS `tab-size: 8`).
const TAB: u32 = 8;

/// Terminal text: a string with one width per extended grapheme cluster, free of control
/// characters and of zero-width clusters, whose clusters re-segment to themselves. A document
/// never writes an escape code into a terminal because no other constructor exists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CellText {
    text: String,
    /// The end byte offset and the width in cells of each cluster, in order.
    clusters: Vec<(u32, u8)>,
}

impl CellText {
    /// One line of terminal text. Tabs stop at multiples of 8 columns from the start of `text`;
    /// every control character, line terminators included, becomes U+FFFD (width 1); a cluster
    /// without width is dropped.
    pub fn new(text: &str) -> Self {
        let cleaned = clean(text);
        emit(&atoms(&cleaned, 0))
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Each cluster with its width in cells.
    pub fn clusters(&self) -> impl Iterator<Item = (&str, u8)> {
        let mut start = 0;
        self.clusters.iter().map(move |&(end, width)| {
            let cluster = &self.text[start as usize..end as usize];
            start = end as usize;
            (cluster, width)
        })
    }

    /// The width of the line in cells: the sum of its cluster widths.
    pub fn width(&self) -> u32 {
        self.clusters.iter().map(|&(_, w)| u32::from(w)).sum()
    }
}

/// One kept cluster of a paragraph and whether a soft break may precede it. A tab is an atom of
/// its own: its width is decided where it falls in a line.
struct Atom<'a> {
    text: &'a str,
    width: u8,
    tab: bool,
    space: bool,
    open: bool,
    orig_start: u32,
    orig_end: u32,
}

impl Atom<'_> {
    /// The columns this atom takes when it starts at `column` of its line.
    fn cols(&self, column: u32) -> u32 {
        if self.tab { TAB - column % TAB } else { u32::from(self.width) }
    }
}

fn is_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

struct CleanEntry {
    start: usize,
    end: usize,
    open: bool,
    orig_start: u32,
    orig_end: u32,
}

struct Cleaned {
    buf: String,
    entries: Vec<CleanEntry>,
}

/// Sanitize each source extended-grapheme cluster without re-segmenting across dropped zero-width
/// clusters: every control (a tab excepted) becomes U+FFFD and every zero-width cluster is dropped
/// (its soft-break opportunity rides on the next kept cluster). A following cluster coalesces into
/// the previous kept one when separated by a dropped cluster and concatenating them forms one
/// extended grapheme cluster (e.g. a modifier or ZWJ sequence across a dropped bidi control), never
/// pairing Regional Indicators across a dropped boundary.
fn is_ri_cluster(s: &str) -> bool {
    s.chars().any(|c| ('\u{1f1e6}'..='\u{1f1ff}').contains(&c))
}

fn clean(paragraph: &str) -> Cleaned {
    let mut open = vec![false; paragraph.len() + 1];
    for (at, kind) in linebreaks(paragraph) {
        if kind == BreakOpportunity::Allowed {
            open[at] = true;
        }
    }
    let mut buf = String::with_capacity(paragraph.len());
    let mut entries: Vec<CleanEntry> = Vec::new();
    let (mut pending, mut dropped) = (false, false);
    for (start, cluster) in paragraph.grapheme_indices(true) {
        let orig_end = (start + cluster.len()) as u32;
        let here = open[start] || pending;
        pending = false;
        let first = cluster.chars().next().expect("a cluster has a scalar");
        let piece = if cluster == "\t" {
            "\t"
        } else if first.is_control() || is_terminator(first) {
            "\u{fffd}"
        } else if cluster.width() == 0 {
            pending = here;
            dropped = true;
            continue;
        } else {
            cluster
        };

        let merged = if dropped {
            if let Some(prev) = entries.last_mut() {
                let prev_slice = &buf[prev.start..prev.end];
                if !(is_ri_cluster(prev_slice) && is_ri_cluster(piece)) {
                    buf.push_str(piece);
                    let combined = &buf[prev.start..];
                    if combined.graphemes(true).count() == 1 {
                        prev.end = buf.len();
                        prev.orig_end = orig_end;
                        true
                    } else {
                        buf.truncate(prev.end);
                        false
                    }
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };

        if !merged {
            let buf_start = buf.len();
            buf.push_str(piece);
            entries.push(CleanEntry {
                start: buf_start,
                end: buf.len(),
                open: here,
                orig_start: start as u32,
                orig_end,
            });
            dropped = false;
        }
    }
    if let Some(first) = entries.first_mut() {
        first.open = false;
    }
    Cleaned { buf, entries }
}

/// The clusters of cleaned text, carrying their byte ranges in the original text.
fn atoms(cleaned: &Cleaned, base: usize) -> Vec<Atom<'_>> {
    cleaned
        .entries
        .iter()
        .map(|entry| {
            let cluster = &cleaned.buf[entry.start..entry.end];
            let tab = cluster == "\t";
            Atom {
                text: cluster,
                width: if tab { 0 } else { cluster.width().min(255) as u8 },
                tab,
                space: tab || cluster == " ",
                open: entry.open,
                orig_start: base as u32 + entry.orig_start,
                orig_end: base as u32 + entry.orig_end,
            }
        })
        .collect()
}

/// One line as terminal text: tabs become spaces to the next stop from the line's start, and each
/// kept atom carries the cluster and width already decided by `clean`.
fn emit(line: &[Atom]) -> CellText {
    let mut out = CellText::default();
    let mut column = 0;
    for atom in line {
        let cols = atom.cols(column);
        if atom.tab {
            for _ in 0..cols {
                out.text.push(' ');
                out.clusters.push((out.text.len() as u32, 1));
            }
        } else {
            out.text.push_str(atom.text);
            out.clusters.push((out.text.len() as u32, atom.width));
        }
        column += cols;
    }
    out
}

struct Paragraph<'a> {
    start: usize,
    content: &'a str,
    end: usize,
}

/// The paragraphs of `text`: the pieces between mandatory breaks, terminators removed, carrying
/// their full span in `text` (the terminator included). A final terminator ends the last line and
/// starts no empty one.
fn paragraphs(text: &str) -> Vec<Paragraph<'_>> {
    let mut out = Vec::new();
    let mut from = 0;
    for (at, kind) in linebreaks(text) {
        if kind == BreakOpportunity::Mandatory && at < text.len() {
            out.push(Paragraph { start: from, content: strip_terminator(&text[from..at]), end: at });
            from = at;
        }
    }
    out.push(Paragraph { start: from, content: strip_terminator(&text[from..]), end: text.len() });
    out
}

fn strip_terminator(piece: &str) -> &str {
    match piece.graphemes(true).next_back() {
        Some(last) if last.chars().any(is_terminator) => &piece[..piece.len() - last.len()],
        _ => piece,
    }
}

struct BrokenLine {
    text: CellText,
    source: (u32, u32),
    stops: Vec<Stop>,
}

fn stops_for_line(
    boundaries: &[u32],
    cursor: &mut usize,
    line: &[Atom],
    source_start: u32,
    source_end: u32,
    include_end: bool,
) -> Vec<Stop> {
    while *cursor < boundaries.len() && boundaries[*cursor] < source_start {
        *cursor += 1;
    }
    let mut stops = Vec::new();
    let mut ai = 0usize;
    let mut col = 0u32;
    for &b in &boundaries[*cursor..] {
        if b > source_end || (!include_end && b == source_end) {
            break;
        }
        while ai < line.len() && line[ai].orig_end <= b {
            col += line[ai].cols(col);
            ai += 1;
        }
        let x = if ai < line.len() && b > line[ai].orig_start {
            col + line[ai].cols(col)
        } else {
            col
        };
        stops.push(Stop { byte: b, x: x as f32 });
    }
    stops
}

/// The lines of `text` at `cols` columns. `wrap` off breaks at mandatory breaks only.
fn break_lines(text: &str, wrap: bool, max_lines: Option<u32>, cols: u32, geometry: bool) -> Vec<BrokenLine> {
    let cap = max_lines.map_or(usize::MAX, |n| n as usize);
    let boundaries: Vec<u32> = if geometry {
        text.grapheme_indices(true).map(|(i, _)| i as u32).chain(std::iter::once(text.len() as u32)).collect()
    } else {
        Vec::new()
    };
    let mut b_cursor = 0usize;
    let mut lines = Vec::new();
    for paragraph in paragraphs(text) {
        let cleaned = clean(paragraph.content);
        let atoms = atoms(&cleaned, paragraph.start);
        let mut start = 0;
        loop {
            if lines.len() >= cap {
                return lines;
            }
            let end = if wrap { fit(&atoms, start, cols) } else { atoms.len() };
            let mut line = &atoms[start..end];
            if end < atoms.len() && line.iter().any(|a| !a.space) {
                // A soft break: the spaces before it hang.
                while let Some((last, rest)) = line.split_last() {
                    if !last.space {
                        break;
                    }
                    line = rest;
                }
            }
            let source_start = if start == 0 { paragraph.start as u32 } else { atoms[start].orig_start };
            let include_end = end >= atoms.len();
            let source_end = if include_end { paragraph.end as u32 } else { atoms[end].orig_start };
            let stops = if geometry {
                stops_for_line(&boundaries, &mut b_cursor, line, source_start, source_end, include_end)
            } else {
                Vec::new()
            };
            lines.push(BrokenLine { text: emit(line), source: (source_start, source_end), stops });
            if include_end {
                break;
            }
            start = end;
        }
    }
    lines
}

/// Where the line that starts at `start` ends: the last soft break that fits, else the last
/// cluster that fits, else (a cluster wider than the room) just that cluster. Spaces hang: they
/// never overflow a line.
fn fit(atoms: &[Atom], start: usize, cols: u32) -> usize {
    let (mut width, mut shown) = (0u32, 0u32);
    let mut candidate = None;
    for (i, atom) in atoms.iter().enumerate().skip(start) {
        if atom.open && i > start {
            candidate = Some(i);
        }
        width += atom.cols(width);
        if !atom.space {
            shown = width;
            if shown > cols && i > start {
                return candidate.unwrap_or(i);
            }
        }
    }
    atoms.len()
}

/// The widest unbreakable segment, trailing spaces excluded.
fn longest_segment(text: &str) -> u32 {
    let mut widest = 0;
    for paragraph in paragraphs(text) {
        let cleaned = clean(paragraph.content);
        let (mut column, mut from, mut shown) = (0, 0, 0);
        for atom in atoms(&cleaned, paragraph.start) {
            if atom.open {
                widest = widest.max(shown - from);
                (from, shown) = (column, column);
            }
            column += atom.cols(column);
            if !atom.space {
                shown = column;
            }
        }
        widest = widest.max(shown - from);
    }
    widest
}

fn lines_for(text: &str, wrap: bool, max_lines: Option<u32>, room: Avail, geometry: bool) -> Vec<BrokenLine> {
    let cols = match room {
        // `as` saturates: negative and NaN are 0, huge is u32::MAX.
        Avail::Definite(w) if wrap => w.floor() as u32,
        _ => u32::MAX,
    };
    break_lines(text, wrap, max_lines, cols, geometry)
}

/// The shipped Cells engine: text by cluster width and UAX #14, controls at fixed cell sizes.
#[derive(Clone, Copy, Debug, Default)]
pub struct CellMeasure;

impl Measure for CellMeasure {
    fn measure(&mut self, leaf: &Leaf, c: Constraint) -> (f32, f32) {
        match leaf {
            Leaf::Text { content, wrap, max_lines, .. } => {
                let text = match content {
                    Bound::Text(text) => text.as_str(),
                    _ => "",
                };
                let room = c.known[0].map(Avail::Definite).unwrap_or(c.available[0]);
                if *wrap && room == Avail::MinContent {
                    let rows = lines_for(text, true, *max_lines, Avail::MaxContent, false).len();
                    return (longest_segment(text) as f32, rows as f32);
                }
                let lines = lines_for(text, *wrap, *max_lines, room, false);
                (lines.iter().map(|line| line.text.width()).max().unwrap_or(0) as f32, lines.len() as f32)
            }
            Leaf::TextInput { multiline, .. } => (25.0, if *multiline { 3.0 } else { 1.0 }),
            Leaf::Toggle { .. } => (5.0, 1.0),
            Leaf::Slider { .. } => (20.0, 1.0),
            Leaf::Select { .. } => (20.0, 1.0),
            Leaf::Image { asset, .. } => match asset {
                Bound::Asset(entry) => ((entry.width.get() as f32 / CELL_PX.0).ceil(), (entry.height.get() as f32 / CELL_PX.1).ceil()),
                _ => (0.0, 0.0),
            },
        }
    }

    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        let lines = lines_for(request.text, request.wrap, request.max_lines, Avail::Definite(width), request.geometry);
        TextLayout {
            lines: lines
                .into_iter()
                .enumerate()
                .map(|(row, line)| {
                    let width = line.text.width();
                    let spans = if request.geometry && width > 0 {
                        vec![TextRunSpan { dir: TextDir::Ltr, byte_range: line.source, x_min: 0.0, x_max: width as f32 }]
                    } else {
                        Vec::new()
                    };
                    TextLine {
                        y: row as f32,
                        height: 1.0,
                        run: Run::Cells { text: line.text, style: CellStyle::default() },
                        source: line.source,
                        stops: line.stops,
                        spans,
                    }
                })
                .collect(),
        }
    }
}
