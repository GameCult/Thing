//! The Cells text engine: pinned widths, sanitizing, wrapping, and that `measure` and `text`
//! agree. Vectors were checked against unicode-width 0.2.3 (ambiguous width narrow).

use std::collections::BTreeSet;

use thing_contract::{AssetEntry, Node, NodeId, TextSource};
use thing_core::bind::Bound;
use thing_core::layout::{Avail, Constraint, Leaf, Measure, Run, Stop, TextRequest};
use thing_core::text::{CellMeasure, CellText};
use thing_testkit::build::count;
use thing_testkit::fixture::Fixture;
use thing_testkit::measure::FixedMeasure;
use unicode_linebreak::{BreakOpportunity, linebreaks};
use unicode_segmentation::UnicodeSegmentation;

fn widths(s: &str) -> Vec<u8> {
    CellText::new(s).clusters().map(|(_, w)| w).collect()
}

#[test]
fn width_vectors() {
    let vectors: &[(&str, &[u8])] = &[
        ("a", &[1]),
        ("\u{4e2d}", &[2]),
        ("\u{ff21}", &[2]),
        ("\u{d55c}", &[2]),
        ("e\u{301}", &[1]),
        ("\u{b1}", &[1]),
        ("\u{3b1}", &[1]),
        ("\u{1f600}", &[2]),
        ("\u{2764}", &[1]),
        ("\u{2764}\u{fe0f}", &[2]),
        ("\u{263a}\u{fe0e}", &[1]),
        ("\u{1f44d}\u{1f3fd}", &[2]),
        ("\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}", &[2]),
        ("\u{1f1ef}\u{1f1f5}", &[2]),
        ("\u{1f1ef}", &[1]),
        ("1\u{fe0f}\u{20e3}", &[2]),
        ("\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}", &[2]),
        ("\u{1100}\u{1161}\u{11a8}", &[2]),
        ("\u{915}\u{94d}\u{937}", &[2]),
        ("\u{e01}\u{e33}", &[2]),
        ("\u{17d8}", &[3]),
        ("\u{a0}", &[1]),
        ("\u{644}\u{627}", &[1, 1]),
    ];
    for (text, expected) in vectors {
        assert_eq!(&widths(text), expected, "{text:?}");
        assert_eq!(CellText::new(text).width(), expected.iter().map(|&w| u32::from(w)).sum::<u32>(), "{text:?} line width is the cluster sum");
    }
}

#[test]
fn sanitizing() {
    for c in ['\u{1b}', '\u{7f}', '\u{9b}'] {
        let s = c.to_string();
        assert_eq!((CellText::new(&s).as_str(), widths(&s)), ("\u{fffd}", vec![1]), "{c:?}");
    }
    assert_eq!(CellText::new("a\tb").as_str(), "a       b");
    assert_eq!(CellText::new("abcdefgh\ti").as_str(), "abcdefgh        i");
    for vanishing in ["\u{202e}", "\u{200b}", "\u{ad}", "\u{200d}", "\u{301}"] {
        assert_eq!(CellText::new(vanishing).as_str(), "", "{vanishing:?}");
    }
    assert_eq!(CellText::new("\u{301}a").as_str(), "a");
    assert_eq!(CellText::new("x\u{200b}y").as_str(), "xy");
    // The break opportunity of a dropped cluster survives.
    assert_eq!(lines("x\u{200b}y", 1), ["x", "y"]);
    // A terminator handed straight to `new` is a control like any other.
    assert_eq!(CellText::new("a\nb").as_str(), "a\u{fffd}b");
    assert_eq!(CellText::new("a\u{2028}b").as_str(), "a\u{fffd}b");
    assert_eq!(widths("a\u{2028}b"), [1, 1, 1]);
}

#[test]
fn dropping_a_cluster_is_measured_after_the_drop() {
    // woman, a dropped bidi control, skin tone: the terminal sees one 2-wide cluster.
    let t = CellText::new("\u{1f469}\u{202c}\u{1f3fd}");
    assert_eq!(t.as_str(), "\u{1f469}\u{1f3fd}");
    assert_eq!(t.clusters().map(|(_, w)| w).collect::<Vec<_>>(), [2]);
    // A control turned U+FFFD leaves the mark after it orphaned, and an orphan is dropped.
    assert_eq!(CellText::new("\u{1b}\u{301}").as_str(), "\u{fffd}");
}

