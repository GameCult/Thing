//! Scroll positions: runtime state, never a layout input. Input writes them here and render reads
//! them here, both through the one `clamp`.

use std::collections::HashMap;

use crate::layout::{LaidNode, Rect};

/// `offset` held within `[0, max_scroll]` on each axis; a NaN offset is 0, and an axis that
/// cannot scroll holds 0.
pub fn clamp(offset: (f32, f32), max_scroll: (f32, f32)) -> (f32, f32) {
    let axis = |v: f32, max: f32| if v.is_nan() || !(max > 0.0 && max.is_finite()) { 0.0 } else { v.clamp(0.0, max) };
    (axis(offset.0, max_scroll.0), axis(offset.1, max_scroll.1))
}

/// Geometry of a single scrollbar axis in logical px (with `max_scroll` in device px matching `ScrollOffsets`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarBar {
    pub vertical: bool,
    pub track_rect: Rect,
    pub thumb_rect: Rect,
    pub track_origin: f32,
    pub track_span: f32,
    pub thumb_origin: f32,
    pub thumb_span: f32,
    pub max_scroll: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ScrollbarGeometry {
    pub vertical: Option<ScrollbarBar>,
    pub horizontal: Option<ScrollbarBar>,
}

const MIN_THUMB_SPAN: f32 = 20.0;

/// A thumb along one axis: the track starts at `start` and is `track` long, the content reaches
/// `max` past it, and the view is `offset` in. Returns the thumb's start and length.
pub fn thumb_span(start: f32, track: f32, max: f32, offset: f32) -> (f32, f32) {
    let length = (track * track / (track + max)).max(MIN_THUMB_SPAN.min(track));
    (start + (track - length) * offset / max, length)
}

/// Compute logical-px scrollbar track and thumb geometry for a scroll container from its
/// logical padding box, device-px padding span, device-px `max_scroll`, device-px `offset`,
/// logical scrollbar thickness, and device scale `k`.
pub fn scrollbar_geometry(
    padding_logical: Rect,
    padding_dev_span: (f32, f32),
    max_scroll: (f32, f32),
    offset_dev: (f32, f32),
    thickness_logical: f32,
    k: f32,
) -> ScrollbarGeometry {
    if !(padding_logical.w > 0.0
        && padding_logical.h > 0.0
        && padding_dev_span.0 > 0.0
        && padding_dev_span.1 > 0.0
        && thickness_logical > 0.0
        && thickness_logical.is_finite()
        && k > 0.0
        && k.is_finite())
    {
        return ScrollbarGeometry::default();
    }
    let v_max = (max_scroll.1 > 0.0 && max_scroll.1.is_finite())
        .then_some(max_scroll.1 / k)
        .filter(|&max_logical| max_logical > 0.0 && max_logical.is_finite());
    let h_max = (max_scroll.0 > 0.0 && max_scroll.0.is_finite())
        .then_some(max_scroll.0 / k)
        .filter(|&max_logical| max_logical > 0.0 && max_logical.is_finite());
    let both_active = v_max.is_some() && h_max.is_some();
    let v_track_span = if both_active { (padding_logical.h - thickness_logical).max(0.0) } else { padding_logical.h };
    let h_track_span = if both_active { (padding_logical.w - thickness_logical).max(0.0) } else { padding_logical.w };

    let vertical = v_max.map(|max_logical| {
        let (thumb_y, thumb_h) = thumb_span(padding_logical.y, v_track_span, max_logical, offset_dev.1 / k);
        let track_x = padding_logical.x + padding_logical.w - thickness_logical;
        ScrollbarBar {
            vertical: true,
            track_rect: Rect { x: track_x, y: padding_logical.y, w: thickness_logical, h: v_track_span },
            thumb_rect: Rect { x: track_x, y: thumb_y, w: thickness_logical, h: thumb_h },
            track_origin: padding_logical.y,
            track_span: v_track_span,
            thumb_origin: thumb_y,
            thumb_span: thumb_h,
            max_scroll: max_scroll.1,
        }
    });
    let horizontal = h_max.map(|max_logical| {
        let (thumb_x, thumb_w) = thumb_span(padding_logical.x, h_track_span, max_logical, offset_dev.0 / k);
        let track_y = padding_logical.y + padding_logical.h - thickness_logical;
        ScrollbarBar {
            vertical: false,
            track_rect: Rect { x: padding_logical.x, y: track_y, w: h_track_span, h: thickness_logical },
            thumb_rect: Rect { x: thumb_x, y: track_y, w: thumb_w, h: thickness_logical },
            track_origin: padding_logical.x,
            track_span: h_track_span,
            thumb_origin: thumb_x,
            thumb_span: thumb_w,
            max_scroll: max_scroll.0,
        }
    });
    ScrollbarGeometry { vertical, horizontal }
}

