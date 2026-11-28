//! A layout oracle, not a text engine: every size is a fixed function of the leaf, so layout
//! goldens never move when a real text measure changes.

use std::collections::HashMap;

use thing_contract::AssetCatalog;
use thing_core::bind::Bound;
use thing_core::layout::{Avail, Constraint, Leaf, Measure};

/// Text is 8 px wide per character and 16 px tall per line (one cell each in Cells); controls
/// have fixed sizes; an Image is its catalog entry's extent (0x0 when missing); a Plot is 0x0.
pub struct FixedMeasure {
    cells: bool,
    extents: HashMap<(String, String), (f32, f32)>,
}

impl FixedMeasure {
    pub fn pixels(catalogs: &[AssetCatalog]) -> Self {
        Self::new(false, catalogs)
    }

    pub fn cells(catalogs: &[AssetCatalog]) -> Self {
        Self::new(true, catalogs)
    }

    fn new(cells: bool, catalogs: &[AssetCatalog]) -> Self {
        let mut extents = HashMap::new();
        for catalog in catalogs {
            for asset in &catalog.assets {
                let key = (catalog.catalog_id.as_str().to_string(), asset.id.clone());
                extents.insert(key, (asset.width.get() as f32, asset.height.get() as f32));
            }
        }
        Self { cells, extents }
    }

    fn text(&self, content: &Bound, wrap: bool, max_lines: Option<u32>, c: &Constraint) -> (f32, f32) {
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

impl Measure for FixedMeasure {
    fn measure(&mut self, leaf: &Leaf, c: Constraint) -> (f32, f32) {
        // Pixels sizes, then the same control in cells: width / 8 and one row.
        let control = |w: f32, h: f32| if self.cells { (w / 8.0, 1.0) } else { (w, h) };
        match leaf {
            Leaf::Text { content, wrap, max_lines, .. } => self.text(content, *wrap, *max_lines, &c),
            Leaf::TextInput { multiline, .. } => control(200.0, if *multiline { 72.0 } else { 24.0 }),
            Leaf::Toggle { .. } => control(40.0, 20.0),
            Leaf::Slider { .. } => control(160.0, 20.0),
            Leaf::Select { .. } => control(160.0, 24.0),
            Leaf::Image { catalog, asset, .. } => {
                let (w, h) = self.extents.get(&(catalog.to_string(), asset.to_string())).copied().unwrap_or((0.0, 0.0));
                if self.cells { (w / 8.0, (h / 16.0).ceil()) } else { (w, h) }
            }
            Leaf::Plot { .. } => (0.0, 0.0),
        }
    }
}
