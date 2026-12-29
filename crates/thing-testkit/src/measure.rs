//! A layout oracle, not a text engine: every size is a fixed function of the leaf, so layout
//! goldens never move when a real text measure changes.

use thing_core::bind::Bound;
use thing_core::text::CellText;
use thing_core::layout::{Avail, CellStyle, Constraint, FontId, Glyph, Leaf, Measure, Run, Stop, TextDir, TextLayout, TextLine, TextRequest, TextRunSpan};

/// Text is 8 px wide per character and 16 px tall per line (one cell each in Cells); controls
/// have fixed sizes; an Image is its bound catalog entry's extent (0x0 when missing).
pub struct FixedMeasure {
    cells: bool,
}

struct Paragraph<'a> {
    start: usize,
    content: &'a str,
    end: usize,
}

fn paragraphs(text: &str) -> Vec<Paragraph<'_>> {
    let mut out = Vec::new();
    let mut from = 0;
    for (idx, _) in text.match_indices('\n') {
        let end = idx + 1;
        if end < text.len() {
            out.push(Paragraph { start: from, content: &text[from..idx], end });
            from = end;
        }
    }
    let rest = &text[from..];
    let content = rest.strip_suffix('\n').unwrap_or(rest);
    out.push(Paragraph { start: from, content, end: text.len() });
    out
}

impl FixedMeasure {
    pub fn pixels() -> Self {
        Self { cells: false }
    }

    pub fn cells() -> Self {
        Self { cells: true }
    }

    fn text_size(&self, content: &Bound, wrap: bool, max_lines: Option<u32>, c: &Constraint) -> (f32, f32) {
        let (cw, ch) = if self.cells { (1.0, 1.0) } else { (8.0, 16.0) };
        let text = match content {
            Bound::Text(text) => text.as_str(),
            _ => "",
        };
        let paras = paragraphs(text);
        let room = c.known[0].map(Avail::Definite).unwrap_or(c.available[0]);
        let (width, lines) = match (wrap, room) {
            (true, Avail::Definite(w)) => {
                let capacity = (w / cw).floor().max(1.0);
                let width = paras
                    .iter()
                    .map(|p| (p.content.chars().count() as f32).min(capacity))
                    .fold(0.0_f32, f32::max);
                let lines = paras
                    .iter()
                    .map(|p| ((p.content.chars().count() as f32) / capacity).ceil().max(1.0))
                    .sum();
                (width, lines)
            }
            (true, Avail::MinContent) => {
                let word = text.split_whitespace().map(|w| w.chars().count()).max().unwrap_or(0) as f32;
                let lines = paras
                    .iter()
                    .map(|p| ((p.content.chars().count() as f32) / word.max(1.0)).ceil().max(1.0))
                    .sum();
                (word, lines)
            }
            _ => {
                let width = paras
                    .iter()
                    .map(|p| p.content.chars().count() as f32)
                    .fold(0.0_f32, f32::max);
                (width, paras.len() as f32)
            }
        };
        let lines = max_lines.map_or(lines, |cap| lines.min(cap as f32));
        (width * cw, lines * ch)
    }
}

struct MeasuredLine {
    text: String,
    source: (u32, u32),
    content_end: u32,
    para_end: Option<u32>,
}

