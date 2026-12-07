//! The guard and its panic hook, on writers that are not terminals. The hook is process-global, so
//! these tests set a spy as the "previous hook" before any guard is built: it snapshots the watched
//! writer at the moment the chained hook hands over, which is how a test tells the hook's restore
//! from the one `Drop` makes later during unwinding.

use std::cell::RefCell;
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, Once};

use thing_contract::Rgba;
use thing_core::layout::CellStyle;

use super::{Terminal, restores_here, write_enter, write_restore};
use crate::{Op, Screen, diff};

/// A writer the test keeps a handle on after the terminal that owns it is gone.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Shared {
    fn bytes(&self) -> Vec<u8> {
        self.0.lock().unwrap().clone()
    }
}

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

thread_local! {
    /// The writer of the guard this test thread watches, and what it held when the hook handed over.
    static WATCH: RefCell<Option<Shared>> = const { RefCell::new(None) };
    static AT_HAND_OVER: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

static SPY: Once = Once::new();

/// One terminal guard may be live in a process, and tests run on threads of one: each that builds a
/// guard holds this for its whole body.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Make the spy the hook the guard's hook will chain to. Every test that builds a guard calls this
/// first, so the spy is installed before the guard's hook is.
fn spy() {
    SPY.call_once(|| {
        let original = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            WATCH.with(|watch| {
                if let Some(out) = watch.borrow().as_ref() {
                    AT_HAND_OVER.with(|seen| *seen.borrow_mut() = Some(out.bytes()));
                }
            });
            original(info);
        }));
    });
}

fn guard(out: &Shared) -> Terminal<Shared> {
    spy();
    WATCH.with(|watch| *watch.borrow_mut() = Some(out.clone()));
    AT_HAND_OVER.with(|seen| *seen.borrow_mut() = None);
    Terminal::start(out.clone(), false).unwrap()
}

fn count(bytes: &[u8], needle: &str) -> usize {
    bytes.windows(needle.len()).filter(|w| *w == needle.as_bytes()).count()
}

const LEAVE: &str = "\x1b[?1049l";

/// What the watched writer held when the previous hook was handed the panic, if one was.
fn at_hand_over() -> Option<Vec<u8>> {
    AT_HAND_OVER.with(|seen| seen.borrow_mut().take())
}

/// A panic on the thread that owns a live guard: the chained hook has restored the terminal before
/// the previous hook is called, and the unwinding drop adds nothing.
fn owner_panics(out: &Shared) {
    let caught = catch_unwind(AssertUnwindSafe(|| {
        let _terminal = guard(out);
        panic!("forced on the owner");
    }));
    assert!(caught.is_err());
}

#[test]
fn a_panic_on_the_owning_thread_restores_exactly_once() {
    let _one = one_at_a_time();
    let out = Shared::default();
    owner_panics(&out);
    assert_eq!(count(&out.bytes(), LEAVE), 1);
    assert_eq!(count(&out.bytes(), "\x1b[?25h"), 1);
}

#[test]
fn a_panic_on_another_thread_leaves_the_guard_alone() {
    let _one = one_at_a_time();
    let out = Shared::default();
    let terminal = guard(&out);
    let worker = std::thread::spawn(|| panic!("forced on a worker"));
    assert!(worker.join().is_err());
    assert_eq!(count(&out.bytes(), LEAVE), 0, "a worker's panic must not take the terminal from a live host");
    drop(terminal);
    assert_eq!(count(&out.bytes(), LEAVE), 1);
    // The owner's own panic still restores through the hook.
    let again = Shared::default();
    owner_panics(&again);
    assert_eq!(count(&at_hand_over().expect("hook ran"), LEAVE), 1);
}

