//! Synthetic input injection, backed by enigo 0.6.1.
//!
//! # Threading model
//!
//! `enigo::Enigo` is a stateful, platform-specific handle (event source, held
//! keys, double-click tracking) and creating it can fail (macOS Accessibility
//! permission). It is therefore never handed to callers. Instead the first
//! [`inject`] call spawns one dedicated OS thread named `lanlink-input` which
//! owns the `Enigo` and handles one [`InputEvent`] at a time. [`inject`] sends
//! the event over an `mpsc` channel and blocks until the worker replies.
//!
//! Consequences:
//! * [`inject`] is safe to call from Tokio worker threads, blocking threads,
//!   the UI thread — any thread — and concurrently; events are serialized in
//!   send order by the worker.
//! * Input injection never requires the *calling* thread to be the main thread
//!   (Windows `SendInput` has no such requirement; macOS CGEvent posting from
//!   the worker thread is what enigo itself does).
//! * A panicking backend call is caught, the `Enigo` is dropped/recreated on
//!   the next event, and the caller gets an error instead of a poisoned worker.
//! * If the worker thread cannot be spawned, or the backend cannot be created
//!   (e.g. macOS Accessibility not granted), [`inject`] returns a descriptive
//!   error. Backend creation is retried on the next event, so granting the
//!   permission and retrying works without restarting the app.
//!
//! # Semantics
//!
//! Coordinates are normalized `0.0..=1.0` over the captured primary display
//! (see the crate docs). Each event is self-contained: mouse events move first,
//! then click/scroll at that position; modifier keys are pressed before the
//! click and released afterwards (even if the click fails).
//!
//! Wheel convention (egui-compatible): `dy > 0` scrolls **up** (content moves
//! down, revealing things above); `dx > 0` moves content **right** (as when
//! swiping right on a trackpad). enigo's `scroll` uses the opposite sign on
//! both axes (positive = down / right), so both are negated in [`dispatch`].
//! `dx`/`dy` are measured in wheel notches (egui `MouseWheel` `Line` delta:
//! `1.0` = one detent). Fractional deltas accumulate in the worker across
//! events so trackpad-style sub-notch input still scrolls; a single event is
//! capped at ±100 notches.
//!
//! # Known limitations
//!
//! * `KeyCode::Insert` has no `enigo::Key` equivalent on macOS; injecting it
//!   there returns an error (Windows maps it to `Key::Insert`).
//! * On Windows, key chords use the native virtual-key variants (`Key::A`,
//!   `Key::Num0`, `Key::OEM*`), so `Ctrl+A` / `Ctrl+C` work independently of
//!   the active keyboard layout. Punctuation is mapped by US-layout key
//!   position (`VK_OEM_*`). `Text` bypasses key codes entirely (Unicode).
//! * `KeyChord` on macOS maps letters/digits/punctuation through
//!   `Key::Unicode`, which enigo resolves against the current keyboard layout.
//! * Synthetic events cannot bypass the secure desktop (UAC prompt, lock
//!   screen); `SendInput`/CGEvent are silently ignored there by Windows.
//! * An elevated window cannot receive input from a non-elevated process
//!   (Windows UIPI); check [`crate::permission_status`]`.elevated`.

use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use lanlink_core::protocol::{InputEvent, KeyCode, Modifiers, MouseButton};

/// How long `inject` waits for the worker to finish an event before giving up.
/// Normal events take a few milliseconds; a stuck backend surfaces as an error
/// instead of hanging the caller forever.
const WORKER_REPLY_TIMEOUT: Duration = Duration::from_secs(10);

/// Upper bound on wheel steps a single event may contribute (protects against
/// absurd/garbage deltas from the network).
const MAX_WHEEL_STEPS_PER_EVENT: i32 = 100;

/// Turn clipboard-style line endings into the single `\n` separator consumed
/// by [`typing_parts`]. Without this, CRLF would type an extra return and a
/// lone CR would reach the target as an unsupported Unicode control character.
fn normalize_text_for_typing(text: &str) -> String {
    let mut normalized = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            normalized.push('\n');
        } else {
            normalized.push(ch);
        }
    }
    normalized
}

#[derive(Debug, PartialEq, Eq)]
enum TypingPart<'a> {
    Text(&'a str),
    Return,
    Tab,
}

/// Split normalized text into literal chunks and explicit Return/Tab keys.
/// enigo's Windows `text()` emits both a physical Return/Tab and a Unicode
/// packet for a newline/tab, so separators are typed separately here and only
/// the literal chunks are passed to `text()`.
fn typing_parts(normalized: &str) -> Vec<TypingPart<'_>> {
    let mut parts = Vec::new();
    for (line_index, line) in normalized.split('\n').enumerate() {
        if line_index > 0 {
            parts.push(TypingPart::Return);
        }
        for (piece_index, piece) in line.split('\t').enumerate() {
            if piece_index > 0 {
                parts.push(TypingPart::Tab);
            }
            if !piece.is_empty() {
                parts.push(TypingPart::Text(piece));
            }
        }
    }
    parts
}

/// A unit of work for the input worker: an event plus a one-shot reply channel.
struct Job {
    event: InputEvent,
    reply: SyncSender<Result<(), String>>,
}

/// Handle to the input worker thread. `Sender` is `Send` but not `Sync`, so it
/// lives behind a mutex that is held only for the non-blocking `send` call.
struct Worker {
    tx: Mutex<Sender<Job>>,
}

/// The worker is started lazily, once per process. `Err` stores why the thread
/// could not be spawned.
static WORKER: OnceLock<Result<Worker, String>> = OnceLock::new();