#[test]
fn tabs_stop_at_eight_from_the_start_of_the_line() {
    assert_eq!(CellText::new("\t").as_str(), " ".repeat(8));
    assert_eq!(CellText::new("\t\t").as_str(), " ".repeat(16));
    assert_eq!(CellText::new("abcdefgh\t").as_str(), format!("abcdefgh{}", " ".repeat(8)));
    assert_eq!(CellText::new("abc\t\td").as_str(), format!("abc{}d", " ".repeat(13)));
    assert_eq!(CellText::new("\u{4e2d}\tx").as_str(), format!("\u{4e2d}{}x", " ".repeat(6)));
    // After a soft break the stop counts from the wrapped line, not the paragraph.
    assert_eq!(lines("aaaaaaaa bb\tc", 9), ["aaaaaaaa", "bb      c"]);
    // A tab is a space: it hangs at a soft break.
    assert_eq!(lines("abcdef\tgh", 7), ["abcdef", "gh"]);
    assert_eq!(lines("ab	cd", 9), ["ab", "cd"]);
    assert_eq!(lines("ab	cd", 10), ["ab      cd"]);
    assert_eq!(leaf_measure("a	b", true, None, Avail::MinContent).0, 1.0);
    assert_eq!(leaf_measure("a	b", false, None, Avail::MaxContent).0, 9.0);
}

#[test]
fn width_zero_is_one_cluster_per_line() {
    assert_eq!(lines("abc", 0), ["a", "b", "c"]);
    assert_eq!(lines("a b", 0), ["a", "b"]);
    assert_eq!(lines("\u{4e2d}x", 0), ["\u{4e2d}", "x"]);
    assert_eq!(lines("  a", 2), ["  ", "a"]);
    assert_eq!(layout_lines("abc", true, None, -3.0), ["a", "b", "c"]);
    assert_eq!(layout_lines("abc", true, None, f32::NAN), ["a", "b", "c"]);
    assert_eq!(leaf_measure("abc", true, None, Avail::Definite(0.0)), (1.0, 3.0));
    assert!(lines("abc def", 0).iter().all(|l| !l.is_empty()));
}

#[test]
fn every_scalar_is_clean() {
    for c in (0..=char::MAX as u32).filter_map(char::from_u32) {
        let t = CellText::new(&c.to_string());
        assert!(!t.as_str().chars().any(|c| c.is_control()), "{:#x}", c as u32);
        assert!(t.clusters().all(|(_, w)| (1..=3).contains(&w)), "{:#x}", c as u32);
    }
}

fn leaf_measure(text: &str, wrap: bool, max_lines: Option<u32>, room: Avail) -> (f32, f32) {
    let node = NodeId::new("n");
    let content = Bound::Text(text.to_string());
    let leaf = Leaf::Text { node: &node, content: &content, style_token: "body", wrap, max_lines, axes: &[], features: &[] };
    CellMeasure.measure(&leaf, Constraint { known: [None, None], available: [room, Avail::MaxContent] })
}

fn layout_lines(text: &str, wrap: bool, max_lines: Option<u32>, width: f32) -> Vec<String> {
    let node = NodeId::new("n");
    let request = TextRequest { node: &node, text, style_token: "body", wrap, max_lines, geometry: false, axes: &[], features: &[] };
    CellMeasure
        .text(&request, width)
        .lines
        .into_iter()
        .enumerate()
        .map(|(row, line)| {
            assert_eq!((line.y, line.height), (row as f32, 1.0));
            match line.run {
                Run::Cells { text, .. } => text.as_str().to_string(),
                other => panic!("{other:?}"),
            }
        })
        .collect()
}

fn lines(text: &str, width: u32) -> Vec<String> {
    layout_lines(text, true, None, width as f32)
}

#[test]
fn wrap_table() {
    assert_eq!(lines("hello world", 5), ["hello", "world"]);
    assert_eq!(lines("hello world", 11), ["hello world"]);
    let han = "\u{4e2d}\u{6587}\u{6587}\u{5b57}";
    assert_eq!(lines(han, 5), ["\u{4e2d}\u{6587}", "\u{6587}\u{5b57}"]);
    assert_eq!(lines(han, 3).len(), 4);
    assert_eq!(lines("\u{4e2d}", 1), ["\u{4e2d}"]);
    assert_eq!(leaf_measure("\u{4e2d}", true, None, Avail::Definite(1.0)), (2.0, 1.0));
    assert_eq!(lines("abcdefgh", 3), ["abc", "def", "gh"]);
    assert_eq!(layout_lines("a\nb", false, None, 80.0), ["a", "b"]);
    assert_eq!(layout_lines("a\r\nb\u{2028}c", true, None, 80.0), ["a", "b", "c"]);
    assert_eq!(layout_lines("a\nb", true, Some(1), 80.0), ["a"]);
    assert_eq!(lines("hello   world", 5), ["hello", "world"]);
    assert_eq!(lines("", 5), [""]);
    assert_eq!(lines("a\n\nb", 5), ["a", "", "b"]);
    assert_eq!(lines("a\n", 5), ["a"]);
    // A break opportunity that falls before a dropped mark (LRM here) is kept for the next cluster.
    assert_eq!(lines("a \u{200e}bcd", 3), ["a", "bcd"]);
    // A cluster never splits, however narrow the room.
    assert_eq!(lines("\u{1f468}\u{200d}\u{1f469}", 1), ["\u{1f468}\u{200d}\u{1f469}"]);
    assert_eq!(lines("e\u{301}e\u{301}", 1), ["e\u{301}", "e\u{301}"]);
    assert_eq!(leaf_measure("hello world", true, None, Avail::MinContent).0, 5.0);
    assert_eq!(leaf_measure("a\nbcd", true, None, Avail::MaxContent).0, 3.0);
    assert_eq!(leaf_measure("a\nbcd", false, None, Avail::MinContent), (3.0, 2.0));
}