/// Map a pointer coordinate along a scrollbar axis back to a clamped device-px scroll offset.
pub fn scrollbar_drag_offset(
    pointer_axis: f32,
    grab_offset: f32,
    track_origin: f32,
    track_span: f32,
    thumb_span: f32,
    max_scroll: f32,
) -> f32 {
    let travel = track_span - thumb_span;
    if !(travel > 0.0 && travel.is_finite() && pointer_axis.is_finite() && max_scroll > 0.0 && max_scroll.is_finite()) {
        return 0.0;
    }
    let frac = (((pointer_axis - grab_offset) - track_origin) / travel).clamp(0.0, 1.0);
    frac * max_scroll
}

/// Where each scroll node is scrolled to, in device px (Pixels) or cells (Cells), as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScrollOffsets(HashMap<String, (f32, f32)>);

impl ScrollOffsets {
    pub fn set(&mut self, node: String, offset: (f32, f32)) {
        self.0.insert(node, offset);
    }

    pub fn get(&self, node: &str) -> Option<(f32, f32)> {
        self.0.get(node).copied()
    }

    /// The offset a laid node is drawn at: what was written, clamped to what layout says it can
    /// scroll. A node that does not scroll, or has no offset, has none.
    pub fn of(&self, node: &LaidNode) -> (f32, f32) {
        match (self.0.get(&node.id), node.max_scroll) {
            (Some(offset), Some(max)) => clamp(*offset, max),
            _ => (0.0, 0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subnormal_max_scroll_underflowing_to_zero_logical_returns_none() {
        let padding = Rect { x: 0.0, y: 0.0, w: 100.0, h: 100.0 };
        let tiny = f32::from_bits(1);
        let geom = scrollbar_geometry(padding, (200.0, 200.0), (tiny, tiny), (0.0, 0.0), 6.0, 2.0);
        assert_eq!(geom.vertical, None);
        assert_eq!(geom.horizontal, None);
    }

    #[test]
    fn dual_scrollbars_shorten_tracks_by_thickness_to_avoid_corner_collision() {
        let padding = Rect { x: 10.0, y: 20.0, w: 120.0, h: 80.0 };
        let thickness = 6.0;

        // Single-axis scroll keeps full track span.
        let v_only = scrollbar_geometry(padding, (120.0, 80.0), (0.0, 100.0), (0.0, 100.0), thickness, 1.0);
        let v_single = v_only.vertical.expect("vertical bar");
        assert_eq!(v_only.horizontal, None);
        assert_eq!(v_single.track_span, 80.0);
        assert_eq!(v_single.track_rect.h, 80.0);

        // Dual-axis scroll shortens each track by thickness and keeps thumbs out of bottom-right corner.
        let both = scrollbar_geometry(padding, (120.0, 80.0), (200.0, 100.0), (200.0, 100.0), thickness, 1.0);
        let v = both.vertical.expect("vertical bar");
        let h = both.horizontal.expect("horizontal bar");
        assert_eq!(v.track_span, 80.0 - thickness);
        assert_eq!(v.track_rect.h, 80.0 - thickness);
        assert_eq!(h.track_span, 120.0 - thickness);
        assert_eq!(h.track_rect.w, 120.0 - thickness);
        assert!(v.thumb_rect.y + v.thumb_rect.h <= h.track_rect.y + 1e-5);
        assert!(h.thumb_rect.x + h.thumb_rect.w <= v.track_rect.x + 1e-5);

        // Tiny padding smaller than thickness clamps track span to 0.0 without NaN/negatives.
        let tiny_pad = Rect { x: 0.0, y: 0.0, w: 4.0, h: 4.0 };
        let clamped = scrollbar_geometry(tiny_pad, (4.0, 4.0), (10.0, 10.0), (0.0, 0.0), thickness, 1.0);
        assert_eq!(clamped.vertical.unwrap().track_span, 0.0);
        assert_eq!(clamped.horizontal.unwrap().track_span, 0.0);
    }
}