/// Inject one input event into this machine.
///
/// Coordinates are normalized `0.0..=1.0` relative to the captured primary
/// display (values are clamped; NaN behaves like `0.0`). See the module docs
/// for the exact wheel and modifier semantics.
///
/// Blocks the calling thread until the dedicated input worker has finished the
/// event (normally well under a millisecond on Windows, plus enigo's small
/// per-event delays on macOS). Must not be called from an async executor's
/// single-threaded runtime thread in a tight loop; use `spawn_blocking` for
/// high-rate streams if latency of other tasks matters. It is safe to call
/// from any thread and concurrently — events are processed one at a time in
/// the order the worker receives them.
///
/// # Errors
///
/// * The input worker thread could not be started.
/// * The native input backend could not be initialized (on macOS this is
///   usually missing Accessibility permission; the error says so).
/// * enigo rejected the event (for example `Text` containing a NUL byte, or a
///   key that has no mapping on this platform).
/// * The worker panicked or did not answer within 10 seconds.
pub fn inject(event: &InputEvent) -> Result<()> {
    let worker = match WORKER.get_or_init(start_worker) {
        Ok(worker) => worker,
        Err(reason) => bail!("input worker is unavailable: {reason}"),
    };

    let (reply_tx, reply_rx) = mpsc::sync_channel::<Result<(), String>>(1);
    let job = Job {
        event: event.clone(),
        reply: reply_tx,
    };

    {
        // Hold the lock only while enqueueing; waiting for the reply happens
        // outside the lock so concurrent callers can queue up.
        let tx = worker
            .tx
            .lock()
            .map_err(|_| anyhow!("input worker queue lock was poisoned"))?;
        tx.send(job)
            .map_err(|_| anyhow!("input worker thread is no longer running"))?;
    }

    match reply_rx.recv_timeout(WORKER_REPLY_TIMEOUT) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(message)) => Err(anyhow!(message)),
        Err(mpsc::RecvTimeoutError::Timeout) => Err(anyhow!(
            "input worker did not finish the event within {}s",
            WORKER_REPLY_TIMEOUT.as_secs()
        )),
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            Err(anyhow!("input worker stopped unexpectedly before replying"))
        }
    }
}

/// Spawn the dedicated input worker thread. Runs inside `OnceLock::get_or_init`.
fn start_worker() -> Result<Worker, String> {
    let (tx, rx) = mpsc::channel::<Job>();
    std::thread::Builder::new()
        .name("lanlink-input".to_string())
        .spawn(move || worker_main(rx))
        .map_err(|e| format!("failed to spawn the `lanlink-input` thread: {e}"))?;
    Ok(Worker { tx: Mutex::new(tx) })
}

/// Worker-thread state. Everything here is touched only by the worker thread.
struct WorkerState {
    enigo: Option<Enigo>,
    /// Fractional wheel remainder (in notches, egui sign convention) per axis.
    wheel_x: f32,
    wheel_y: f32,
}

impl WorkerState {
    fn new() -> Self {
        Self {
            enigo: None,
            wheel_x: 0.0,
            wheel_y: 0.0,
        }
    }
}

/// Main loop of the `lanlink-input` thread: run jobs until every sender is gone
/// (never happens in practice because the static `Worker` keeps one).
fn worker_main(rx: Receiver<Job>) {
    let mut state = WorkerState::new();
    while let Ok(job) = rx.recv() {
        // The worker must survive a panic in enigo / our dispatch code: drop
        // the backend (state is reset) and report the failure to this caller.
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            dispatch(&mut state, &job.event)
        }));
        let result = match outcome {
            Ok(result) => result,
            Err(_) => {
                state = WorkerState::new();
                Err("input injection panicked; the input backend was reset".to_string())
            }
        };
        // The caller may have timed out and dropped its receiver; ignore that.
        let _ = job.reply.send(result);
    }
}

/// Lazily create the `Enigo` handle on the worker thread.
///
/// Creation is retried on every event while it fails, so on macOS the user can
/// grant Accessibility permission (via [`crate::request_permissions`]) and the
/// next event will start working without restarting LanLink.
fn ensure_enigo(slot: &mut Option<Enigo>) -> Result<&mut Enigo, String> {
    if slot.is_none() {
        // Prompts are an explicit user action (`request_permissions`); never
        // pop a system dialog as a side effect of an incoming remote event.
        let settings = Settings {
            open_prompt_to_get_permissions: false,
            ..Settings::default()
        };
        match Enigo::new(&settings) {
            Ok(enigo) => *slot = Some(enigo),
            Err(err) => return Err(backend_init_error(&err)),
        }
    }
    slot.as_mut()
        .ok_or_else(|| "input backend was not initialized".to_string())
}

/// Turn an `enigo::NewConError` into an actionable message.
fn backend_init_error(err: &enigo::NewConError) -> String {
    #[cfg(target_os = "macos")]
    {
        if matches!(err, enigo::NewConError::NoPermission) {
            return "input injection is not permitted: grant Accessibility access in \
                    System Settings → Privacy & Security → Accessibility, then try again \
                    (macOS may require restarting LanLink for the grant to take effect)"
                .to_string();
        }
    }
    format!("failed to initialize the input backend (enigo): {err}")
}

