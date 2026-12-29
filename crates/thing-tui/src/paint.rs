//! Commands into cells. A cell `(c, r)` is covered by a rect exactly when its centre
//! `(c + 0.5, r + 0.5)` lies in `[x, x + w) x [y, y + h)`, so a fractional coordinate needs no
//! rounding policy. Everything a terminal cannot draw is listed in `representation`.

use thing_contract::Rgba;
use thing_core::layout::{CellStyle, Rect};
use thing_core::render::{FillPaint, RenderIr, RenderOp, TextRunRef};
use thing_core::text::CellText;

use crate::screen::{Cell, Screen};

/// What a frame hands the host beyond cells: the embeds, each the rect, slot kind and slot id of an
/// `Embed` command whose cells were reset to the terminal default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Painted {
    pub embeds: Vec<(Rect, String, String)>,
}

/// How a command reaches a terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Representation {
    Drawn,
    /// Drawn as something else, and what.
    Approximated(&'static str),
}

fn solid_or_first_stop(ir: &RenderIr, fill: FillPaint) -> Option<Rgba> {
    match fill {
        FillPaint::Solid(c) => Some(c),
        FillPaint::Gradient(idx) => ir
            .gradient(idx)
            .and_then(|g| ir.stops(g.stops))
            .and_then(|stops| stops.first())
            .map(|stop| stop.color),
    }
}

/// The not-representable table: what a terminal cannot draw of each op, and what it draws
/// instead. An exhaustive match, so a new op fails to compile until it has a row.
pub fn representation(ir: &RenderIr, op: &RenderOp) -> Representation {
    let _ = ir;
    use Representation::{Approximated, Drawn};
    match op {
        RenderOp::FillRect { shadow: Some(_), .. } => Approximated("drop shadow ignored in terminal"),
        RenderOp::FillRect { fill: FillPaint::Gradient(_), .. } => Approximated("gradient approximated by first stop"),
        RenderOp::FillRect { radii, .. } if radii.any_positive() => Approximated("corner radius ignored: a square block of cells"),
        RenderOp::FillRect { .. } => Drawn,
        RenderOp::StrokeRect { shadow: Some(_), .. } => Approximated("drop shadow ignored in terminal"),
        RenderOp::StrokeRect { fill: FillPaint::Gradient(_), .. } => Approximated("gradient approximated by first stop"),
        RenderOp::StrokeRect { width, .. } if *width > 1.0 => Approximated("stroke width ignored: one light line"),
        RenderOp::StrokeRect { radii, .. } if !radii.is_uniform() => Approximated("asymmetric corner radii approximated"),
        RenderOp::StrokeRect { .. } => Drawn,
        RenderOp::Text { run: TextRunRef::Glyphs { .. }, .. } => Approximated("a shaped glyph run has no cell form: nothing is drawn"),
        RenderOp::Text { shadow: Some(_), .. } => Approximated("drop shadow ignored in terminal"),
        RenderOp::Text { .. } => Drawn,
        RenderOp::Image { .. } => Approximated("pixels are not drawn: a shaded block with the alt text on its first row"),
        RenderOp::ClipPush { radii, .. } if radii.any_positive() => Approximated("clip radius ignored: a rectangle of cells"),
        RenderOp::ClipPush { .. } => Drawn,
        RenderOp::ClipPop => Drawn,
        RenderOp::Polyline { .. } => Approximated("braille dots, two by four to a cell; width ignored"),
        RenderOp::Polygon { fill: FillPaint::Gradient(_), .. } => Approximated("the cells whose centre is inside, as first gradient stop"),
        RenderOp::Polygon { .. } => Approximated("the cells whose centre is inside, as background"),
        RenderOp::Embed { .. } => Drawn,
        RenderOp::Path { .. } => Approximated("vector path ignored in terminal"),
        RenderOp::TransformPush { .. } => Approximated("2d transform push ignored in terminal"),
        RenderOp::TransformPop => Approximated("2d transform pop ignored in terminal"),
        RenderOp::OpacityPush { .. } => Approximated("opacity push ignored in terminal"),
        RenderOp::OpacityPop => Approximated("opacity pop ignored in terminal"),
    }
}

/// Paint `ir` in order onto `screen`, which keeps what it held where nothing is drawn.
pub fn paint(ir: &RenderIr, screen: &mut Screen) -> Painted {
    let whole = Span { c0: 0, c1: screen.cols as i64, r0: 0, r1: screen.rows as i64 };
    let mut canvas = Canvas { screen, clips: vec![whole], painted: Painted::default() };
    for op in &ir.ops {
        canvas.op(ir, op);
    }
    canvas.painted
}

