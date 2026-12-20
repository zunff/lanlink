//! Primary-monitor capture and JPEG encoding, backed by xcap 0.10.2.

use anyhow::{anyhow, Result};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{resize, FilterType};
use image::RgbaImage;
use xcap::Monitor;

/// One captured frame of the primary display, already JPEG-encoded.
#[derive(Clone, Debug)]
pub struct CapturedFrame {
    /// Width in pixels of the encoded image (after any downscaling).
    pub width: u32,
    /// Height in pixels of the encoded image (after any downscaling).
    pub height: u32,
    /// Complete JPEG bitstream (starts with `FF D8`, ends with `FF D9`).
    pub jpeg: Vec<u8>,
}

/// Capture one frame of the primary display and encode it as JPEG.
///
/// * `max_width == 0` disables downscaling. Otherwise, if the captured frame is
///   wider than `max_width`, it is resized proportionally so that its width is
///   exactly `max_width` (height rounded to nearest, minimum 1). Frames that
///   are already at most `max_width` wide are never upscaled.
/// * `quality` is the baseline JPEG quality, `1..=100`; out-of-range values are
///   clamped so that a bad setting from the peer can never make encoding fail.
///
/// This is a blocking call (display capture + resize + JPEG encode typically
/// takes tens of milliseconds). Callers should run it inside
/// `tokio::task::spawn_blocking`. It keeps no state between calls: the monitor
/// list is enumerated and the frame is grabbed fresh every time, so it is safe
/// to call from any thread, repeatedly, including concurrently.
///
/// On Windows the frame is the full physical-pixel resolution of the primary
/// monitor even when the host process is not DPI-aware (the calling thread is
/// temporarily switched to per-monitor-v2 awareness for the GDI capture, then
/// restored). The monitor is the one Windows marks as primary. On macOS the
/// frame is the main display (`CGDisplayIsMain`).
pub fn capture_primary_jpeg(max_width: u32, quality: u8) -> Result<CapturedFrame> {
    // Keep the DPI override alive for the whole capture (xcap's GDI BitBlt
    // reads from the desktop DC, whose virtualisation depends on the calling
    // thread's awareness context).
    #[cfg(target_os = "windows")]
    let _dpi_guard = dpi::ThreadDpiGuard::enter();

    let monitor = primary_monitor()?;
    let image = monitor
        .capture_image()
        .map_err(|e| anyhow!("xcap failed to capture the primary monitor: {e}"))?;
    encode_rgba_frame(image, max_width, quality)
}

/// Pick the primary monitor, falling back to the first usable monitor when no
/// monitor reports itself as primary (some virtual display drivers do not set
/// the primary flag).
fn primary_monitor() -> Result<Monitor> {
    let monitors = Monitor::all().map_err(|e| anyhow!("xcap failed to enumerate monitors: {e}"))?;
    if monitors.is_empty() {
        return Err(anyhow!(
            "xcap reported no monitors; screen capture is unavailable in this session"
        ));
    }

    let mut fallback: Option<Monitor> = None;
    let mut primary_error: Option<String> = None;
    for monitor in monitors {
        match monitor.is_primary() {
            Ok(true) => return Ok(monitor),
            Ok(false) => {
                if fallback.is_none() {
                    fallback = Some(monitor);
                }
            }
            Err(e) => {
                primary_error = Some(e.to_string());
                if fallback.is_none() {
                    fallback = Some(monitor);
                }
            }
        }
    }

    fallback.ok_or_else(|| {
        anyhow!(
            "xcap found no usable monitor{}",
            primary_error
                .map(|e| format!(" (is_primary failed: {e})"))
                .unwrap_or_default()
        )
    })
}

/// Clamp a caller/peer supplied JPEG quality into the encodable `1..=100`.
pub(crate) fn clamp_quality(quality: u8) -> u8 {
    quality.clamp(1, 100)
}

