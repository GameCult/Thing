//! The terminal's mode and bytes. `Terminal` is the guard (raw mode, alternate screen, hidden
//! cursor, mouse, focus and paste reporting, all undone when it drops, or by a panic on the thread
//! that owns it) and the writer that serializes `diff`'s operations as one synchronized update per
//! frame. It decides nothing about what is drawn.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError, TryLockError};
use std::thread::{self, ThreadId};

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{
    DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste, EnableFocusChange, EnableMouseCapture,
};
use crossterm::queue;
use crossterm::style::{Attribute, Color, Print, SetAttribute, SetBackgroundColor, SetForegroundColor};
use crossterm::terminal::{
    BeginSynchronizedUpdate, EndSynchronizedUpdate, EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use thing_contract::Rgba;

use crate::diff::Op;

/// What a guard holds, shared with the panic hook through `ACTIVE`. `entered` is claimed by whichever
/// restores first (the hook on a panic, `Drop` otherwise), so the restore is written once.
struct Shared<W> {
    out: Mutex<W>,
    entered: AtomicBool,
    raw: bool,
    /// The thread that last entered or drew through the guard: a panic there is a panic in the guard's
    /// user, and a guard moved to another thread is owned by whoever uses it.
    owner: Mutex<ThreadId>,
}

trait Restore: Send + Sync {
    fn owner(&self) -> ThreadId;
    fn restore(&self);
}

impl<W: Write + Send> Restore for Shared<W> {
    fn owner(&self) -> ThreadId {
        *self.owner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn restore(&self) {
        // The lock is held across a write: a panic inside one (on this thread) reaches the hook with
        // it taken, and the writer is the thing that panicked. `Drop` may never run (a second panic
        // during the unwind, or an abort), so the restore is made now, once: the escape bytes go to a
        // fresh stdout handle, best effort, and raw mode, which needs no writer, is given back.
        let mut out = match self.out.try_lock() {
            Ok(out) => out,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                if self.entered.swap(false, Ordering::SeqCst) {
                    let mut fresh = io::stdout();
                    let _ = write_restore(&mut fresh).and_then(|()| fresh.flush());
                    if self.raw {
                        let _ = disable_raw_mode();
                    }
                }
                return;
            }
        };
        if !self.entered.swap(false, Ordering::SeqCst) {
            return;
        }
        let _ = write_restore(&mut *out).and_then(|()| out.flush());
        if self.raw {
            let _ = disable_raw_mode();
        }
    }
}

/// The one guard that is entered, if any: the only terminal a panic hook may give back. Raw mode, the
/// alternate screen and the cursor belong to the process, not to a writer, so a second guard while
/// one lives is refused rather than left to take the first one's terminal when it drops.
static ACTIVE: Mutex<Option<Arc<dyn Restore>>> = Mutex::new(None);
static HOOK: Once = Once::new();

fn active() -> MutexGuard<'static, Option<Arc<dyn Restore>>> {
    ACTIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The guard's surface is `stdout`, `enter` and `draw`: the byte helpers and a way to enter without
/// raw mode are the crate's own, not a host's.
///
/// ```compile_fail
/// let _ = thing_tui::write_enter::<Vec<u8>>;
/// ```
///
/// ```compile_fail
/// let _ = thing_tui::write_restore::<Vec<u8>>;
/// ```
///
/// ```compile_fail
/// let _ = thing_tui::Terminal::enter_without_raw_mode(Vec::<u8>::new());
/// ```
pub struct Terminal<W: Write + Send + 'static> {
    shared: Arc<Shared<W>>,
}

impl Terminal<io::BufWriter<io::Stdout>> {
    /// Take the terminal over on stdout, buffered so a frame reaches the terminal in as few writes
    /// as it holds. See `enter` for what that does.
    pub fn stdout() -> io::Result<Self> {
        Self::enter(io::BufWriter::with_capacity(1 << 16, io::stdout()))
    }
}