/// A half-open block of cells.
#[derive(Clone, Copy, Debug)]
struct Span {
    c0: i64,
    c1: i64,
    r0: i64,
    r1: i64,
}

impl Span {
    fn meet(self, o: Span) -> Span {
        let (c0, r0) = (self.c0.max(o.c0), self.r0.max(o.r0));
        Span { c0, c1: self.c1.min(o.c1).max(c0), r0, r1: self.r1.min(o.r1).max(r0) }
    }

    fn empty(self) -> bool {
        self.c1 <= self.c0 || self.r1 <= self.r0
    }

    fn has(self, c: i64, r: i64) -> bool {
        (self.c0..self.c1).contains(&c) && (self.r0..self.r1).contains(&r)
    }
}

/// The cells `[lo, lo + len)` covers along one axis: those whose centre lies inside.
fn cells(lo: f32, len: f32) -> (i64, i64) {
    const FAR: f32 = 1.0e6;
    if !lo.is_finite() || !len.is_finite() {
        return (0, 0);
    }
    let from = (lo.clamp(-FAR, FAR) - 0.5).ceil() as i64;
    let to = ((lo + len).clamp(-FAR, FAR) - 0.5).ceil() as i64;
    (from, to.max(from))
}

fn span_of(rect: &Rect) -> Span {
    let ((c0, c1), (r0, r1)) = (cells(rect.x, rect.w), cells(rect.y, rect.h));
    Span { c0, c1, r0, r1 }
}

/// `src` over `base` (black where the terminal's own default shows: it is not known).
fn over(src: &Rgba, base: Option<&Rgba>) -> Rgba {
    if src.a == 255 {
        return src.clone();
    }
    let (a, black) = (u32::from(src.a), Rgba { r: 0, g: 0, b: 0, a: 255 });
    let base = base.unwrap_or(&black);
    let mix = |s: u8, b: u8| ((u32::from(s) * a + u32::from(b) * (255 - a) + 127) / 255) as u8;
    Rgba { r: mix(src.r, base.r), g: mix(src.g, base.g), b: mix(src.b, base.b), a: 255 }
}

struct Canvas<'a> {
    screen: &'a mut Screen,
    clips: Vec<Span>,
    painted: Painted,
}