#[test]
fn a_panic_after_the_guard_dropped_writes_nothing() {
    let _one = one_at_a_time();
    let out = Shared::default();
    drop(guard(&out));
    let after_drop = out.bytes();
    assert_eq!(count(&after_drop, LEAVE), 1);
    let _ = catch_unwind(|| panic!("forced after the guard"));
    assert_eq!(out.bytes(), after_drop);
    // And a later guard on the same thread is still served by the hook.
    let next = Shared::default();
    owner_panics(&next);
    assert_eq!(count(&at_hand_over().expect("hook ran"), LEAVE), 1);
}
#[test]
fn building_a_guard_installs_the_hook() {
    let _one = one_at_a_time();
    let out = Shared::default();
    owner_panics(&out);
    let seen = at_hand_over().expect("the previous hook was reached");
    assert_eq!(count(&seen, LEAVE), 1, "restored before the previous hook, by the hook");
}

fn has(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|w| w == needle.as_bytes())
}

/// The bytes one `draw` writes, after the guard's own entering sequence.
fn drawn(ops: &[Op]) -> Vec<u8> {
    let out = Shared::default();
    let mut terminal = guard(&out);
    let before = out.bytes().len();
    terminal.draw(ops).unwrap();
    out.bytes()[before..].to_vec()
}

fn rgb(r: u8, g: u8, b: u8) -> Option<Rgba> {
    Some(Rgba { r, g, b, a: 255 })
}

#[test]
fn a_one_cell_diff_is_one_synchronized_update_with_one_move() {
    let _one = one_at_a_time();
    let old = Screen::new(4, 2);
    let mut new = old.clone();
    new.cells[4 + 2].glyph = "x".into();
    let ops = diff(&old, &new);
    let bytes = drawn(&ops);
    assert!(bytes.starts_with(b"\x1b[?2026h"), "{bytes:?}");
    assert!(bytes.ends_with(b"\x1b[?2026l"), "{bytes:?}");
    // One cursor move, to row 2 column 3 (1-based), and the glyph itself.
    assert_eq!(count(&bytes, "H"), 1, "{bytes:?}");
    assert!(has(&bytes, "\x1b[2;3H"), "{bytes:?}");
    assert!(has(&bytes, "x"));
}

#[test]
fn no_ops_write_nothing() {
    let _one = one_at_a_time();
    assert_eq!(drawn(&[]), Vec::<u8>::new());
}

#[test]
fn set_cursor_writes_move_and_show_or_hide_outside_sync_even_after_empty_draw() {
    let _one = one_at_a_time();
    let out = Shared::default();
    let mut terminal = guard(&out);

    let before = out.bytes().len();
    terminal.draw(&[]).unwrap();
    assert_eq!(&out.bytes()[before..], b"");

    let start = out.bytes().len();
    terminal.set_cursor(Some((4, 2))).unwrap();
    let shown = &out.bytes()[start..];
    assert!(has(shown, "\x1b[3;5H"), "expected 1-based MoveTo(row=3,col=5) in {shown:?}");
    assert!(has(shown, "\x1b[?25h"), "expected Show in {shown:?}");
    assert!(!has(shown, "\x1b[?2026h") && !has(shown, "\x1b[?2026l"), "must not wrap in synchronized update");

    let clamp_start = out.bytes().len();
    terminal.set_cursor(Some((u16::MAX, u16::MAX))).unwrap();
    let clamped = &out.bytes()[clamp_start..];
    assert!(has(clamped, "\x1b[65535;65535H"), "expected clamped MoveTo in {clamped:?}");

    let hide_start = out.bytes().len();
    terminal.set_cursor(None).unwrap();
    let hidden = &out.bytes()[hide_start..];
    assert!(has(hidden, "\x1b[?25l"), "expected Hide in {hidden:?}");
    assert!(!has(hidden, "\x1b[?2026h") && !has(hidden, "\x1b[?2026l"), "must not wrap in synchronized update");
}

