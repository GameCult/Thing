//! The Cells text engine: pinned widths, sanitizing, wrapping, and that `measure` and `text`
//! agree. Vectors were checked against unicode-width 0.2.3 (ambiguous width narrow).

use thing_contract::{AssetEntry, NodeId};
use thing_core::bind::Bound;
use thing_core::layout::{Avail, Constraint, Leaf, Measure, Run, TextRequest};
use thing_core::text::{CellMeasure, CellText};
use thing_testkit::build::count;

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
    let leaf = Leaf::Text { node: &node, content: &content, style_token: "body", wrap, max_lines };
    CellMeasure.measure(&leaf, Constraint { known: [None, None], available: [room, Avail::MaxContent] })
}

fn layout_lines(text: &str, wrap: bool, max_lines: Option<u32>, width: f32) -> Vec<String> {
    let node = NodeId::new("n");
    let request = TextRequest { node: &node, text, style_token: "body", wrap, max_lines };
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
        // What is emitted measures to what was recorded: measuring it again changes nothing.
        let node = NodeId::new("n");
        let request = TextRequest { node: &node, text: &text, style_token: "body", wrap, max_lines: None };
        for line in CellMeasure.text(&request, width).lines {
            let Run::Cells { text: emitted, .. } = line.run else { panic!() };
            assert_eq!(CellText::new(emitted.as_str()), emitted, "{text:?} at {width}");
            assert!(emitted.clusters().all(|(_, w)| w >= 1));
        }
        let lone = CellText::new(&text);
        assert_eq!(CellText::new(lone.as_str()), lone, "{text:?}");
        let _ = leaf_measure(&text, wrap, Some(3), Avail::Definite(width));
        let _ = leaf_measure(&text, wrap, None, Avail::MinContent);
        assert!(!CellText::new(&text).as_str().chars().any(|c| c.is_control()));
    }
}