impl Canvas<'_> {
    fn clip(&self) -> Span {
        *self.clips.last().expect("the screen is always a clip")
    }

    /// Whether `(c, r)` may be written: inside the clip, and not half of a wide cluster whose other
    /// half the clip does not hold (that half would be corrupted, so the cluster is left whole).
    fn free(&self, c: i64, r: i64) -> bool {
        let clip = self.clip();
        if !clip.has(c, r) {
            return false;
        }
        let (lead, width) = self.screen.unit(c as usize, r as usize);
        lead as i64 >= clip.c0 && (lead + width) as i64 <= clip.c1
    }

    fn op(&mut self, ir: &RenderIr, op: &RenderOp) {
        match op {
            RenderOp::FillRect { rect, fill, .. } => {
                if let Some(color) = solid_or_first_stop(ir, *fill) {
                    self.fill(span_of(rect), &color);
                }
            }
            RenderOp::StrokeRect { rect, radii, fill, .. } => {
                if let Some(color) = solid_or_first_stop(ir, *fill) {
                    self.stroke(span_of(rect), radii.any_positive(), &color);
                }
            }
            RenderOp::Text { origin, run: TextRunRef::Cells { text, style }, color, .. } => {
                if let Some(cell_text) = ir.cell_text(*text) {
                    let (col, row) = (cells(origin.0, 1.0).0, cells(origin.1, 1.0).0);
                    self.clusters(row, col, cell_text, i64::MAX, Some(color), *style);
                }
            }
            RenderOp::Text { .. } => {}
            RenderOp::Image { rect, alt, .. } => {
                let alt_str = ir.str(*alt).unwrap_or("");
                self.image(span_of(rect), alt_str);
            }
            RenderOp::ClipPush { rect, .. } => {
                let clip = self.clip().meet(span_of(rect));
                self.clips.push(clip);
            }
            RenderOp::ClipPop => {
                if self.clips.len() > 1 {
                    self.clips.pop();
                }
            }
            RenderOp::Polyline { points, color, .. } => {
                if let Some(pts) = ir.points(*points) {
                    self.polyline(pts, color);
                }
            }
            RenderOp::Polygon { points, fill } => {
                if let (Some(pts), Some(color)) = (ir.points(*points), solid_or_first_stop(ir, *fill)) {
                    self.polygon(pts, &color);
                }
            }
            RenderOp::Embed { rect, slot_kind, slot_id } => {
                let area = span_of(rect).meet(self.clip());
                for r in area.r0..area.r1 {
                    for c in area.c0..area.c1 {
                        if !self.free(c, r) {
                            continue;
                        }
                        self.screen.blank_unit(c as usize, r as usize);
                        *self.screen.at(c as usize, r as usize) = Cell::blank();
                    }
                }
                let kind = ir.str(*slot_kind).unwrap_or("").to_string();
                let id = ir.str(*slot_id).unwrap_or("").to_string();
                self.painted.embeds.push((*rect, kind, id));
            }
            RenderOp::Path { .. }
            | RenderOp::TransformPush { .. }
            | RenderOp::TransformPop
            | RenderOp::OpacityPush { .. }
            | RenderOp::OpacityPop => {}
        }
    }

    /// Put one narrow glyph at `(c, r)` if the clip lets it. `fg` composites onto the cell's bg.
    fn put(&mut self, c: i64, r: i64, glyph: &str, fg: Option<&Rgba>) {
        if !self.free(c, r) {
            return;
        }
        let (c, r) = (c as usize, r as usize);
        self.screen.blank_unit(c, r);
        let cell = self.screen.at(c, r);
        cell.glyph = glyph.to_string();
        cell.fg = fg.map(|color| over(color, cell.bg.as_ref()));
    }

    /// Give every wide cluster touched by the `covered` cells of row `r` the colour over its own
    /// bg, once. A wide cluster has one background: a terminal cannot colour its halves apart.
    fn tint(&mut self, r: i64, covered: impl Fn(i64) -> bool, color: &Rgba) {
        if color.a == 0 {
            return;
        }
        let clip = self.clip();
        let row = r as usize;
        let mut c = clip.c0;
        while c < clip.c1 {
            if covered(c) {
                let (lead, width) = self.screen.unit(c as usize, row);
                if (lead as i64) < clip.c0 || (lead + width) as i64 > clip.c1 {
                    c = (lead + width) as i64;
                    continue;
                }
                let bg = over(color, self.screen.at(lead, row).bg.as_ref());
                for i in lead..lead + width {
                    self.screen.at(i, row).bg = Some(bg.clone());
                }
                c = (lead + width) as i64;
            } else {
                c += 1;
            }
        }
    }

    fn fill(&mut self, rect: Span, color: &Rgba) {
        let area = rect.meet(self.clip());
        if area.empty() {
            return;
        }
        if color.a == 255 {
            for r in area.r0..area.r1 {
                for c in area.c0..area.c1 {
                    if !self.free(c, r) {
                        continue;
                    }
                    self.screen.blank_unit(c as usize, r as usize);
                    self.screen.at(c as usize, r as usize).bg = Some(color.clone());
                }
            }
        } else {
            for r in area.r0..area.r1 {
                self.tint(r, |c| (area.c0..area.c1).contains(&c), color);
            }
        }
    }

    fn stroke(&mut self, rect: Span, round: bool, color: &Rgba) {
        if rect.empty() {
            return;
        }
        let fg = Some(color);
        let (last_c, last_r) = (rect.c1 - 1, rect.r1 - 1);
        if rect.r1 - rect.r0 == 1 {
            self.put(rect.c0, rect.r0, "[", fg);
            if last_c > rect.c0 {
                self.put(last_c, rect.r0, "]", fg);
            }
            return;
        }
        let area = rect.meet(self.clip());
        if rect.c1 - rect.c0 == 1 {
            for r in area.r0..area.r1 {
                self.put(rect.c0, r, "\u{2502}", fg);
            }
            return;
        }
        let (tl, tr, bl, br) = if round { ("\u{256d}", "\u{256e}", "\u{2570}", "\u{256f}") } else { ("\u{250c}", "\u{2510}", "\u{2514}", "\u{2518}") };
        for c in area.c0..area.c1 {
            let (top, bottom) = if c == rect.c0 {
                (tl, bl)
            } else if c == last_c {
                (tr, br)
            } else {
                ("\u{2500}", "\u{2500}")
            };
            self.put(c, rect.r0, top, fg);
            self.put(c, last_r, bottom, fg);
        }
        for r in area.r0.max(rect.r0 + 1)..area.r1.min(last_r) {
            self.put(rect.c0, r, "\u{2502}", fg);
            self.put(last_c, r, "\u{2502}", fg);
        }
    }

    /// The clusters of `text` along row `row` from column `col`, within `limit` columns of it. A
    /// cluster the clip or the screen does not wholly hold writes spaces in the cells it does.
    fn clusters(&mut self, row: i64, col: i64, text: &CellText, limit: i64, fg: Option<&Rgba>, style: CellStyle) {
        let clip = self.clip();
        if row < clip.r0 || row >= clip.r1 {
            return;
        }
        let mut at = col;
        for (cluster, width) in text.clusters() {
            let width = i64::from(width);
            if at - col + width > limit || at >= clip.c1 {
                break;
            }
            let r = row as usize;
            if at >= clip.c0 && at + width <= clip.c1 && (at..at + width).all(|c| self.free(c, row)) {
                for i in 0..width {
                    self.screen.blank_unit((at + i) as usize, r);
                }
                let bg = self.screen.at(at as usize, r).bg.clone();
                let fg = fg.map(|color| over(color, bg.as_ref()));
                for i in 0..width {
                    let cell = self.screen.at((at + i) as usize, r);
                    cell.glyph = if i == 0 { cluster.to_string() } else { String::new() };
                    cell.width = if i == 0 { width as u8 } else { 0 };
                    cell.fg = fg.clone();
                    cell.bg = bg.clone();
                    cell.style = style;
                }
            } else {
                for c in at.max(clip.c0)..(at + width).min(clip.c1) {
                    self.put(c, row, " ", None);
                }
            }
            at += width;
        }
    }

    fn image(&mut self, rect: Span, alt: &str) {
        let area = rect.meet(self.clip());
        for r in area.r0..area.r1 {
            for c in area.c0..area.c1 {
                self.put(c, r, "\u{2591}", None);
            }
        }
        if !rect.empty() {
            self.clusters(rect.r0, rect.c0, &CellText::new(alt), rect.c1 - rect.c0, None, CellStyle::default());
        }
    }

    /// Light one dot of the braille cell holding dot-space `(x, y)` (2 x 4 dots to a cell).
    fn dot(&mut self, x: i64, y: i64, color: &Rgba) {
        const BITS: [[u32; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
        let (c, r) = (x.div_euclid(2), y.div_euclid(4));
        if !self.free(c, r) {
            return;
        }
        let bit = BITS[x.rem_euclid(2) as usize][y.rem_euclid(4) as usize];
        let held = {
            let mut chars = self.screen.at(c as usize, r as usize).glyph.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) if ('\u{2800}'..='\u{28ff}').contains(&ch) => ch as u32 - 0x2800,
                _ => 0,
            }
        };
        let glyph = char::from_u32(0x2800 | held | bit).expect("braille block").to_string();
        self.put(c, r, &glyph, Some(color));
    }

    fn polyline(&mut self, points: &[(f32, f32)], color: &Rgba) {
        const FAR: f32 = 1.0e4;
        let dots: Vec<(i64, i64)> = points
            .iter()
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .map(|&(x, y)| ((x.clamp(-FAR, FAR) * 2.0).floor() as i64, (y.clamp(-FAR, FAR) * 4.0).floor() as i64))
            .collect();
        match dots.as_slice() {
            [] => {}
            [(x, y)] => self.dot(*x, *y, color),
            _ => {
                for pair in dots.windows(2) {
                    self.segment(pair[0], pair[1], color);
                }
            }
        }
    }

    /// Bresenham between two dots, both included.
    fn segment(&mut self, (mut x, mut y): (i64, i64), (x1, y1): (i64, i64), color: &Rgba) {
        let (dx, dy) = ((x1 - x).abs(), -(y1 - y).abs());
        let (sx, sy) = (if x < x1 { 1 } else { -1 }, if y < y1 { 1 } else { -1 });
        let mut error = dx + dy;
        loop {
            self.dot(x, y, color);
            if (x, y) == (x1, y1) {
                return;
            }
            let doubled = 2 * error;
            if doubled >= dy {
                error += dy;
                x += sx;
            }
            if doubled <= dx {
                error += dx;
                y += sy;
            }
        }
    }

    /// Even-odd fill of the cells whose centre is inside, as background.
    fn polygon(&mut self, points: &[(f32, f32)], color: &Rgba) {
        if points.len() < 3 || points.iter().any(|(x, y)| !x.is_finite() || !y.is_finite()) {
            return;
        }
        let clip = self.clip();
        for r in clip.r0..clip.r1 {
            let y = r as f32 + 0.5;
            let mut crossings: Vec<f32> = Vec::new();
            for (i, &(px, py)) in points.iter().enumerate() {
                let (qx, qy) = points[(i + 1) % points.len()];
                if (py <= y) != (qy <= y) {
                    crossings.push(px + (y - py) * (qx - px) / (qy - py));
                }
            }
            crossings.sort_by(f32::total_cmp);
            let spans: Vec<(i64, i64)> = crossings.chunks_exact(2).map(|pair| cells(pair[0], pair[1] - pair[0])).collect();
            self.tint(r, |c| spans.iter().any(|&(from, to)| (from..to).contains(&c)), color);
        }
    }
}
