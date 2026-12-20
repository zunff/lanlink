//! Read-only smoke probe for the platform layer.
//!
//! Run with:
//!
//! ```text
//! cargo run -p lanlink-platform --example probe
//! ```
//!
//! It prints the backend name, permission/elevation snapshot, captures the
//! primary display at several sizes, validates the JPEGs by decoding them, and
//! checks that repeated captures are independent. **It never injects input**,
//! so it does not move your mouse or type anything.

use std::time::Instant;

use lanlink_platform::PermissionStatus;
use lanlink_platform::{backend_name, capture_primary_jpeg, permission_status, CapturedFrame};

fn show_status(status: &PermissionStatus) {
    println!(
        "permissions: screen_recording={:?} accessibility={:?} elevated={:?}",
        status.screen_recording, status.accessibility, status.elevated
    );
}

fn probe_capture(label: &str, max_width: u32, quality: u8) {
    let started = Instant::now();
    match capture_primary_jpeg(max_width, quality) {
        Ok(frame) => {
            let elapsed = started.elapsed();
            let decoded =
                image::load_from_memory_with_format(&frame.jpeg, image::ImageFormat::Jpeg);
            let decode_note = match &decoded {
                Ok(img) => {
                    if (img.width(), img.height()) == (frame.width, frame.height) {
                        format!("decodes OK as {}x{}", img.width(), img.height())
                    } else {
                        format!(
                            "DECODE SIZE MISMATCH: header {}x{} vs decoded {}x{}",
                            frame.width,
                            frame.height,
                            img.width(),
                            img.height()
                        )
                    }
                }
                Err(e) => format!("DECODE FAILED: {e}"),
            };
            println!(
                "[{label}] max_width={max_width} quality={quality} -> {}x{} jpeg={} bytes in {:.1} ms; {decode_note}",
                frame.width,
                frame.height,
                frame.jpeg.len(),
                elapsed.as_secs_f64() * 1000.0
            );
            assert!(frame.jpeg.starts_with(&[0xFF, 0xD8]), "JPEG SOI missing");
            assert!(frame.jpeg.ends_with(&[0xFF, 0xD9]), "JPEG EOI missing");
            if max_width != 0 {
                assert!(
                    frame.width <= max_width,
                    "width {} exceeds max_width {max_width}",
                    frame.width
                );
            }
            save_sample(label, &frame);
        }
        Err(e) => println!("[{label}] CAPTURE FAILED: {e:#}"),
    }
}

fn save_sample(label: &str, frame: &CapturedFrame) {
    let dir = std::env::temp_dir().join("lanlink-platform-probe");
    if std::fs::create_dir_all(&dir).is_ok() {
        let path = dir.join(format!("{label}.jpg"));
        if std::fs::write(&path, &frame.jpeg).is_ok() {
            println!("         sample written to {}", path.display());
        }
    }
}

fn main() {
    println!("backend: {}", backend_name());
    show_status(&permission_status());

    probe_capture("full", 0, 75);
    probe_capture("w1600", 1600, 75);
    probe_capture("w640", 640, 50);
    probe_capture("w1", 1, 40);

    // Two consecutive captures must both succeed and be independent.
    let a = capture_primary_jpeg(800, 60);
    let b = capture_primary_jpeg(800, 60);
    match (a, b) {
        (Ok(a), Ok(b)) => {
            assert_eq!((a.width, a.height), (b.width, b.height));
            assert!(!a.jpeg.is_empty() && !b.jpeg.is_empty());
            println!(
                "repeated captures: OK (a={}x{} {}B, b={}x{} {}B)",
                a.width,
                a.height,
                a.jpeg.len(),
                b.width,
                b.height,
                b.jpeg.len()
            );
        }
        (a, b) => {
            println!("repeated captures: FAILED ({:?} / {:?})", a.err(), b.err());
        }
    }
}