#[test]
fn measure_agrees_with_text() {
    let rows: &[(&str, bool, Option<u32>, u32)] = &[
        ("hello world", true, None, 5),
        ("hello world", true, None, 11),
        ("\u{4e2d}\u{6587}\u{6587}\u{5b57}", true, None, 5),
        ("\u{4e2d}\u{6587}\u{6587}\u{5b57}", true, None, 3),
        ("\u{4e2d}", true, None, 1),
        ("abcdefgh", true, None, 3),
        ("a\nb", false, None, 80),
        ("a\nb", true, Some(1), 80),
        ("one two  three\tfour five", true, Some(3), 7),
        ("\u{1f469}\u{200d}\u{1f469} x \u{1f600}\u{1f600}\u{1f600}", true, None, 4),
        ("", true, None, 4),
    ];
    for &(text, wrap, max_lines, width) in rows {
        let laid = layout_lines(text, wrap, max_lines, width as f32);
        let (w, h) = leaf_measure(text, wrap, max_lines, Avail::Definite(width as f32));
        let widest = laid.iter().map(|l| CellText::new(l).width()).max().unwrap_or(0);
        assert_eq!((w, h), (widest as f32, laid.len() as f32), "{text:?} at {width}");
    }
}

#[test]
fn controls_have_shipped_sizes() {
    let node = NodeId::new("n");
    let text = Bound::Text(String::new());
    let c = Constraint { known: [None, None], available: [Avail::MaxContent, Avail::MaxContent] };
    let mut m = CellMeasure;
    assert_eq!(m.measure(&Leaf::TextInput { node: &node, multiline: false, placeholder: &text, value: &text }, c), (25.0, 1.0));
    assert_eq!(m.measure(&Leaf::TextInput { node: &node, multiline: true, placeholder: &text, value: &text }, c), (25.0, 3.0));
    assert_eq!(m.measure(&Leaf::Toggle { node: &node }, c), (5.0, 1.0));
    assert_eq!(m.measure(&Leaf::Slider { node: &node }, c), (20.0, 1.0));
    assert_eq!(m.measure(&Leaf::Select { node: &node, selected: &text }, c), (20.0, 1.0));
    assert_eq!(m.measure(&Leaf::Image { node: &node, asset: &Bound::Absent }, c), (0.0, 0.0));
    let entry = AssetEntry { id: "a".into(), media_type: "image/png".into(), uri: "asset://a".into(), width: count(17), height: count(33) };
    assert_eq!(m.measure(&Leaf::Image { node: &node, asset: &Bound::Asset(entry) }, c), (3.0, 3.0), "extent over (8, 16), rounded up");
}

