//! Minimally invasive live smoke test of the input worker.
//!
//! Run with:
//!
//! ```text
//! cargo run -p lanlink-platform --example inject_probe
//! ```
//!
//! The only synthetic event it sends is `MouseMove` to the pointer's **current**
//! position (computed in normalized coordinates from the same primary-display
//! extent enigo uses). It never clicks, scrolls, presses keys or types text, so
//! the desktop is not disturbed. What it proves:
//!
//! * the `lanlink-input` worker thread starts and creates `Enigo` on Windows;
//! * `inject` round-trips through the channel and reports `Ok`;
//! * the normalized `0.0..=1.0` coordinates convert back to the same absolute
//!   pixel position (cursor location before == after);
//! * concurrent callers can inject safely.
//!
//! Exits with a non-zero status if any check fails.

use enigo::{Enigo, Mouse, Settings};
use lanlink_core::protocol::InputEvent;

/// Read the current cursor position through a fresh enigo handle.
fn cursor_position() -> (i32, i32) {
    let probe = Enigo::new(&Settings::default()).expect("create enigo probe");
    probe.location().expect("read cursor location")
}

/// Send a no-op mouse move to the current position and verify the pointer did
/// not actually move.
fn check_noop_move(label: &str) -> bool {
    let (width, height) = {
        let probe = Enigo::new(&Settings::default()).expect("create enigo probe");
        probe.main_display().expect("read main display")
    };
    assert!(width > 1 && height > 1);
    let (before_x, before_y) = cursor_position();
    // Normalized coordinates of the current position.
    let nx = before_x as f32 / (width - 1) as f32;
    let ny = before_y as f32 / (height - 1) as f32;

    let started = std::time::Instant::now();
    match lanlink_platform::inject(&InputEvent::MouseMove { x: nx, y: ny }) {
        Ok(()) => {
            let elapsed = started.elapsed();
            let (after_x, after_y) = cursor_position();
            let same = (after_x - before_x).abs() <= 1 && (after_y - before_y).abs() <= 1;
            println!(
                "[{label}] MouseMove to normalized ({nx:.5}, {ny:.5}) -> Ok in {:.2} ms; cursor ({before_x},{before_y}) -> ({after_x},{after_y}) {}",
                elapsed.as_secs_f64() * 1000.0,
                if same { "unchanged (OK)" } else { "MOVED (FAIL)" }
            );
            same
        }
        Err(e) => {
            println!("[{label}] inject FAILED: {e:#}");
            false
        }
    }
}

fn main() {
    println!("backend: {}", lanlink_platform::backend_name());
    let status = lanlink_platform::permission_status();
    println!(
        "permissions: screen_recording={:?} accessibility={:?} elevated={:?}",
        status.screen_recording, status.accessibility, status.elevated
    );

    let mut ok = true;
    // First call starts the worker thread; the second reuses it (also warms up
    // the first-call enigo creation cost before timing-sensitive callers).
    ok &= check_noop_move("first");
    ok &= check_noop_move("reuse");

    // Concurrent callers: each moves to its own current position, which is the
    // same point, so the cursor stays put while 4 threads share the worker.
    let handles: Vec<_> = (0..4)
        .map(|i| std::thread::spawn(move || check_noop_move(&format!("thread-{i}"))))
        .collect();
    for handle in handles {
        ok &= handle.join().unwrap_or(false);
    }

    if ok {
        println!("inject_probe: ALL CHECKS PASSED");
    } else {
        eprintln!("inject_probe: SOME CHECKS FAILED");
        std::process::exit(1);
    }
}