/// Target dimensions after fitting `src_w x src_h` into `max_width`.
///
/// * `max_width == 0` or `src_w <= max_width` -> unchanged (never upscale).
/// * otherwise width becomes `max_width` and height is rounded to nearest,
///   with a minimum of 1 pixel so very wide/thin frames stay encodable.
pub(crate) fn target_dimensions(src_w: u32, src_h: u32, max_width: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 || max_width == 0 || src_w <= max_width {
        return (src_w, src_h);
    }
    let dst_w = max_width;
    // u64 avoids overflow for extreme (hypothetical) inputs.
    let rounded = (u64::from(src_h) * u64::from(dst_w) + u64::from(src_w) / 2) / u64::from(src_w);
    let dst_h = rounded.max(1) as u32;
    (dst_w, dst_h)
}

/// Optionally downscale, then JPEG-encode an RGBA frame. Split out from
/// [`capture_primary_jpeg`] so the whole pipeline after the actual capture can
/// be unit-tested without a display.
fn encode_rgba_frame(image: RgbaImage, max_width: u32, quality: u8) -> Result<CapturedFrame> {
    let (src_w, src_h) = image.dimensions();
    if src_w == 0 || src_h == 0 {
        return Err(anyhow!(
            "xcap returned an empty {src_w}x{src_h} frame for the primary monitor"
        ));
    }

    let (dst_w, dst_h) = target_dimensions(src_w, src_h, max_width);
    let resized: RgbaImage;
    let frame: &RgbaImage = if (dst_w, dst_h) == (src_w, src_h) {
        &image
    } else {
        // Triangle is a good compromise between speed (we may run at ~10 fps)
        // and legibility of small UI text; JPEG output is 4:2:2 chroma anyway.
        resized = resize(&image, dst_w, dst_h, FilterType::Triangle);
        &resized
    };

    let quality = clamp_quality(quality);
    // Rough guess so the Vec usually does not have to grow repeatedly.
    let mut jpeg = Vec::with_capacity((frame.len() / 8).max(1024));
    let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, quality);
    encoder
        .encode_image(frame)
        .map_err(|e| anyhow!("JPEG encoding of a {dst_w}x{dst_h} frame failed: {e}"))?;

    debug_assert_eq!(frame.dimensions(), (dst_w, dst_h));
    Ok(CapturedFrame {
        width: dst_w,
        height: dst_h,
        jpeg,
    })
}

/// Windows: temporarily pin the calling thread to per-monitor-v2 DPI awareness
/// for the duration of the GDI capture, then restore the previous context.
///
/// xcap 0.10.2's monitor capture does not set a DPI context itself. In a
/// per-monitor-aware process (e.g. an eframe/winit app) the desktop DC already
/// has physical dimensions and this is effectively a no-op. In a DPI-unaware
/// process (plain test binary, console helper, ...) the desktop DC is
/// virtualised to logical pixels, so a physical-size `BitBlt` would silently
/// return a scaled or clipped frame. Setting the *thread* context fixes that
/// without changing process-wide DPI awareness.
///
/// If the API is unavailable (pre-Windows 10 1607) the guard is simply not
/// created and capture proceeds in the process's current context.
#[cfg(target_os = "windows")]
mod dpi {
    use windows_sys::Win32::UI::HiDpi::{
        SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT,
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };

    pub(super) struct ThreadDpiGuard {
        previous: DPI_AWARENESS_CONTEXT,
    }

    impl ThreadDpiGuard {
        pub(super) fn enter() -> Option<Self> {
            // SAFETY: no pointers are involved; the call only changes a
            // thread-local setting and returns the previous context.
            let previous =
                unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
            if previous.is_null() {
                None
            } else {
                Some(Self { previous })
            }
        }
    }