/// Random strings, every control among them, never panic and never put a control character into
/// any line at any width.
#[test]
fn fuzz_never_emits_a_control() {
    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let pool: Vec<char> = (0u32..0x20)
        .chain(0x7f..0xa0)
        .chain([0x2028, 0x2029, 0x200b, 0x200d, 0xfe0f, 0x301, 0x20, 0x9, 0x4e2d, 0x1f600, 0x1f469, 0x1f3fd, 0x202c, 0x1f1ef, 0x1f1f5, 0x600, 0x20e3])
        .filter_map(char::from_u32)
        .collect();
    for round in 0..400_000 {
        let text: String = if round % 4 == 0 {
            // Raw bytes, so truncated and surrogate encodings become U+FFFD.
            let bytes: Vec<u8> = (0..(next() % 40)).map(|_| next() as u8).collect();
            String::from_utf8_lossy(&bytes).into_owned()
        } else {
            (0..(next() % 40))
                .map(|_| match next() % 3 {
                    0 => pool[(next() % pool.len() as u64) as usize],
                    1 => char::from_u32((next() % 0x30000) as u32).unwrap_or('\u{fffd}'),
                    _ => char::from(b'a' + (next() % 26) as u8),
                })
                .collect()
        };
        let width = (next() % 12) as f32;
        let wrap = next() % 2 == 0;
        for line in layout_lines(&text, wrap, None, width) {
            assert!(!line.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')), "{text:?} -> {line:?}");
        }
        // What is emitted is clean and each emitted cluster re-segments to itself with the same width.
        let node = NodeId::new("n");
        let request = TextRequest { node: &node, text: &text, style_token: "body", wrap, max_lines: None, geometry: false, axes: &[], features: &[] };
        for line in CellMeasure.text(&request, width).lines {
            assert!(line.stops.is_empty());
            let Run::Cells { text: emitted, .. } = line.run else { panic!() };
            assert_clean_cell_text(&emitted, &text, width);
        }
        if round % 20 == 0 {
            check_geometry(&text, wrap, None, width);
        }
        let lone = CellText::new(&text);
        assert_clean_cell_text(&lone, &text, width);
        let _ = leaf_measure(&text, wrap, Some(3), Avail::Definite(width));
        let _ = leaf_measure(&text, wrap, None, Avail::MinContent);
        assert!(!CellText::new(&text).as_str().chars().any(|c| c.is_control()));
    }
}

fn assert_clean_cell_text(ct: &CellText, raw: &str, width: f32) {
    let re = CellText::new(ct.as_str());
    assert_eq!(re.as_str(), ct.as_str(), "{raw:?} at {width}");
    assert_eq!(re.width(), ct.width(), "{raw:?} at {width}");
    for (cluster, w) in ct.clusters() {
        assert!(w >= 1, "{raw:?} at {width}");
        assert_eq!(CellText::new(cluster).clusters().collect::<Vec<_>>(), [(cluster, w)], "{raw:?} at {width}");
    }
}

fn check_geometry(text: &str, wrap: bool, max_lines: Option<u32>, width: f32) {
    let node = NodeId::new("n");
    let off = CellMeasure.text(&TextRequest { node: &node, text, style_token: "body", wrap, max_lines, geometry: false, axes: &[], features: &[] }, width);
    let on = CellMeasure.text(&TextRequest { node: &node, text, style_token: "body", wrap, max_lines, geometry: true, axes: &[], features: &[] }, width);
    assert_eq!(off.lines.len(), on.lines.len(), "{text:?} at {width}");

    let boundaries: BTreeSet<u32> = text.grapheme_indices(true).map(|(i, _)| i as u32).chain(std::iter::once(text.len() as u32)).collect();
    let mut para_ends: BTreeSet<u32> = linebreaks(text)
        .filter(|&(_, kind)| kind == BreakOpportunity::Mandatory)
        .map(|(at, _)| at as u32)
        .collect();
    para_ends.insert(text.len() as u32);
    let mut prev_end = 0u32;
    for (idx, (lo, hi)) in off.lines.iter().zip(&on.lines).enumerate() {
        assert_eq!((lo.y, lo.height, &lo.run, lo.source), (hi.y, hi.height, &hi.run, hi.source));
        assert!(lo.stops.is_empty());
        assert!(hi.source.0 <= hi.source.1 && hi.source.1 <= text.len() as u32, "{text:?}");
        assert!(boundaries.contains(&hi.source.0), "source.0 {} not a boundary in {text:?}", hi.source.0);
        assert!(boundaries.contains(&hi.source.1), "source.1 {} not a boundary in {text:?}", hi.source.1);
        if idx == 0 {
            assert_eq!(hi.source.0, 0, "{text:?}");
        } else {
            assert_eq!(hi.source.0, prev_end, "{text:?} line {idx}");
        }
        prev_end = hi.source.1;
        let Run::Cells { text: emitted, .. } = &hi.run else { panic!() };
        let max_x = emitted.width() as f32;
        for s in &hi.stops {
            assert!(boundaries.contains(&s.byte), "non-boundary {} in {text:?}", s.byte);
            assert!(s.byte >= hi.source.0 && s.byte <= hi.source.1, "{text:?}");
            assert!(s.x >= 0.0 && s.x <= max_x, "x={} > {max_x} in {text:?}", s.x);
        }
        for w in hi.stops.windows(2) {
            assert!(w[0].byte < w[1].byte, "{text:?}");
            assert!(w[0].x <= w[1].x, "{text:?}");
        }
        let include_end = para_ends.contains(&hi.source.1);
        let expected_bytes: Vec<u32> = boundaries
            .iter()
            .copied()
            .filter(|&b| b >= hi.source.0 && (b < hi.source.1 || (include_end && b == hi.source.1)))
            .collect();
        let actual_bytes: Vec<u32> = hi.stops.iter().map(|s| s.byte).collect();
        assert_eq!(actual_bytes, expected_bytes, "{text:?} line {idx} source={:?}", hi.source);
    }
    if max_lines.is_none() && !on.lines.is_empty() {
        assert_eq!(prev_end, text.len() as u32, "{text:?}");
    }
}

#[test]
fn stops_corpus() {
    let f12 = Fixture::F12TextEdge.build();
    let mut corpus: Vec<String> = Vec::new();
    let mut stack = vec![&f12.surfaces[0].root];
    while let Some(node) = stack.pop() {
        match node {
            Node::Text(t) => {
                if let TextSource::Literal(lit) = &t.content {
                    corpus.push(lit.value.clone());
                }
            }
            Node::Box(b) => stack.extend(&b.children),
            _ => {}
        }
    }
    assert_eq!(corpus.len(), 5);
    corpus.extend([
        "".to_string(),
        "   ".to_string(),
        "hello world".to_string(),
        "hello   world".to_string(),
        "one\ttwo\t\tthree\nfour\r\nfive\u{2028}six".to_string(),
        "a\u{1b}b\u{85}c".to_string(),
        "a\u{200b}b\u{200b}c".to_string(),
        "\u{200b}abc\u{200b}".to_string(),
        "\u{1f469}\u{202c}\u{1f3fd}".to_string(),
        "\u{1b}\u{301}".to_string(),
        "\u{4e2d}\u{6587}\tx\u{1f600}\u{1f600}".to_string(),
        "\u{1f1ef}\u{200b}\u{1f1f5}\u{1f1f5}".to_string(),
        "\u{1f1ef}\u{200b}\u{1f1f5}".to_string(),
        "\u{1f1ef}\u{202c}\u{1f1f5}\u{1f1f5}".to_string(),
        "\u{1f1ef}\u{200b}\u{1f1f5}\u{1f1f5}\u{1f1fa}".to_string(),
    ]);
    for text in &corpus {
        for width in [0.0, 1.0, 2.0, 3.0, 5.0, 8.0, 12.0, 40.0, 120.0] {
            for wrap in [false, true] {
                for max_lines in [None, Some(2)] {
                    check_geometry(text, wrap, max_lines, width);
                }
            }
        }
    }
}

#[test]
fn stop_x_equals_width() {
    let node = NodeId::new("n");
    let cases = [
        "hello",
        "\u{4e2d}\u{6587}",
        "e\u{301} a\u{308} o\u{302}\u{323}",
        "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467} x",
        "a\tb\tc",
        "\u{4e2d}\tx",
        "\t\t",
        "a\u{1b}b",
        "\u{1f1ef}\u{200b}\u{1f1f5}\u{1f1f5}",
        "\u{1f1ef}\u{200b}\u{1f1f5}",
        "\u{1f1ef}\u{202c}\u{1f1f5}\u{1f1f5}",
    ];
    for text in cases {
        let req = TextRequest { node: &node, text, style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] };
        let layout = CellMeasure.text(&req, 100.0);
        assert_eq!(layout.lines.len(), 1, "{text:?}");
        let line = &layout.lines[0];
        let expected: Vec<Stop> = text
            .grapheme_indices(true)
            .map(|(b, _)| b)
            .chain(std::iter::once(text.len()))
            .map(|b| Stop { byte: b as u32, x: CellText::new(&text[..b]).width() as f32 })
            .collect();
        assert_eq!(line.stops, expected, "{text:?}");
    }
}