impl<W: Write + Send + 'static> Terminal<W> {
    /// Enter the terminal modes on `out`: raw mode, alternate screen, hidden cursor, mouse capture,
    /// focus and paste reporting. Until the guard drops, a panic on this thread gives the terminal
    /// back before the previous panic hook speaks, so its message lands on the user's screen; a
    /// panic on another thread leaves it alone. The first guard of the process installs that hook,
    /// chained ahead of the hook already there.
    ///
    /// One guard may be live in a process: raw mode and the screen modes are the process's, so a second
    /// `enter` or `stdout()` while one is alive fails with `AlreadyExists`.
    pub fn enter(out: W) -> io::Result<Self> {
        Self::start(out, true)
    }

    fn start(out: W, raw: bool) -> io::Result<Self> {
        HOOK.call_once(install_panic_hook);
        let mut slot = active();
        if slot.is_some() {
            return Err(io::Error::new(io::ErrorKind::AlreadyExists, "a terminal guard is already live in this process"));
        }
        if raw {
            enable_raw_mode()?;
        }
        // Registered before anything is written, so a failure part-way still restores on drop.
        let shared = Arc::new(Shared { out: Mutex::new(out), entered: AtomicBool::new(true), raw, owner: Mutex::new(thread::current().id()) });
        *slot = Some(shared.clone());
        drop(slot);
        let terminal = Self { shared };
        {
            let mut out = terminal.out();
            write_enter(&mut *out)?;
            out.flush()?;
        }
        Ok(terminal)
    }

    fn out(&self) -> MutexGuard<'_, W> {
        self.shared.out.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Serialize `ops` as one synchronized update and flush once. No ops write nothing.
    pub fn draw(&mut self, ops: &[Op]) -> io::Result<()> {
        *self.shared.owner.lock().unwrap_or_else(PoisonError::into_inner) = thread::current().id();
        if ops.is_empty() {
            return Ok(());
        }
        let mut out = self.out();
        queue!(out, BeginSynchronizedUpdate)?;
        for op in ops {
            match op {
                Op::MoveTo(col, row) => queue!(out, MoveTo(clamp(*col), clamp(*row)))?,
                Op::Style(fg, bg, style) => queue!(
                    out,
                    SetForegroundColor(color(fg)),
                    SetBackgroundColor(color(bg)),
                    SetAttribute(if style.bold { Attribute::Bold } else { Attribute::NormalIntensity }),
                    SetAttribute(if style.italic { Attribute::Italic } else { Attribute::NoItalic }),
                    SetAttribute(if style.underline { Attribute::Underlined } else { Attribute::NoUnderline }),
                )?,
                Op::Print(text) => queue!(out, Print(text))?,
            }
        }
        queue!(out, EndSynchronizedUpdate)?;
        out.flush()
    }

    /// Park and show the hardware cursor at `(col, row)`, or hide it when `None`.
    /// Flushes outside synchronized updates so cursor updates work even after `draw(&[])`.
    pub fn set_cursor(&mut self, pos: Option<(u16, u16)>) -> io::Result<()> {
        *self.shared.owner.lock().unwrap_or_else(PoisonError::into_inner) = thread::current().id();
        let mut out = self.out();
        match pos {
            Some((col, row)) => queue!(out, MoveTo(col.min(u16::MAX - 1), row.min(u16::MAX - 1)), Show)?,
            None => queue!(out, Hide)?,
        }
        out.flush()
    }

    /// Write `text` to the terminal clipboard via OSC 52 (`\x1b]52;c;<base64>\x1b\\`).
    /// Flushes outside synchronized updates so clipboard writes work even after `draw(&[])`.
    pub fn copy(&mut self, text: &str) -> io::Result<()> {
        *self.shared.owner.lock().unwrap_or_else(PoisonError::into_inner) = thread::current().id();
        let mut out = self.out();
        write!(out, "\x1b]52;c;{}\x1b\\", encode_base64(text.as_bytes()))?;
        out.flush()
    }
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3f) as usize] as char } else { '=' });
    }
    out
}

impl<W: Write + Send + 'static> Drop for Terminal<W> {
    fn drop(&mut self) {
        // Restore first, then free the slot: an enter that races this drop is refused until the
        // terminal is given back, so the restore never runs over a new guard.
        self.shared.restore();
        *active() = None;
    }
}

/// crossterm adds one to a coordinate to make it 1-based, so the last it can write is `u16::MAX - 1`.
fn clamp(n: usize) -> u16 {
    u16::try_from(n).unwrap_or(u16::MAX).min(u16::MAX - 1)
}

/// Paint already composited alpha; `None` is the terminal's own colour.
fn color(c: &Option<Rgba>) -> Color {
    match c {
        Some(c) => Color::Rgb { r: c.r, g: c.g, b: c.b },
        None => Color::Reset,
    }
}

/// crossterm 0.29 refuses bracketed paste on the legacy Windows console API; there a paste
/// arrives as key events, so the refusal is not a failure.
fn tolerate(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error) if error.kind() == io::ErrorKind::Unsupported => Ok(()),
        other => other,
    }
}

/// The bytes that enter the modes (raw mode is not a byte sequence and is set apart).
fn write_enter<W: Write>(out: &mut W) -> io::Result<()> {
    queue!(out, EnterAlternateScreen, Hide, EnableMouseCapture, EnableFocusChange)?;
    tolerate(queue!(out, EnableBracketedPaste))
}

/// The bytes that undo `write_enter`, every one attempted even when an earlier one failed. A frame
/// that failed part-way left its synchronized update open, so that is closed first: a terminal
/// that holds the display until the update ends would not paint the screen restored after it.
fn write_restore<W: Write>(out: &mut W) -> io::Result<()> {
    let update = queue!(out, EndSynchronizedUpdate);
    let paste = tolerate(queue!(out, DisableBracketedPaste));
    let rest = queue!(out, DisableFocusChange, DisableMouseCapture, Show, LeaveAlternateScreen);
    update.and(paste).and(rest)
}

/// Whether a panic on `here` gives back the terminal a guard owned by `owner` holds. The panic that
/// ends the process always does: any thread where panics abort, and the main thread (whose panic
/// exits the process without running a guard that lives on another thread). A panic on the owner
/// restores so its message does not print on the alternate screen. Any other worker's panic unwinds
/// without touching the UI, and the owner's `Drop` runs in due course.
fn restores_here(abort: bool, is_main: bool, owner: ThreadId, here: ThreadId) -> bool {
    abort || is_main || owner == here
}

/// Chain a hook ahead of the current one: a panic that `restores_here` gives the live guard's terminal
/// back before the previous hook prints, and any other panic goes to the previous hook alone.
fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let live = active().clone();
        if let Some(guard) = live
            && restores_here(cfg!(panic = "abort"), thread::current().name() == Some("main"), guard.owner(), thread::current().id())
        {
            guard.restore();
        }
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::tolerate;

    #[test]
    fn only_an_unsupported_mode_is_tolerated() {
        assert!(tolerate(Ok(())).is_ok());
        assert!(tolerate(Err(io::Error::from(io::ErrorKind::Unsupported))).is_ok());
        let other = tolerate(Err(io::Error::from(io::ErrorKind::BrokenPipe))).unwrap_err();
        assert_eq!(other.kind(), io::ErrorKind::BrokenPipe);
    }
}

#[cfg(test)]
mod guard_tests;