#[test]
fn set_cursor_updates_owning_thread_for_panic_restore() {
    let _one = one_at_a_time();
    // 1. Calling set_cursor on a moved-to worker thread transfers panic ownership to that thread.
    let out1 = Shared::default();
    let mut terminal1 = guard(&out1);
    let terminal1 = std::thread::spawn(move || {
        terminal1.set_cursor(Some((2, 1))).unwrap();
        terminal1
    })
    .join()
    .unwrap();
    let caught = catch_unwind(AssertUnwindSafe(move || {
        let _terminal = terminal1;
        panic!("forced on the builder thread after worker set_cursor");
    }));
    assert!(caught.is_err());
    let seen = at_hand_over().expect("the previous hook was reached");
    assert_eq!(count(&seen, LEAVE), 0, "the worker thread that called set_cursor owns it now");
    assert_eq!(count(&out1.bytes(), LEAVE), 1);

    // 2. A panic on the worker thread that called set_cursor restores via the panic hook.
    let out2 = Shared::default();
    let terminal2 = guard(&out2);
    let watched2 = out2.clone();
    let at_hook = std::thread::spawn(move || {
        WATCH.with(|watch| *watch.borrow_mut() = Some(watched2));
        AT_HAND_OVER.with(|seen| *seen.borrow_mut() = None);
        let mut terminal = terminal2;
        terminal.set_cursor(None).unwrap();
        let _ = catch_unwind(AssertUnwindSafe(move || {
            let _terminal = terminal;
            panic!("forced on the worker thread after set_cursor");
        }));
        at_hand_over()
    })
    .join()
    .unwrap();
    assert_eq!(count(&at_hook.expect("the previous hook was reached"), LEAVE), 1);
    assert_eq!(count(&out2.bytes(), LEAVE), 1);
}

#[test]
fn copy_writes_osc52_base64_outside_sync_even_after_empty_draw() {
    let _one = one_at_a_time();
    let out = Shared::default();
    let mut terminal = guard(&out);

    let before = out.bytes().len();
    terminal.draw(&[]).unwrap();
    assert_eq!(&out.bytes()[before..], b"");

    let cases = [
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("a\u{e9}\u{1f980}", "YcOp8J+mgA=="),
        ("\x1b[31mhi\x1b\\", "G1szMW1oaRtc"),
    ];
    for (input, b64) in cases {
        let start = out.bytes().len();
        terminal.copy(input).unwrap();
        let slice = &out.bytes()[start..];
        let expected = format!("\x1b]52;c;{b64}\x1b\\");
        assert_eq!(slice, expected.as_bytes(), "input={input:?}");
        assert!(!has(slice, "\x1b[?2026h") && !has(slice, "\x1b[?2026l"), "must not wrap in synchronized update");
        let payload = &slice["\x1b]52;c;".len()..slice.len() - "\x1b\\".len()];
        assert!(!payload.contains(&0x1b), "OSC 52 payload must not contain raw ESC: {payload:?}");
    }
}

#[test]
fn copy_updates_owning_thread_for_panic_restore() {
    let _one = one_at_a_time();
    // 1. Calling copy on a moved-to worker thread transfers panic ownership to that thread.
    let out1 = Shared::default();
    let mut terminal1 = guard(&out1);
    let terminal1 = std::thread::spawn(move || {
        terminal1.copy("hi").unwrap();
        terminal1
    })
    .join()
    .unwrap();
    let caught = catch_unwind(AssertUnwindSafe(move || {
        let _terminal = terminal1;
        panic!("forced on the builder thread after worker copy");
    }));
    assert!(caught.is_err());
    let seen = at_hand_over().expect("the previous hook was reached");
    assert_eq!(count(&seen, LEAVE), 0, "the worker thread that called copy owns it now");
    assert_eq!(count(&out1.bytes(), LEAVE), 1);

    // 2. A panic on the worker thread that called copy restores via the panic hook.
    let out2 = Shared::default();
    let terminal2 = guard(&out2);
    let watched2 = out2.clone();
    let at_hook = std::thread::spawn(move || {
        WATCH.with(|watch| *watch.borrow_mut() = Some(watched2));
        AT_HAND_OVER.with(|seen| *seen.borrow_mut() = None);
        let mut terminal = terminal2;
        terminal.copy("hi").unwrap();
        let _ = catch_unwind(AssertUnwindSafe(move || {
            let _terminal = terminal;
            panic!("forced on the worker thread after copy");
        }));
        at_hand_over()
    })
    .join()
    .unwrap();
    assert_eq!(count(&at_hook.expect("the previous hook was reached"), LEAVE), 1);
    assert_eq!(count(&out2.bytes(), LEAVE), 1);
}