impl FixedMeasure {
    /// The lines a text breaks into at `width`, with their UTF-8 byte ranges in `request.text`:
    /// the chunks `text` sizes its height for, so the measure and the layout of one Text leaf agree.
    fn lines(&self, request: &TextRequest, width: f32) -> Vec<MeasuredLine> {
        let cw = if self.cells { 1.0 } else { 8.0 };
        let capacity = (width / cw).floor().max(1.0) as usize;
        let mut lines = Vec::new();
        for p in paragraphs(request.text) {
            let content_end = (p.start + p.content.len()) as u32;
            let para_end = p.end as u32;
            if request.wrap {
                let chars: Vec<(usize, char)> = p.content.char_indices().collect();
                if chars.is_empty() {
                    lines.push(MeasuredLine {
                        text: String::new(),
                        source: (p.start as u32, para_end),
                        content_end,
                        para_end: Some(para_end),
                    });
                } else {
                    let num_chunks = chars.len().div_ceil(capacity);
                    for (i, chunk) in chars.chunks(capacity).enumerate() {
                        let start = (p.start + chunk[0].0) as u32;
                        let is_last = i + 1 == num_chunks;
                        let end = if is_last {
                            para_end
                        } else {
                            (p.start + chars[(i + 1) * capacity].0) as u32
                        };
                        lines.push(MeasuredLine {
                            text: chunk.iter().map(|&(_, c)| c).collect(),
                            source: (start, end),
                            content_end,
                            para_end: is_last.then_some(para_end),
                        });
                    }
                }
            } else {
                lines.push(MeasuredLine {
                    text: p.content.to_string(),
                    source: (p.start as u32, para_end),
                    content_end,
                    para_end: Some(para_end),
                });
            }
        }
        if let Some(cap) = request.max_lines {
            lines.truncate(cap as usize);
        }
        lines
    }
}

impl Measure for FixedMeasure {
    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        let (cw, height) = if self.cells { (1.0, 1.0) } else { (8.0, 16.0) };
        let lines = self.lines(request, width);
        TextLayout {
            lines: lines
                .into_iter()
                .enumerate()
                .map(|(row, line)| {
                    let stops = if request.geometry {
                        let mut stops: Vec<Stop> = line
                            .text
                            .char_indices()
                            .enumerate()
                            .map(|(col, (rel, _))| Stop { byte: line.source.0 + rel as u32, x: cw * col as f32 })
                            .collect();
                        if let Some(pe) = line.para_end {
                            let end_x = cw * line.text.chars().count() as f32;
                            stops.push(Stop { byte: line.content_end, x: end_x });
                            if pe > line.content_end {
                                stops.push(Stop { byte: pe, x: end_x });
                            }
                        }
                        stops
                    } else {
                        Vec::new()
                    };
                    let spans = if request.geometry && !line.text.is_empty() {
                        vec![TextRunSpan {
                            dir: TextDir::Ltr,
                            byte_range: line.source,
                            x_min: 0.0,
                            x_max: cw * line.text.chars().count() as f32,
                        }]
                    } else {
                        Vec::new()
                    };
                    TextLine {
                        y: row as f32 * height,
                        height,
                        run: if self.cells {
                            Run::Cells { text: CellText::new(&line.text), style: CellStyle::default() }
                        } else {
                            let glyphs = line
                                .text
                                .chars()
                                .enumerate()
                                .map(|(column, c)| Glyph { id: c as u32, x: 8.0 * column as f32, y: 0.0 })
                                .collect();
                            Run::Glyphs { font: FontId(0), size: 16.0, glyphs }
                        },
                        source: line.source,
                        stops,
                        spans,
                    }
                })
                .collect(),
        }
    }

    fn measure(&mut self, leaf: &Leaf, c: Constraint) -> (f32, f32) {
        // Pixels sizes, then the same control in cells: width / 8 and one row.
        let control = |w: f32, h: f32| if self.cells { (w / 8.0, 1.0) } else { (w, h) };
        match leaf {
            Leaf::Text { content, wrap, max_lines, .. } => self.text_size(content, *wrap, *max_lines, &c),
            Leaf::TextInput { multiline, .. } => control(200.0, if *multiline { 72.0 } else { 24.0 }),
            Leaf::Toggle { .. } => control(40.0, 20.0),
            Leaf::Slider { .. } => control(160.0, 20.0),
            Leaf::Select { .. } => control(160.0, 24.0),
            Leaf::Image { asset, .. } => {
                let (w, h) = match asset {
                    Bound::Asset(entry) => (entry.width.get() as f32, entry.height.get() as f32),
                    _ => (0.0, 0.0),
                };
                if self.cells { (w / 8.0, (h / 16.0).ceil()) } else { (w, h) }
            }
        }
    }
}