#[test]
fn affinity() {
    let node = NodeId::new("n");
    let layout = CellMeasure.text(&TextRequest { node: &node, text: "hello world", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 5.0);
    assert_eq!(layout.lines.len(), 2);
    assert_eq!(layout.lines[0].source, (0, 6));
    assert_eq!(layout.lines[0].stops, [0, 1, 2, 3, 4, 5].map(|b| Stop { byte: b, x: b as f32 }));
    assert_eq!(layout.lines[1].source, (6, 11));
    assert_eq!(layout.lines[1].stops, [6, 7, 8, 9, 10, 11].map(|b| Stop { byte: b, x: (b - 6) as f32 }));

    let hanging = CellMeasure.text(&TextRequest { node: &node, text: "hello   world", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 5.0);
    assert_eq!(hanging.lines[0].source, (0, 8));
    assert_eq!(
        hanging.lines[0].stops,
        [(0, 0.0), (1, 1.0), (2, 2.0), (3, 3.0), (4, 4.0), (5, 5.0), (6, 5.0), (7, 5.0)].map(|(byte, x)| Stop { byte, x })
    );
    assert_eq!(hanging.lines[1].source, (8, 13));
    assert_eq!(hanging.lines[1].stops[0], Stop { byte: 8, x: 0.0 });

    let para = CellMeasure.text(&TextRequest { node: &node, text: "a\nb", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(para.lines[0].source, (0, 2));
    assert_eq!(para.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 1.0 }, Stop { byte: 2, x: 1.0 }]);
    assert_eq!(para.lines[1].source, (2, 3));
    assert_eq!(para.lines[1].stops, [Stop { byte: 2, x: 0.0 }, Stop { byte: 3, x: 1.0 }]);

    let crlf = CellMeasure.text(&TextRequest { node: &node, text: "a\r\nb", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(crlf.lines[0].source, (0, 3));
    assert_eq!(crlf.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 1.0 }, Stop { byte: 3, x: 1.0 }]);
    assert_eq!(crlf.lines[1].source, (3, 4));
    assert_eq!(crlf.lines[1].stops[0], Stop { byte: 3, x: 0.0 });

    let trailing = CellMeasure.text(&TextRequest { node: &node, text: "a\n", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(trailing.lines.len(), 1);
    assert_eq!(trailing.lines[0].source, (0, 2));
    assert_eq!(trailing.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 1.0 }, Stop { byte: 2, x: 1.0 }]);
}

#[test]
fn sanitized_source() {
    let node = NodeId::new("n");
    let ctrl = CellMeasure.text(&TextRequest { node: &node, text: "a\u{1b}b", style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(ctrl.lines[0].source, (0, 3));
    assert_eq!(ctrl.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 1.0 }, Stop { byte: 2, x: 2.0 }, Stop { byte: 3, x: 3.0 }]);

    let c1 = CellMeasure.text(&TextRequest { node: &node, text: "\u{9b}x", style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(c1.lines[0].source, (0, 3));
    assert_eq!(c1.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 2, x: 1.0 }, Stop { byte: 3, x: 2.0 }]);

    let nel = CellMeasure.text(&TextRequest { node: &node, text: "\u{85}x", style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(nel.lines.len(), 2);
    assert_eq!(nel.lines[0].source, (0, 2));
    assert_eq!(nel.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 2, x: 0.0 }]);
    assert_eq!(nel.lines[1].source, (2, 3));
    assert_eq!(nel.lines[1].stops, [Stop { byte: 2, x: 0.0 }, Stop { byte: 3, x: 1.0 }]);

    let zwsp = CellMeasure.text(&TextRequest { node: &node, text: "a\u{200b}b", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 1.0);
    assert_eq!(zwsp.lines.len(), 2);
    assert_eq!(zwsp.lines[0].source, (0, 4));
    assert_eq!(zwsp.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 1.0 }]);
    assert_eq!(zwsp.lines[1].source, (4, 5));
    assert_eq!(zwsp.lines[1].stops, [Stop { byte: 4, x: 0.0 }, Stop { byte: 5, x: 1.0 }]);

    let merged = CellMeasure.text(&TextRequest { node: &node, text: "\u{1f469}\u{202c}\u{1f3fd}", style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(merged.lines[0].source, (0, 11));
    assert_eq!(merged.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 4, x: 2.0 }, Stop { byte: 7, x: 2.0 }, Stop { byte: 11, x: 2.0 }]);

    let orphan = CellMeasure.text(&TextRequest { node: &node, text: "\u{1b}\u{301}", style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(orphan.lines[0].source, (0, 3));
    assert_eq!(orphan.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 1.0 }, Stop { byte: 3, x: 1.0 }]);
}

#[test]
fn ri_does_not_re_pair_across_dropped_cluster() {
    let node = NodeId::new("n");
    let text = "\u{1f1ef}\u{200b}\u{1f1f5}\u{1f1f5}";

    let wrapped = CellMeasure.text(&TextRequest { node: &node, text, style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 2.0);
    assert_eq!(wrapped.lines.len(), 2);
    assert_eq!(wrapped.lines[0].source, (0, 7));
    assert_eq!(wrapped.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 4, x: 1.0 }]);
    let Run::Cells { text: line0, .. } = &wrapped.lines[0].run else { panic!() };
    assert_eq!(line0.as_str(), "\u{1f1ef}");
    assert_eq!(wrapped.lines[1].source, (7, 15));
    assert_eq!(wrapped.lines[1].stops, [Stop { byte: 7, x: 0.0 }, Stop { byte: 15, x: 2.0 }]);
    let Run::Cells { text: line1, .. } = &wrapped.lines[1].run else { panic!() };
    assert_eq!(line1.as_str(), "\u{1f1f5}\u{1f1f5}");

    let unwrapped = CellMeasure.text(&TextRequest { node: &node, text, style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(unwrapped.lines.len(), 1);
    assert_eq!(unwrapped.lines[0].source, (0, 15));
    assert_eq!(
        unwrapped.lines[0].stops,
        [
            Stop { byte: 0, x: 0.0 },
            Stop { byte: 4, x: 1.0 },
            Stop { byte: 7, x: 1.0 },
            Stop { byte: 15, x: 3.0 },
        ]
    );
    for stop in &unwrapped.lines[0].stops {
        assert_eq!(stop.x, CellText::new(&text[..stop.byte as usize]).width() as f32);
    }
    let Run::Cells { text: full, .. } = &unwrapped.lines[0].run else { panic!() };
    assert_eq!(full.width(), 3);
    assert_eq!(full.clusters().collect::<Vec<_>>(), [("\u{1f1ef}", 1), ("\u{1f1f5}\u{1f1f5}", 2)]);
    assert_eq!(CellText::new(text).width(), 3);

    let no_break = CellMeasure.text(&TextRequest { node: &node, text: "\u{1f1ef}\u{202c}\u{1f1f5}\u{1f1f5}", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 2.0);
    assert_eq!(no_break.lines.len(), 2);
    assert_eq!(no_break.lines[0].source, (0, 7));
    assert_eq!(no_break.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 4, x: 1.0 }]);
    assert_eq!(no_break.lines[1].source, (7, 15));
    assert_eq!(no_break.lines[1].stops, [Stop { byte: 7, x: 0.0 }, Stop { byte: 15, x: 2.0 }]);

    let pair = "\u{1f1ef}\u{200b}\u{1f1f5}";
    let pair_wrapped = CellMeasure.text(&TextRequest { node: &node, text: pair, style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 1.0);
    assert_eq!(pair_wrapped.lines.len(), 2);
    assert_eq!(pair_wrapped.lines[0].source, (0, 7));
    assert_eq!(pair_wrapped.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 4, x: 1.0 }]);
    assert_eq!(pair_wrapped.lines[1].source, (7, 11));
    assert_eq!(pair_wrapped.lines[1].stops, [Stop { byte: 7, x: 0.0 }, Stop { byte: 11, x: 1.0 }]);

    let pair_unwrapped = CellMeasure.text(&TextRequest { node: &node, text: pair, style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(pair_unwrapped.lines.len(), 1);
    let Run::Cells { text: pair_full, .. } = &pair_unwrapped.lines[0].run else { panic!() };
    assert_eq!(pair_full.clusters().collect::<Vec<_>>(), [("\u{1f1ef}", 1), ("\u{1f1f5}", 1)]);
    assert_eq!(&CellText::new(pair), pair_full);

    assert_eq!(&CellText::new(text), full);
    // An RI followed by a non-RI extension across a dropped cluster still coalesces (only RI+RI is blocked).
    assert_eq!(CellText::new("\u{1f1ef}\u{200b}\u{1f3fd}").clusters().count(), 1);
    check_geometry("\u{1f1ef}\u{200b}\u{1f3fd}", false, None, 80.0);
    assert_eq!(CellText::new("\u{0600}\u{001b}").clusters().collect::<Vec<_>>(), [("\u{0600}", 1), ("\u{fffd}", 1)]);
}

#[test]
fn prepend_ri_does_not_re_pair_across_dropped_cluster() {
    let node = NodeId::new("n");
    let text = "\u{0600}\u{1f1ef}\u{200b}\u{1f1f5}";
    assert_eq!(
        CellText::new(text).clusters().collect::<Vec<_>>(),
        [("\u{0600}\u{1f1ef}", 2), ("\u{1f1f5}", 1)]
    );
    check_geometry(text, false, None, 80.0);
    check_geometry(text, true, None, 2.0);

    let unwrapped = CellMeasure.text(&TextRequest { node: &node, text, style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
    assert_eq!(unwrapped.lines.len(), 1);
    let Run::Cells { text: full, .. } = &unwrapped.lines[0].run else { panic!() };
    assert_eq!(full.clusters().collect::<Vec<_>>(), [("\u{0600}\u{1f1ef}", 2), ("\u{1f1f5}", 1)]);
    let stop6 = unwrapped.lines[0].stops.iter().find(|s| s.byte == 6).expect("stop at byte 6");
    assert_eq!(stop6.x, 2.0);
    assert_eq!(stop6.x, CellText::new(&text[..6]).width() as f32);
}

#[test]
fn zwj_coalesces_across_dropped_cluster() {
    let node = NodeId::new("n");
    let cases = [
        ("\u{1f469}\u{200b}\u{1f3fd}\u{200d}\u{1f469}", "\u{1f469}\u{1f3fd}\u{200d}\u{1f469}"),
        ("\u{1f469}\u{202c}\u{1f3fd}\u{200d}\u{1f469}", "\u{1f469}\u{1f3fd}\u{200d}\u{1f469}"),
        ("\u{1f469}\u{200b}\u{1f3fb}\u{200d}\u{1f468}\u{200d}\u{1f467}", "\u{1f469}\u{1f3fb}\u{200d}\u{1f468}\u{200d}\u{1f467}"),
    ];
    for (text, expected) in cases {
        check_geometry(text, false, None, 80.0);
        check_geometry(text, true, None, 2.0);

        let unwrapped = CellMeasure.text(&TextRequest { node: &node, text, style_token: "body", wrap: false, max_lines: None, geometry: true, axes: &[], features: &[] }, 80.0);
        assert_eq!(unwrapped.lines.len(), 1, "{text:?}");
        let Run::Cells { text: emitted, .. } = &unwrapped.lines[0].run else { panic!() };
        assert_eq!(emitted.as_str(), expected, "{text:?}");
        assert_eq!(emitted.width(), 2, "{text:?}");
        assert_eq!(&CellText::new(text), emitted, "{text:?}");
        for stop in &unwrapped.lines[0].stops {
            assert_eq!(stop.x, CellText::new(&text[..stop.byte as usize]).width() as f32, "{text:?} at {}", stop.byte);
        }

        let wrapped = CellMeasure.text(&TextRequest { node: &node, text, style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 2.0);
        assert_eq!(wrapped.lines.len(), 1, "{text:?}");
        let Run::Cells { text: w_emitted, .. } = &wrapped.lines[0].run else { panic!() };
        assert_eq!(w_emitted, emitted, "{text:?}");

        let min = leaf_measure(text, true, None, Avail::MinContent);
        let max = leaf_measure(text, true, None, Avail::MaxContent);
        assert!(min.0 <= max.0, "{text:?}: min={min:?} max={max:?}");
        assert_eq!(min, (2.0, 1.0), "{text:?}");
        assert_eq!(max, (2.0, 1.0), "{text:?}");
    }
}

#[test]
fn fixed_measure_geometry() {
    let node = NodeId::new("n");
    let px = FixedMeasure::pixels().text(&TextRequest { node: &node, text: "abcdef", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 24.0);
    assert_eq!(px.lines.len(), 2);
    assert_eq!(px.lines[0].source, (0, 3));
    assert_eq!(px.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 8.0 }, Stop { byte: 2, x: 16.0 }]);
    assert_eq!(px.lines[1].source, (3, 6));
    assert_eq!(px.lines[1].stops, [Stop { byte: 3, x: 0.0 }, Stop { byte: 4, x: 8.0 }, Stop { byte: 5, x: 16.0 }, Stop { byte: 6, x: 24.0 }]);

    let cells = FixedMeasure::cells().text(&TextRequest { node: &node, text: "abcdef", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 3.0);
    assert_eq!(cells.lines[0].source, (0, 3));
    assert_eq!(cells.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 1.0 }, Stop { byte: 2, x: 2.0 }]);
    assert_eq!(cells.lines[1].source, (3, 6));
    assert_eq!(cells.lines[1].stops, [Stop { byte: 3, x: 0.0 }, Stop { byte: 4, x: 1.0 }, Stop { byte: 5, x: 2.0 }, Stop { byte: 6, x: 3.0 }]);

    let off = FixedMeasure::pixels().text(&TextRequest { node: &node, text: "abcdef", style_token: "body", wrap: true, max_lines: None, geometry: false, axes: &[], features: &[] }, 24.0);
    assert!(off.lines.iter().all(|l| l.stops.is_empty()));

    // Mandatory \n paragraph breaks match CellMeasure source & stops
    let para = FixedMeasure::pixels().text(&TextRequest { node: &node, text: "a\n\nbcdef", style_token: "body", wrap: true, max_lines: None, geometry: true, axes: &[], features: &[] }, 24.0);
    assert_eq!(para.lines.len(), 4);
    assert_eq!(para.lines[0].source, (0, 2));
    assert_eq!(para.lines[0].stops, [Stop { byte: 0, x: 0.0 }, Stop { byte: 1, x: 8.0 }, Stop { byte: 2, x: 8.0 }]);
    assert_eq!(para.lines[1].source, (2, 3));
    assert_eq!(para.lines[1].stops, [Stop { byte: 2, x: 0.0 }, Stop { byte: 3, x: 0.0 }]);
    assert_eq!(para.lines[2].source, (3, 6));
    assert_eq!(para.lines[2].stops, [Stop { byte: 3, x: 0.0 }, Stop { byte: 4, x: 8.0 }, Stop { byte: 5, x: 16.0 }]);
    assert_eq!(para.lines[3].source, (6, 8));
    assert_eq!(para.lines[3].stops, [Stop { byte: 6, x: 0.0 }, Stop { byte: 7, x: 8.0 }, Stop { byte: 8, x: 16.0 }]);
}