#[test]
fn a_move_beyond_the_terminal_addressing_saturates() {
    let _one = one_at_a_time();
    let bytes = drawn(&[Op::MoveTo(70_000, 1)]);
    assert!(has(&bytes, "\x1b[2;65535H"), "{bytes:?}");
}

#[test]
fn style_none_resets_the_colour_and_some_is_truecolor() {
    let _one = one_at_a_time();
    let plain = drawn(&[Op::Style(None, None, CellStyle::default())]);
    assert!(has(&plain, "\x1b[39m") && has(&plain, "\x1b[49m"), "{plain:?}");
    assert!(!has(&plain, "38;2") && !has(&plain, "48;2"), "{plain:?}");
    let colour = drawn(&[Op::Style(rgb(1, 2, 3), rgb(4, 5, 6), CellStyle::default())]);
    assert!(has(&colour, "\x1b[38;2;1;2;3m"), "{colour:?}");
    assert!(has(&colour, "\x1b[48;2;4;5;6m"), "{colour:?}");
    // Foreground and background are not swapped.
    let text = String::from_utf8(colour).unwrap();
    assert!(text.find("38;2;1;2;3").unwrap() < text.find("48;2;4;5;6").unwrap());
}

#[test]
fn each_attribute_is_set_and_each_absent_one_is_cleared() {
    let _one = one_at_a_time();
    let off = drawn(&[Op::Style(None, None, CellStyle::default())]);
    for cleared in ["\x1b[22m", "\x1b[23m", "\x1b[24m"] {
        assert!(has(&off, cleared), "{cleared:?} missing in {off:?}");
    }
    let on = drawn(&[Op::Style(None, None, CellStyle { bold: true, italic: true, underline: true })]);
    for set in ["\x1b[1m", "\x1b[3m", "\x1b[4m"] {
        assert!(has(&on, set), "{set:?} missing in {on:?}");
    }
    for cleared in ["\x1b[22m", "\x1b[23m", "\x1b[24m"] {
        assert!(!has(&on, cleared), "{cleared:?} present in {on:?}");
    }
    // One attribute at a time: the other two stay cleared.
    let bold = drawn(&[Op::Style(None, None, CellStyle { bold: true, ..CellStyle::default() })]);
    assert!(has(&bold, "\x1b[1m") && has(&bold, "\x1b[23m") && has(&bold, "\x1b[24m") && !has(&bold, "\x1b[22m"));
    let italic = drawn(&[Op::Style(None, None, CellStyle { italic: true, ..CellStyle::default() })]);
    assert!(has(&italic, "\x1b[3m") && has(&italic, "\x1b[22m") && has(&italic, "\x1b[24m") && !has(&italic, "\x1b[23m"));
    let underline = drawn(&[Op::Style(None, None, CellStyle { underline: true, ..CellStyle::default() })]);
    assert!(has(&underline, "\x1b[4m") && has(&underline, "\x1b[22m") && has(&underline, "\x1b[23m") && !has(&underline, "\x1b[24m"));
}

#[test]
fn print_writes_the_text_in_place() {
    let _one = one_at_a_time();
    let bytes = drawn(&[Op::MoveTo(0, 0), Op::Print("h\u{e9}llo".into())]);
    assert!(has(&bytes, "\x1b[1;1Hh\u{e9}llo"), "{bytes:?}");
}

/// What crossterm writes as bytes. On Windows, mouse capture is a console-mode call, not an escape
/// sequence, so it is not in the stream there.
const MOUSE: bool = cfg!(not(windows));
const ENTER: [(&str, bool); 5] = [("\x1b[?1049h", true), ("\x1b[?25l", true), ("\x1b[?1000h", MOUSE), ("\x1b[?1004h", true), ("\x1b[?2004h", true)];
const RESTORE: [(&str, bool); 5] = [("\x1b[?2004l", true), ("\x1b[?1004l", true), ("\x1b[?1000l", MOUSE), ("\x1b[?25h", true), ("\x1b[?1049l", true)];