    impl Drop for ThreadDpiGuard {
        fn drop(&mut self) {
            // SAFETY: `previous` is the non-null context returned by
            // SetThreadDpiAwarenessContext on this same thread above.
            unsafe {
                SetThreadDpiAwarenessContext(self.previous);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba};

    #[test]
    fn target_dimensions_preserves_aspect_ratio() {
        assert_eq!(target_dimensions(1920, 1080, 1600), (1600, 900));
        assert_eq!(target_dimensions(1920, 1080, 1000), (1000, 563)); // 562.5 -> 563
        assert_eq!(target_dimensions(3440, 1440, 1600), (1600, 670)); // 669.77 -> 670
        assert_eq!(target_dimensions(2560, 1600, 1280), (1280, 800));
        assert_eq!(target_dimensions(1366, 768, 1600), (1366, 768)); // no upscale
    }

    #[test]
    fn target_dimensions_edge_cases() {
        assert_eq!(target_dimensions(1920, 1080, 0), (1920, 1080)); // 0 = disabled
        assert_eq!(target_dimensions(1920, 1080, 1920), (1920, 1080)); // equal
        assert_eq!(target_dimensions(1920, 1080, 1919), (1919, 1079)); // 1079.43 -> 1079
        assert_eq!(target_dimensions(4000, 100, 10), (10, 1)); // never rounds down to 0
        assert_eq!(target_dimensions(100, 1, 1), (1, 1));
        assert_eq!(target_dimensions(0, 0, 800), (0, 0)); // caller rejects empty frames
        assert_eq!(target_dimensions(1, 1, 800), (1, 1));
    }

    #[test]
    fn quality_is_clamped() {
        assert_eq!(clamp_quality(0), 1);
        assert_eq!(clamp_quality(1), 1);
        assert_eq!(clamp_quality(75), 75);
        assert_eq!(clamp_quality(100), 100);
        assert_eq!(clamp_quality(255), 100);
    }

    #[test]
    fn encode_rgba_frame_downscales_and_produces_valid_jpeg() {
        // 200x100 gradient-ish frame, downscaled to width 100 -> 100x50.
        let mut image = RgbaImage::new(200, 100);
        for (x, y, px) in image.enumerate_pixels_mut() {
            *px = Rgba([(x % 256) as u8, (y * 2) as u8, 128, 255]);
        }
        let frame = encode_rgba_frame(image, 100, 80).expect("encode");
        assert_eq!((frame.width, frame.height), (100, 50));
        assert!(frame.jpeg.starts_with(&[0xFF, 0xD8]), "missing JPEG SOI");
        assert!(frame.jpeg.ends_with(&[0xFF, 0xD9]), "missing JPEG EOI");

        // Decode it again: the bitstream must be a real JPEG of the reported size.
        let decoded = image::load_from_memory_with_format(&frame.jpeg, ImageFormat::Jpeg)
            .expect("JPEG should decode");
        assert_eq!(
            (decoded.width(), decoded.height()),
            (frame.width, frame.height)
        );
    }

    #[test]
    fn encode_rgba_frame_without_downscale_keeps_dimensions() {
        let image = RgbaImage::from_pixel(64, 48, Rgba([10, 20, 30, 255]));
        let frame = encode_rgba_frame(image, 0, 90).expect("encode");
        assert_eq!((frame.width, frame.height), (64, 48));

        let frame = encode_rgba_frame(
            RgbaImage::from_pixel(64, 48, Rgba([10, 20, 30, 255])),
            64,
            90,
        )
        .expect("encode");
        assert_eq!((frame.width, frame.height), (64, 48));
    }

    #[test]
    fn encode_rgba_frame_rejects_empty_images() {
        let err = encode_rgba_frame(RgbaImage::new(0, 0), 800, 75).unwrap_err();
        assert!(err.to_string().contains("empty"), "unexpected error: {err}");
    }

    #[test]
    fn encode_rgba_frame_handles_extreme_quality_values() {
        let image = RgbaImage::from_pixel(32, 32, Rgba([200, 100, 50, 255]));
        for quality in [0u8, 1, 100, 255] {
            let frame = encode_rgba_frame(image.clone(), 16, quality).expect("encode");
            assert_eq!((frame.width, frame.height), (16, 16));
            assert!(frame.jpeg.len() > 100);
        }
    }
}
