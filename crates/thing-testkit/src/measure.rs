//! A layout oracle, not a text engine: every size is a fixed function of the leaf, so layout
//! goldens never move when a real text measure changes.

use thing_core::bind::Bound;
use thing_core::layout::{Avail, CellStyle, Constraint, FontId, Glyph, Leaf, Measure, Run, TextLayout, TextLine, TextRequest};

/// Text is 8 px wide per character and 16 px tall per line (one cell each in Cells); controls
/// have fixed sizes; an Image is its bound catalog entry's extent (0x0 when missing); a Plot is 0x0.
pub struct FixedMeasure {
    cells: bool,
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
        let chars = text.chars().count() as f32;
        let room = c.known[0].map(Avail::Definite).unwrap_or(c.available[0]);
        let (width, lines) = match (wrap, room) {
            (true, Avail::Definite(w)) => {
                let capacity = (w / cw).floor().max(1.0);
                (chars.min(capacity), (chars / capacity).ceil().max(1.0))
            }
            (true, Avail::MinContent) => {
                let word = text.split_whitespace().map(|w| w.chars().count()).max().unwrap_or(0) as f32;
                (word, (chars / word.max(1.0)).ceil().max(1.0))
            }
            _ => (chars, 1.0),
        };
        let lines = max_lines.map_or(lines, |cap| lines.min(cap as f32));
        (width * cw, lines * ch)
    }
}

impl FixedMeasure {
    /// The lines a text breaks into at `width`: the chunks `text` sizes its height for, so the
    /// measure and the layout of one Text leaf agree.
    fn lines(&self, request: &TextRequest, width: f32) -> Vec<String> {
        let cw = if self.cells { 1.0 } else { 8.0 };
        let chars: Vec<char> = request.text.chars().collect();
        let capacity = (width / cw).floor().max(1.0) as usize;
        let mut lines: Vec<String> = if request.wrap {
            chars.chunks(capacity).map(|chunk| chunk.iter().collect()).collect()
        } else {
            vec![request.text.to_string()]
        };
        if lines.is_empty() {
            lines.push(String::new());
        }
        if let Some(cap) = request.max_lines {
            lines.truncate(cap as usize);
        }
        lines
    }
}

impl Measure for FixedMeasure {
    fn text(&mut self, request: &TextRequest, width: f32) -> TextLayout {
        let height = if self.cells { 1.0 } else { 16.0 };
        let lines = self.lines(request, width);
        TextLayout {
            lines: lines
                .into_iter()
                .enumerate()
                .map(|(row, line)| TextLine {
                    y: row as f32 * height,
                    height,
                    run: if self.cells {
                        Run::Cells { text: line, style: CellStyle::default() }
                    } else {
                        let glyphs = line
                            .chars()
                            .enumerate()
                            .map(|(column, c)| Glyph { id: c as u32, x: 8.0 * column as f32, y: 0.0 })
                            .collect();
                        Run::Glyphs { font: FontId(0), size: 16.0, glyphs }
                    },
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
            Leaf::Plot { .. } => (0.0, 0.0),
        }
    }
}