fn modes(table: [(&'static str, bool); 5]) -> impl Iterator<Item = &'static str> {
    table.into_iter().filter(|(_, bytes)| *bytes).map(|(sequence, _)| sequence)
}

#[test]
fn entering_writes_every_mode_and_restoring_undoes_each() {
    let mut entered = Vec::new();
    write_enter(&mut entered).unwrap();
    for sequence in modes(ENTER) {
        assert!(has(&entered, sequence), "{sequence:?} missing from enter {entered:?}");
    }
    let mut restored = Vec::new();
    write_restore(&mut restored).unwrap();
    for sequence in modes(RESTORE) {
        assert!(has(&restored, sequence), "{sequence:?} missing from restore {restored:?}");
    }
    // The alternate screen is left last, so the user's screen returns after the modes are off.
    assert!(restored.ends_with(b"\x1b[?1049l"));
}

#[test]
fn dropping_the_guard_restores_once() {
    let _one = one_at_a_time();
    let out = Shared::default();
    let terminal = guard(&out);
    for sequence in modes(ENTER) {
        assert!(has(&out.bytes(), sequence), "{sequence:?}");
    }
    assert!(!has(&out.bytes(), "\x1b[?1049l"), "left before the guard dropped");
    drop(terminal);
    let bytes = out.bytes();
    for sequence in modes(RESTORE) {
        assert!(has(&bytes, sequence), "{sequence:?} missing after drop");
    }
    assert_eq!(count(&bytes, "\x1b[?1049l"), 1);
}

/// A writer whose next write after `arm` more succeeds fails once, then the writer is sound again.
struct Flaky {
    out: Shared,
    left: Arc<std::sync::atomic::AtomicIsize>,
}

impl Write for Flaky {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        use std::sync::atomic::Ordering::SeqCst;
        match self.left.load(SeqCst) {
            0 => {
                self.left.store(-1, SeqCst);
                return Err(io::Error::other("forced write failure"));
            }
            n if n > 0 => self.left.store(n - 1, SeqCst),
            _ => {}
        }
        self.out.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn an_error_mid_draw_does_not_leave_the_synchronized_update_open() {
    let _one = one_at_a_time();
    spy();
    let out = Shared::default();
    let left = Arc::new(std::sync::atomic::AtomicIsize::new(-1));
    let mut terminal = Terminal::start(Flaky { out: out.clone(), left: left.clone() }, false).unwrap();
    // The begin goes through; the cursor move after it fails.
    left.store(1, std::sync::atomic::Ordering::SeqCst);
    assert!(terminal.draw(&[Op::MoveTo(0, 0), Op::Print("x".into())]).is_err());
    assert_eq!(count(&out.bytes(), "\x1b[?2026h"), 1);
    assert_eq!(count(&out.bytes(), "\x1b[?2026l"), 0, "the frame never reached its end");
    drop(terminal);
    let bytes = String::from_utf8(out.bytes()).unwrap();
    let end = bytes.rfind("\x1b[?2026l").expect("the restore closes the open update");
    assert!(end < bytes.rfind(LEAVE).unwrap(), "closed before the alternate screen is left");
}

#[test]
fn a_panic_restores_on_the_owners_thread_the_main_thread_and_any_thread_when_nothing_unwinds() {
    let here = std::thread::current().id();
    let elsewhere = std::thread::spawn(|| std::thread::current().id()).join().unwrap();
    // Unwinding: the owner's panic restores; so does the main thread's, which ends the process
    // without running a guard that lives on another thread; another worker's panic leaves the guard.
    assert!(restores_here(false, false, here, here));
    assert!(restores_here(false, true, here, elsewhere));
    assert!(!restores_here(false, false, here, elsewhere));
    // Aborting: no Drop follows a panic anywhere, so every panic restores.
    assert!(restores_here(true, false, here, elsewhere));
    assert!(restores_here(true, true, here, elsewhere));
}

#[test]
fn a_guard_moved_to_a_render_thread_follows_its_user() {
    let _one = one_at_a_time();
    let out = Shared::default();
    let terminal = guard(&out);
    let watched = out.clone();
    let at_hook = std::thread::spawn(move || {
        WATCH.with(|watch| *watch.borrow_mut() = Some(watched));
        AT_HAND_OVER.with(|seen| *seen.borrow_mut() = None);
        let mut terminal = terminal;
        terminal.draw(&[Op::MoveTo(0, 0), Op::Print("x".into())]).unwrap();
        let _ = catch_unwind(AssertUnwindSafe(move || {
            let _terminal = terminal;
            panic!("forced on the render thread");
        }));
        at_hand_over()
    })
    .join()
    .unwrap();
    assert_eq!(count(&at_hook.expect("the previous hook was reached"), LEAVE), 1, "the thread that drew restores before its message");
    assert_eq!(count(&out.bytes(), LEAVE), 1);
}

#[test]
fn a_panic_on_the_thread_that_built_a_guard_it_gave_away_leaves_it_alone() {
    let _one = one_at_a_time();
    let out = Shared::default();
    let mut terminal = guard(&out);
    let terminal = std::thread::spawn(move || {
        terminal.draw(&[Op::MoveTo(0, 0), Op::Print("x".into())]).unwrap();
        terminal
    })
    .join()
    .unwrap();
    let caught = catch_unwind(AssertUnwindSafe(move || {
        let _terminal = terminal;
        panic!("forced on the thread that built it");
    }));
    assert!(caught.is_err());
    let seen = at_hand_over().expect("the previous hook was reached");
    assert_eq!(count(&seen, LEAVE), 0, "the render thread owns it now; this panic's unwinding drop restores");
    assert_eq!(count(&out.bytes(), LEAVE), 1);
}

#[test]
fn a_second_guard_is_refused_while_one_is_live() {
    let _one = one_at_a_time();
    let (first_out, second_out) = (Shared::default(), Shared::default());
    let first = guard(&first_out);
    let refused = Terminal::start(second_out.clone(), false).err().expect("a second guard while one is live");
    assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
    assert!(second_out.bytes().is_empty(), "the refused guard wrote nothing");
    // The first is untouched, and the refusal left no trace that blocks the next guard once it drops.
    assert!(first_out.bytes().windows(LEAVE.len()).all(|w| w != LEAVE.as_bytes()));
    drop(first);
    assert_eq!(count(&first_out.bytes(), LEAVE), 1);
    drop(Terminal::start(second_out.clone(), false).expect("a guard after the last one dropped"));
    assert_eq!(count(&second_out.bytes(), LEAVE), 1);
}

/// A writer that, once armed, stops inside its next write until the test lets it go: the drop is held
/// mid-restore at a point the test chooses, with no sleep and no timing assumption.
struct Gated {
    out: Shared,
    armed: Arc<std::sync::atomic::AtomicBool>,
    inside: Arc<std::sync::Barrier>,
    release: Arc<std::sync::Barrier>,
}

impl Write for Gated {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
            self.inside.wait();
            self.release.wait();
        }
        self.out.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn an_enter_racing_a_drop_is_refused_until_the_restore_is_done() {
    let _one = one_at_a_time();
    spy();
    let out = Shared::default();
    let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let inside = Arc::new(std::sync::Barrier::new(2));
    let release = Arc::new(std::sync::Barrier::new(2));
    let gated = Gated { out: out.clone(), armed: armed.clone(), inside: inside.clone(), release: release.clone() };
    let terminal = Terminal::start(gated, false).unwrap();
    armed.store(true, std::sync::atomic::Ordering::SeqCst);
    let dropping = std::thread::spawn(move || drop(terminal));
    // The drop is now inside its restore, holding the terminal. An enter on this thread must not get it.
    inside.wait();
    let racing = Terminal::start(Shared::default(), false);
    let refused = racing.as_ref().err().map(io::Error::kind);
    release.wait();
    dropping.join().unwrap();
    drop(racing);
    assert_eq!(refused, Some(io::ErrorKind::AlreadyExists), "a guard entered while the old one was still giving the terminal back");
    assert_eq!(count(&out.bytes(), LEAVE), 1);
    drop(Terminal::start(Shared::default(), false).expect("the slot is free once the restore is done"));
}