/// Execute one event. Runs on the worker thread only.
fn dispatch(state: &mut WorkerState, event: &InputEvent) -> Result<(), String> {
    // Split the borrow so the wheel accumulators can be updated while `enigo`
    // is mutably borrowed.
    let WorkerState {
        enigo,
        wheel_x,
        wheel_y,
    } = state;
    let enigo = ensure_enigo(enigo)?;

    match event {
        InputEvent::MouseMove { x, y } => {
            let (px, py) = pointer_position(enigo, *x, *y)?;
            enigo
                .move_mouse(px, py, Coordinate::Abs)
                .map_err(|e| format!("failed to move the pointer: {e}"))
        }

        InputEvent::MouseButton {
            button,
            pressed,
            x,
            y,
            modifiers,
        } => {
            // Move to the target position *before* pressing any modifier so the
            // pointer does not travel while e.g. Shift is held.
            let (px, py) = pointer_position(enigo, *x, *y)?;
            enigo
                .move_mouse(px, py, Coordinate::Abs)
                .map_err(|e| format!("failed to move the pointer for a mouse button event: {e}"))?;

            let button = match button {
                MouseButton::Left => Button::Left,
                MouseButton::Right => Button::Right,
                MouseButton::Middle => Button::Middle,
            };
            let direction = if *pressed {
                Direction::Press
            } else {
                Direction::Release
            };

            with_modifiers(enigo, modifiers, |enigo| {
                enigo.button(button, direction).map_err(|e| {
                    format!(
                        "failed to {} the {button:?} mouse button: {e}",
                        if *pressed { "press" } else { "release" }
                    )
                })
            })
        }

        InputEvent::Wheel { dx, dy, x, y } => {
            let (px, py) = pointer_position(enigo, *x, *y)?;
            enigo
                .move_mouse(px, py, Coordinate::Abs)
                .map_err(|e| format!("failed to move the pointer for a wheel event: {e}"))?;

            // egui: positive dy = content moves down = wheel up.
            // enigo: positive vertical length = wheel down. Negate.
            // egui: positive dx = content moves right (swipe right) = scroll left.
            // enigo: positive horizontal length = wheel right. Negate.
            let vertical = take_wheel_steps(wheel_y, *dy);
            let horizontal = take_wheel_steps(wheel_x, *dx);

            if vertical != 0 {
                enigo
                    .scroll(-vertical, Axis::Vertical)
                    .map_err(|e| format!("vertical scroll failed: {e}"))?;
            }
            if horizontal != 0 {
                enigo
                    .scroll(-horizontal, Axis::Horizontal)
                    .map_err(|e| format!("horizontal scroll failed: {e}"))?;
            }
            Ok(())
        }

        InputEvent::KeyChord { key, modifiers } => {
            let enigo_key =
                keycode_to_enigo(*key).map_err(|e| format!("cannot inject key {key:?}: {e}"))?;
            with_modifiers(enigo, modifiers, |enigo| {
                enigo
                    .key(enigo_key, Direction::Click)
                    .map_err(|e| format!("failed to press key {key:?}: {e}"))
            })
        }

        InputEvent::Text { text } => {
            if text.is_empty() {
                return Ok(());
            }
            if text.contains('\0') {
                return Err("text contains a NUL character, which cannot be typed".to_string());
            }
            // enigo's text() enters arbitrary Unicode: on Windows as
            // KEYEVENTF_UNICODE packets (layout/IME independent, so Chinese
            // works directly), on macOS via CGEventKeyboardSetUnicodeString.
            // Send line breaks and tabs as single physical keys instead of
            // letting enigo's text() also emit Unicode control packets.
            let normalized = normalize_text_for_typing(text);
            for part in typing_parts(&normalized) {
                match part {
                    TypingPart::Text(chunk) => enigo.text(chunk).map_err(|e| {
                        format!(
                            "failed to inject text ({} chars): {e}",
                            text.chars().count()
                        )
                    })?,
                    TypingPart::Return => enigo
                        .key(Key::Return, Direction::Click)
                        .map_err(|e| format!("failed to press Return while injecting text: {e}"))?,
                    TypingPart::Tab => enigo
                        .key(Key::Tab, Direction::Click)
                        .map_err(|e| format!("failed to press Tab while injecting text: {e}"))?,
                }
            }
            Ok(())
        }
    }
}

/// Press the enabled modifier keys, run `action`, then release the modifiers in
/// reverse order — even when `action` fails or a press fails halfway.
///
/// Release errors are reported only when nothing else failed (the press or
/// action error is more useful to the caller).
fn with_modifiers<F>(enigo: &mut Enigo, modifiers: &Modifiers, action: F) -> Result<(), String>
where
    F: FnOnce(&mut Enigo) -> Result<(), String>,
{
    let mut pressed: Vec<Key> = Vec::with_capacity(4);
    let mut first_error: Option<String> = None;

    for key in modifier_keys(modifiers) {
        match enigo.key(key, Direction::Press) {
            Ok(()) => pressed.push(key),
            Err(e) => {
                first_error = Some(format!("failed to press modifier {key:?}: {e}"));
                break;
            }
        }
    }

    if first_error.is_none() {
        if let Err(e) = action(enigo) {
            first_error = Some(e);
        }
    }

    for key in pressed.into_iter().rev() {
        if let Err(e) = enigo.key(key, Direction::Release) {
            if first_error.is_none() {
                first_error = Some(format!("failed to release modifier {key:?}: {e}"));
            }
        }
    }

    match first_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// The modifier keys to hold, in a fixed press order: Ctrl, Alt, Shift, Meta.
/// (They are released in reverse order by [`with_modifiers`].)
fn modifier_keys(modifiers: &Modifiers) -> Vec<Key> {
    let mut keys = Vec::with_capacity(4);
    if modifiers.ctrl {
        keys.push(Key::Control);
    }
    if modifiers.alt {
        keys.push(Key::Alt);
    }
    if modifiers.shift {
        keys.push(Key::Shift);
    }
    if modifiers.meta {
        // Windows key on Windows, Command on macOS, Super on Linux.
        keys.push(Key::Meta);
    }
    keys
}

// ---------------------------------------------------------------------------
// Coordinate conversion
// ---------------------------------------------------------------------------

/// Map one normalized axis value (`0.0..=1.0` over the captured primary
/// display) to an integer coordinate in `0..=extent-1`.
///
/// * NaN is treated as `0.0`; infinities and out-of-range values are clamped.
/// * `1.0` maps to the last pixel/point (`extent - 1`), never one past it.
/// * `extent == 0` (no display) yields 0; callers reject such extents earlier.
pub(crate) fn normalized_to_axis(value: f32, extent: u32) -> i32 {
    if extent == 0 {
        return 0;
    }
    let last = (extent - 1) as f32;
    let value = if value.is_nan() { 0.0 } else { value };
    (value.clamp(0.0, 1.0) * last).round() as i32
}

/// Convert normalized coordinates into the absolute coordinate space enigo
/// expects for `move_mouse(..., Coordinate::Abs)`, clamped to the primary
/// display's addressable range.
fn pointer_position(enigo: &Enigo, x: f32, y: f32) -> Result<(i32, i32), String> {
    let (width, height) = pointer_extent(enigo)?;
    Ok((normalized_to_axis(x, width), normalized_to_axis(y, height)))
}

/// Extent (in enigo's absolute coordinate units) of the primary display.
///
/// **Windows.** `enigo::Mouse::move_mouse(x, y, Coordinate::Abs)` reads
/// `GetSystemMetrics(SM_CXSCREEN/SM_CYSCREEN)` *itself* and rescales the given
/// `(x, y)` from `0..=w-1` to `0..=65535`, then sends `MOUSEEVENTF_ABSOLUTE`
/// without `MOUSEEVENTF_VIRTUALDESK` — i.e. the coordinates address the primary
/// monitor only, with `(0, 0)` at its top-left, even when another monitor sits
/// at negative virtual-screen coordinates. We therefore scale normalized
/// values by the very same `main_display()` extent enigo will divide by, which
/// keeps the two mappings consistent no matter whether the calling process is
/// DPI-aware: if `SM_CXSCREEN` returns logical pixels (DPI-unaware process) the
/// linear mapping `norm -> (norm * (w-1)) * 65535 / (w-1) = norm * 65535` is
/// unchanged; only rounding differs by well under one pixel. (The capture path
/// separately pins its thread to per-monitor DPI awareness, so the frame is
/// always full physical resolution.)
#[cfg(target_os = "windows")]
fn pointer_extent(enigo: &Enigo) -> Result<(u32, u32), String> {
    let (w, h) = enigo
        .main_display()
        .map_err(|e| format!("enigo could not read the primary display size: {e}"))?;
    if w <= 0 || h <= 0 {
        return Err(format!(
            "enigo reported an invalid primary display size ({w}x{h})"
        ));
    }
    Ok((w as u32, h as u32))
}

/// **macOS.** The two backends use different units and this is the one place
/// that reconciles them:
///
/// * xcap captures with `CGWindowListCreateImage` over `CGDisplayBounds`: the
///   resulting `RgbaImage` is in **physical pixels** (`bounds * scale_factor`),
///   which is what normalized coordinates are relative to.
/// * enigo's `move_mouse(x, y, Coordinate::Abs)` hands `(x, y)` straight to
///   `CGEventCreateMouseEvent`, whose global display coordinate space is in
///   **points** (logical units; main display origin at top-left, y down).
///   enigo's own `main_display()` returns `CGDisplay::main().pixels_wide()`
///   (physical pixels), so it cannot be used for this conversion on a Retina
///   display.
/// * xcap's `Monitor::width()/height()` are `CGDisplayBounds` sizes, i.e. the
///   logical point dimensions of the display. Scaling the normalized value by
///   those gives the point coordinate CGEvent expects, whatever the Retina
///   scale factor (e.g. 2.0 on a 2880x1800-pixel / 1440x900-point panel).
///
/// This branch cannot be compiled or exercised on Windows; the reasoning is
/// documented in README.md. It avoids any AppKit/NSScreen call, so it is safe
/// on the worker thread.
#[cfg(target_os = "macos")]
fn pointer_extent(_enigo: &Enigo) -> Result<(u32, u32), String> {
    let monitors =
        xcap::Monitor::all().map_err(|e| format!("xcap failed to enumerate monitors: {e}"))?;
    let monitor = monitors
        .into_iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .ok_or_else(|| "xcap found no primary (main) monitor".to_string())?;
    let width = monitor
        .width()
        .map_err(|e| format!("xcap failed to read the primary monitor width: {e}"))?;
    let height = monitor
        .height()
        .map_err(|e| format!("xcap failed to read the primary monitor height: {e}"))?;
    if width == 0 || height == 0 {
        return Err(format!(
            "xcap reported an invalid primary display size ({width}x{height})"
        ));
    }
    Ok((width, height))
}

/// Fallback for platforms other than Windows/macOS (not a supported target):
/// use enigo's own display extent, like Windows.
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn pointer_extent(enigo: &Enigo) -> Result<(u32, u32), String> {
    let (w, h) = enigo
        .main_display()
        .map_err(|e| format!("enigo could not read the primary display size: {e}"))?;
    if w <= 0 || h <= 0 {
        return Err(format!(
            "enigo reported an invalid primary display size ({w}x{h})"
        ));
    }
    Ok((w as u32, h as u32))
}

// ---------------------------------------------------------------------------
// Wheel conversion
// ---------------------------------------------------------------------------

/// Add `delta` (in wheel notches, egui sign convention) to a per-axis
/// accumulator and return the whole scroll steps to emit now, keeping the
/// fractional remainder for the next event.
///
/// `NaN`/infinite deltas are ignored. Each event contributes at most
/// `MAX_WHEEL_STEPS_PER_EVENT` notches (both the delta and the accumulator are
/// clamped), so a corrupted remote value can never cause an unbounded scroll.
/// The returned value still uses the egui sign convention; the caller negates
/// it for enigo.
fn take_wheel_steps(accumulator: &mut f32, delta: f32) -> i32 {
    if !delta.is_finite() {
        return 0;
    }
    let limit = MAX_WHEEL_STEPS_PER_EVENT as f32;
    *accumulator = (*accumulator + delta.clamp(-limit, limit)).clamp(-limit, limit);
    let steps = accumulator.trunc();
    *accumulator -= steps;
    steps as i32
}

// ---------------------------------------------------------------------------
// KeyCode -> enigo::Key
// ---------------------------------------------------------------------------

/// Map every [`KeyCode`] to an `enigo::Key` suitable for a chord (modifiers are
/// held by the caller). Returns `Err` only where enigo has no equivalent for
/// this platform (`KeyCode::Insert` on macOS).
///
/// **Windows.** Letters and digits use enigo's native virtual-key variants
/// (`Key::A`..`Key::Z`, `Key::Num0`..`Key::Num9`), which map to layout
/// independent `VK_A`.. / `VK_0`.. codes. Using `Key::Unicode('0')` instead
/// would go through `VkKeyScanExW` and break on layouts where digits need
/// Shift (the returned shift state leaks into the virtual-key value). The
/// punctuation keys use the US-layout `VK_OEM_*` positions (`Minus` ->
/// `VK_OEM_MINUS`, `Semicolon` -> `VK_OEM_1`, ...), i.e. physical key
/// positions, which is the conventional behaviour for remote-control chords.
///
/// **macOS / others.** enigo has no portable punctuation or letter variants
/// there, so `Key::Unicode(char)` is used; enigo resolves it through the
/// current keyboard layout (and on macOS applies the held modifiers to the
/// resulting key code).
#[cfg(target_os = "windows")]
pub(crate) fn keycode_to_enigo(key: KeyCode) -> Result<Key, String> {
    use KeyCode::*;
    let key = match key {
        A => Key::A,
        B => Key::B,
        C => Key::C,
        D => Key::D,
        E => Key::E,
        F => Key::F,
        G => Key::G,
        H => Key::H,
        I => Key::I,
        J => Key::J,
        K => Key::K,
        L => Key::L,
        M => Key::M,
        N => Key::N,
        O => Key::O,
        P => Key::P,
        Q => Key::Q,
        R => Key::R,
        S => Key::S,
        T => Key::T,
        U => Key::U,
        V => Key::V,
        W => Key::W,
        X => Key::X,
        Y => Key::Y,
        Z => Key::Z,
        Digit0 => Key::Num0,
        Digit1 => Key::Num1,
        Digit2 => Key::Num2,
        Digit3 => Key::Num3,
        Digit4 => Key::Num4,
        Digit5 => Key::Num5,
        Digit6 => Key::Num6,
        Digit7 => Key::Num7,
        Digit8 => Key::Num8,
        Digit9 => Key::Num9,
        F1 => Key::F1,
        F2 => Key::F2,
        F3 => Key::F3,
        F4 => Key::F4,
        F5 => Key::F5,
        F6 => Key::F6,
        F7 => Key::F7,
        F8 => Key::F8,
        F9 => Key::F9,
        F10 => Key::F10,
        F11 => Key::F11,
        F12 => Key::F12,
        Enter => Key::Return,
        Escape => Key::Escape,
        Tab => Key::Tab,
        Backspace => Key::Backspace,
        Delete => Key::Delete,
        Insert => Key::Insert,
        Home => Key::Home,
        End => Key::End,
        PageUp => Key::PageUp,
        PageDown => Key::PageDown,
        ArrowUp => Key::UpArrow,
        ArrowDown => Key::DownArrow,
        ArrowLeft => Key::LeftArrow,
        ArrowRight => Key::RightArrow,
        Space => Key::Space,
        // US-layout physical positions: VK_OEM_MINUS, VK_OEM_PLUS,
        // VK_OEM_COMMA, VK_OEM_PERIOD, VK_OEM_2 (/), VK_OEM_1 (;), VK_OEM_7 ('),
        // VK_OEM_3 (`), VK_OEM_4 ([), VK_OEM_6 (]), VK_OEM_5 (\).
        Minus => Key::OEMMinus,
        Equal => Key::OEMPlus,
        Comma => Key::OEMComma,
        Period => Key::OEMPeriod,
        Slash => Key::OEM2,
        Semicolon => Key::OEM1,
        Quote => Key::OEM7,
        Backquote => Key::OEM3,
        BracketLeft => Key::OEM4,
        BracketRight => Key::OEM6,
        Backslash => Key::OEM5,
        CapsLock => Key::CapsLock,
    };
    Ok(key)
}

/// Non-Windows mapping: `Key::Unicode` for letters, digits and punctuation.
#[cfg(not(target_os = "windows"))]
pub(crate) fn keycode_to_enigo(key: KeyCode) -> Result<Key, String> {
    use KeyCode::*;
    let key = match key {
        A => Key::Unicode('a'),
        B => Key::Unicode('b'),
        C => Key::Unicode('c'),
        D => Key::Unicode('d'),
        E => Key::Unicode('e'),
        F => Key::Unicode('f'),
        G => Key::Unicode('g'),
        H => Key::Unicode('h'),
        I => Key::Unicode('i'),
        J => Key::Unicode('j'),
        K => Key::Unicode('k'),
        L => Key::Unicode('l'),
        M => Key::Unicode('m'),
        N => Key::Unicode('n'),
        O => Key::Unicode('o'),
        P => Key::Unicode('p'),
        Q => Key::Unicode('q'),
        R => Key::Unicode('r'),
        S => Key::Unicode('s'),
        T => Key::Unicode('t'),
        U => Key::Unicode('u'),
        V => Key::Unicode('v'),
        W => Key::Unicode('w'),
        X => Key::Unicode('x'),
        Y => Key::Unicode('y'),
        Z => Key::Unicode('z'),
        Digit0 => Key::Unicode('0'),
        Digit1 => Key::Unicode('1'),
        Digit2 => Key::Unicode('2'),
        Digit3 => Key::Unicode('3'),
        Digit4 => Key::Unicode('4'),
        Digit5 => Key::Unicode('5'),
        Digit6 => Key::Unicode('6'),
        Digit7 => Key::Unicode('7'),
        Digit8 => Key::Unicode('8'),
        Digit9 => Key::Unicode('9'),
        F1 => Key::F1,
        F2 => Key::F2,
        F3 => Key::F3,
        F4 => Key::F4,
        F5 => Key::F5,
        F6 => Key::F6,
        F7 => Key::F7,
        F8 => Key::F8,
        F9 => Key::F9,
        F10 => Key::F10,
        F11 => Key::F11,
        F12 => Key::F12,
        Enter => Key::Return,
        Escape => Key::Escape,
        Tab => Key::Tab,
        Backspace => Key::Backspace,
        Delete => Key::Delete,
        // enigo 0.6.1 has no `Key::Insert` variant on macOS (the variant is
        // `cfg(any(windows, unix not macos))`). Report an error instead of
        // silently dropping the key or guessing a hardware key code.
        #[cfg(target_os = "macos")]
        Insert => return Err("there is no enigo::Key equivalent for Insert on macOS".to_string()),
        #[cfg(not(target_os = "macos"))]
        Insert => Key::Insert,
        Home => Key::Home,
        End => Key::End,
        PageUp => Key::PageUp,
        PageDown => Key::PageDown,
        ArrowUp => Key::UpArrow,
        ArrowDown => Key::DownArrow,
        ArrowLeft => Key::LeftArrow,
        ArrowRight => Key::RightArrow,
        Space => Key::Space,
        Minus => Key::Unicode('-'),
        Equal => Key::Unicode('='),
        Comma => Key::Unicode(','),
        Period => Key::Unicode('.'),
        Slash => Key::Unicode('/'),
        Semicolon => Key::Unicode(';'),
        Quote => Key::Unicode('\''),
        Backquote => Key::Unicode('`'),
        BracketLeft => Key::Unicode('['),
        BracketRight => Key::Unicode(']'),
        Backslash => Key::Unicode('\\'),
        CapsLock => Key::CapsLock,
    };
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every `KeyCode` variant. The exhaustive `match` in `keycode_to_enigo`
    /// makes the compiler complain if `lanlink-core` adds a variant; this table
    /// exists so tests can exercise each mapping.
    const ALL_KEYCODES: &[KeyCode] = &[
        KeyCode::A,
        KeyCode::B,
        KeyCode::C,
        KeyCode::D,
        KeyCode::E,
        KeyCode::F,
        KeyCode::G,
        KeyCode::H,
        KeyCode::I,
        KeyCode::J,
        KeyCode::K,
        KeyCode::L,
        KeyCode::M,
        KeyCode::N,
        KeyCode::O,
        KeyCode::P,
        KeyCode::Q,
        KeyCode::R,
        KeyCode::S,
        KeyCode::T,
        KeyCode::U,
        KeyCode::V,
        KeyCode::W,
        KeyCode::X,
        KeyCode::Y,
        KeyCode::Z,
        KeyCode::Digit0,
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
        KeyCode::Digit7,
        KeyCode::Digit8,
        KeyCode::Digit9,
        KeyCode::F1,
        KeyCode::F2,
        KeyCode::F3,
        KeyCode::F4,
        KeyCode::F5,
        KeyCode::F6,
        KeyCode::F7,
        KeyCode::F8,
        KeyCode::F9,
        KeyCode::F10,
        KeyCode::F11,
        KeyCode::F12,
        KeyCode::Enter,
        KeyCode::Escape,
        KeyCode::Tab,
        KeyCode::Backspace,
        KeyCode::Delete,
        KeyCode::Insert,
        KeyCode::Home,
        KeyCode::End,
        KeyCode::PageUp,
        KeyCode::PageDown,
        KeyCode::ArrowUp,
        KeyCode::ArrowDown,
        KeyCode::ArrowLeft,
        KeyCode::ArrowRight,
        KeyCode::Space,
        KeyCode::Minus,
        KeyCode::Equal,
        KeyCode::Comma,
        KeyCode::Period,
        KeyCode::Slash,
        KeyCode::Semicolon,
        KeyCode::Quote,
        KeyCode::Backquote,
        KeyCode::BracketLeft,
        KeyCode::BracketRight,
        KeyCode::Backslash,
        KeyCode::CapsLock,
    ];

    #[test]
    fn keycode_table_covers_the_whole_core_enum() {
        // 26 letters + 10 digits + 12 function keys + 10 editing/navigation
        // keys + 4 arrows + Space + 11 punctuation keys + CapsLock = 75.
        assert_eq!(ALL_KEYCODES.len(), 75);
        let mut unique = ALL_KEYCODES.to_vec();
        unique.sort_by_key(|k| format!("{k:?}"));
        unique.dedup();
        assert_eq!(unique.len(), ALL_KEYCODES.len());
    }

    #[test]
    fn every_keycode_maps_or_reports_a_clear_error() {
        let mut mapped = 0usize;
        for key in ALL_KEYCODES {
            match keycode_to_enigo(*key) {
                Ok(_) => mapped += 1,
                Err(message) => {
                    // The only unsupported mapping is Insert on macOS.
                    assert_eq!(
                        *key,
                        KeyCode::Insert,
                        "unexpected unmapped key {key:?}: {message}"
                    );
                    #[cfg(target_os = "macos")]
                    assert!(message.contains("Insert"), "unclear error: {message}");
                    #[cfg(not(target_os = "macos"))]
                    panic!("unexpected error for {key:?}: {message}");
                }
            }
        }
        #[cfg(target_os = "macos")]
        assert_eq!(mapped, ALL_KEYCODES.len() - 1);
        #[cfg(not(target_os = "macos"))]
        assert_eq!(mapped, ALL_KEYCODES.len());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_mapping_uses_native_virtual_keys() {
        assert_eq!(keycode_to_enigo(KeyCode::A).unwrap(), Key::A);
        assert_eq!(keycode_to_enigo(KeyCode::Z).unwrap(), Key::Z);
        assert_eq!(keycode_to_enigo(KeyCode::Digit0).unwrap(), Key::Num0);
        assert_eq!(keycode_to_enigo(KeyCode::Digit9).unwrap(), Key::Num9);
        assert_eq!(keycode_to_enigo(KeyCode::Enter).unwrap(), Key::Return);
        assert_eq!(
            keycode_to_enigo(KeyCode::Backspace).unwrap(),
            Key::Backspace
        );
        assert_eq!(keycode_to_enigo(KeyCode::ArrowUp).unwrap(), Key::UpArrow);
        assert_eq!(keycode_to_enigo(KeyCode::CapsLock).unwrap(), Key::CapsLock);
        assert_eq!(keycode_to_enigo(KeyCode::Minus).unwrap(), Key::OEMMinus);
        assert_eq!(keycode_to_enigo(KeyCode::Equal).unwrap(), Key::OEMPlus);
        assert_eq!(keycode_to_enigo(KeyCode::Comma).unwrap(), Key::OEMComma);
        assert_eq!(keycode_to_enigo(KeyCode::Period).unwrap(), Key::OEMPeriod);
        assert_eq!(keycode_to_enigo(KeyCode::Slash).unwrap(), Key::OEM2);
        assert_eq!(keycode_to_enigo(KeyCode::Semicolon).unwrap(), Key::OEM1);
        assert_eq!(keycode_to_enigo(KeyCode::Quote).unwrap(), Key::OEM7);
        assert_eq!(keycode_to_enigo(KeyCode::Backquote).unwrap(), Key::OEM3);
        assert_eq!(keycode_to_enigo(KeyCode::BracketLeft).unwrap(), Key::OEM4);
        assert_eq!(keycode_to_enigo(KeyCode::BracketRight).unwrap(), Key::OEM6);
        assert_eq!(keycode_to_enigo(KeyCode::Backslash).unwrap(), Key::OEM5);
        assert_eq!(keycode_to_enigo(KeyCode::Insert).unwrap(), Key::Insert);
        assert_eq!(keycode_to_enigo(KeyCode::F12).unwrap(), Key::F12);
    }

    #[cfg(not(target_os = "windows"))]
    #[test]
    fn unix_mapping_uses_unicode_and_named_keys() {
        assert_eq!(keycode_to_enigo(KeyCode::A).unwrap(), Key::Unicode('a'));
        assert_eq!(keycode_to_enigo(KeyCode::Z).unwrap(), Key::Unicode('z'));
        assert_eq!(
            keycode_to_enigo(KeyCode::Digit0).unwrap(),
            Key::Unicode('0')
        );
        assert_eq!(keycode_to_enigo(KeyCode::Minus).unwrap(), Key::Unicode('-'));
        assert_eq!(
            keycode_to_enigo(KeyCode::Backslash).unwrap(),
            Key::Unicode('\\')
        );
        assert_eq!(
            keycode_to_enigo(KeyCode::Quote).unwrap(),
            Key::Unicode('\'')
        );
        assert_eq!(keycode_to_enigo(KeyCode::Enter).unwrap(), Key::Return);
        assert_eq!(
            keycode_to_enigo(KeyCode::ArrowLeft).unwrap(),
            Key::LeftArrow
        );
        assert_eq!(keycode_to_enigo(KeyCode::CapsLock).unwrap(), Key::CapsLock);
        assert_eq!(keycode_to_enigo(KeyCode::F1).unwrap(), Key::F1);
    }

    #[test]
    fn normalized_axis_endpoints_and_center() {
        assert_eq!(normalized_to_axis(0.0, 1920), 0);
        assert_eq!(normalized_to_axis(1.0, 1920), 1919);
        assert_eq!(normalized_to_axis(0.5, 1920), 960); // 0.5 * 1919 = 959.5 -> rounds up
        assert_eq!(normalized_to_axis(0.5, 1080), 540); // 539.5 -> 540
        assert_eq!(normalized_to_axis(0.25, 4), 1); // 0.75 -> 1
        assert_eq!(normalized_to_axis(0.1, 4), 0); // 0.3 -> 0
    }

    #[test]
    fn normalized_axis_clamps_and_handles_non_finite_values() {
        assert_eq!(normalized_to_axis(-0.25, 1920), 0);
        assert_eq!(normalized_to_axis(-1.0e9, 1920), 0);
        assert_eq!(normalized_to_axis(1.25, 1920), 1919);
        assert_eq!(normalized_to_axis(1.0e9, 1920), 1919);
        assert_eq!(normalized_to_axis(f32::INFINITY, 1920), 1919);
        assert_eq!(normalized_to_axis(f32::NEG_INFINITY, 1920), 0);
        assert_eq!(normalized_to_axis(f32::NAN, 1920), 0);
        // 1x1 and degenerate extents can never produce an out-of-range value.
        assert_eq!(normalized_to_axis(0.5, 1), 0);
        assert_eq!(normalized_to_axis(0.5, 0), 0);
        assert_eq!(normalized_to_axis(1.0, 0), 0);
        assert_eq!(normalized_to_axis(f32::NAN, 0), 0);
    }

    #[test]
    fn normalized_axis_is_monotonic_and_within_bounds() {
        for extent in [1u32, 2, 3, 768, 1080, 1440, 2160, 3840, 5120, 7680] {
            let mut last = -1;
            for step in 0..=1000 {
                let value = step as f32 / 1000.0;
                let mapped = normalized_to_axis(value, extent);
                assert!(
                    (0..extent as i32).contains(&mapped),
                    "{value} -> {mapped} outside 0..{extent}"
                );
                assert!(
                    mapped >= last,
                    "not monotonic at {value} for extent {extent}"
                );
                last = mapped;
            }
            assert_eq!(normalized_to_axis(0.0, extent), 0);
            assert_eq!(normalized_to_axis(1.0, extent), extent as i32 - 1);
        }
    }

    #[test]
    fn modifier_keys_follow_fixed_order() {
        let none = Modifiers::default();
        assert!(modifier_keys(&none).is_empty());

        let all = Modifiers {
            shift: true,
            ctrl: true,
            alt: true,
            meta: true,
        };
        assert_eq!(
            modifier_keys(&all),
            vec![Key::Control, Key::Alt, Key::Shift, Key::Meta]
        );

        let shift_only = Modifiers {
            shift: true,
            ..Default::default()
        };
        assert_eq!(modifier_keys(&shift_only), vec![Key::Shift]);

        let ctrl_meta = Modifiers {
            ctrl: true,
            meta: true,
            ..Default::default()
        };
        assert_eq!(modifier_keys(&ctrl_meta), vec![Key::Control, Key::Meta]);
    }

    #[test]
    fn wheel_whole_notches_pass_through() {
        let mut acc = 0.0f32;
        assert_eq!(take_wheel_steps(&mut acc, 1.0), 1); // egui: +1 = scroll up
        assert_eq!(acc, 0.0);
        assert_eq!(take_wheel_steps(&mut acc, -1.0), -1);
        assert_eq!(acc, 0.0);
        assert_eq!(take_wheel_steps(&mut acc, 3.0), 3);
        assert_eq!(take_wheel_steps(&mut acc, -3.0), -3);
        assert_eq!(acc, 0.0);
    }

    #[test]
    fn wheel_fractions_accumulate_across_events() {
        let mut acc = 0.0f32;
        // 0.25 is exact in binary, so the arithmetic below is exact.
        assert_eq!(take_wheel_steps(&mut acc, 0.25), 0);
        assert_eq!(take_wheel_steps(&mut acc, 0.25), 0);
        assert_eq!(take_wheel_steps(&mut acc, 0.25), 0);
        assert_eq!(acc, 0.75);
        assert_eq!(take_wheel_steps(&mut acc, 0.25), 1);
        assert_eq!(acc, 0.0);
    }

    #[test]
    fn wheel_remainder_is_kept_and_can_be_negative() {
        let mut acc = 0.0f32;
        assert_eq!(take_wheel_steps(&mut acc, 2.5), 2);
        assert!((acc - 0.5).abs() < 1e-6, "acc was {acc}");
        // -0.8 added to +0.5 leaves -0.3: no step yet.
        assert_eq!(take_wheel_steps(&mut acc, -0.8), 0);
        assert!((acc + 0.3).abs() < 1e-6, "acc was {acc}");
        // Another -0.8 crosses -1: one step down, -0.1 remains.
        assert_eq!(take_wheel_steps(&mut acc, -0.8), -1);
        assert!((acc + 0.1).abs() < 1e-6, "acc was {acc}");
    }

    #[test]
    fn wheel_ignores_non_finite_deltas() {
        let mut acc = 0.0f32;
        assert_eq!(take_wheel_steps(&mut acc, f32::NAN), 0);
        assert_eq!(take_wheel_steps(&mut acc, f32::INFINITY), 0);
        assert_eq!(take_wheel_steps(&mut acc, f32::NEG_INFINITY), 0);
        assert_eq!(acc, 0.0);
        // A finite value afterwards still works.
        assert_eq!(take_wheel_steps(&mut acc, 0.5), 0);
        assert_eq!(take_wheel_steps(&mut acc, 0.5), 1);
        assert_eq!(acc, 0.0);
    }

    #[test]
    fn wheel_steps_are_capped_per_event() {
        let mut acc = 0.0f32;
        assert_eq!(take_wheel_steps(&mut acc, 1.0e9), MAX_WHEEL_STEPS_PER_EVENT);
        assert_eq!(acc, 0.0);
        assert_eq!(
            take_wheel_steps(&mut acc, -1.0e9),
            -MAX_WHEEL_STEPS_PER_EVENT
        );
        assert_eq!(acc, 0.0);
        // Many sub-unit events cannot grow the accumulator past the cap.
        for _ in 0..5000 {
            let _ = take_wheel_steps(&mut acc, 0.9);
        }
        assert!(
            acc.abs() <= MAX_WHEEL_STEPS_PER_EVENT as f32 + 1e-3,
            "acc was {acc}"
        );
    }

    #[test]
    fn text_is_split_into_literal_and_control_key_parts() {
        let normalized = normalize_text_for_typing("第一行\r\n第二行\r第三行\tA");
        assert_eq!(normalized, "第一行\n第二行\n第三行\tA");
        assert_eq!(
            typing_parts(&normalized),
            vec![
                TypingPart::Text("第一行"),
                TypingPart::Return,
                TypingPart::Text("第二行"),
                TypingPart::Return,
                TypingPart::Text("第三行"),
                TypingPart::Tab,
                TypingPart::Text("A"),
            ]
        );
        assert_eq!(
            typing_parts("a\n"),
            vec![TypingPart::Text("a"), TypingPart::Return]
        );
        assert!(typing_parts("").is_empty());
    }

    /// End-to-end worker plumbing without touching the real mouse or keyboard:
    /// an empty `Text` event passes all validation and makes enigo's `text("")`
    /// a no-op, so nothing is sent to the OS. Windows only because on macOS the
    /// test would depend on Accessibility being granted on the test machine.
    #[cfg(target_os = "windows")]
    #[test]
    fn worker_roundtrip_and_concurrent_callers() {
        let empty_text = InputEvent::Text {
            text: String::new(),
        };
        inject(&empty_text).expect("first event should start the worker and succeed");
        inject(&empty_text).expect("worker must be reusable");

        let handles: Vec<_> = (0..4)
            .map(|_| {
                let event = empty_text.clone();
                std::thread::spawn(move || {
                    for _ in 0..10 {
                        inject(&event).expect("concurrent inject");
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().expect("injector thread must not panic");
        }
    }

    /// Text validation happens before any OS input is generated, so this is
    /// safe to run (it never types anything): a NUL byte must be a clean error.
    #[cfg(target_os = "windows")]
    #[test]
    fn text_with_nul_is_rejected() {
        let err = inject(&InputEvent::Text {
            text: "hello\0world".to_string(),
        })
        .expect_err("NUL in text must be rejected");
        assert!(
            format!("{err:#}").contains("NUL"),
            "unexpected error: {err:#}"
        );
    }
}
