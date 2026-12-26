//! LanLink platform layer.
//!
//! Two capabilities, both callable from any thread:
//!
//! * [`capture_primary_jpeg`] grabs one frame of the primary display and
//!   returns it as a JPEG (blocking; meant to run inside `spawn_blocking`).
//! * [`inject`] replays an [`InputEvent`](lanlink_core::protocol::InputEvent)
//!   coming from a remote controller on this machine.
//!
//! Plus a few small host helpers: [`permission_status`],
//! [`request_permissions`], [`backend_name`] and [`open_in_file_manager`].
//!
//! # Platform support
//!
//! Windows is the primary, exercised target (xcap 0.10.2 GDI capture + enigo
//! 0.6.1 `SendInput`). macOS is supported through the same crates (xcap's
//! ScreenCaptureKit/CGWindow capture + enigo's CGEvent backend) and compiles
//! through `cfg(target_os = "macos")` branches, but those branches cannot be
//! built or tested on Windows. See `README.md` for the coordinate-system
//! reasoning and the known limitations.
//!
//! # Coordinates
//!
//! Mouse coordinates in [`InputEvent`] are normalized `0.0..=1.0` over the
//! **captured primary display**. The mapping is linear; values outside the
//! range are clamped and NaN is treated as `0.0`. `x = 1.0` / `y = 1.0` land on
//! the last addressable pixel/point of the primary display rather than one
//! past it.

#![forbid(unsafe_op_in_unsafe_fn)]

mod capture;
mod file_manager;
mod input;
mod permissions;

pub use capture::{capture_primary_jpeg, CapturedFrame};
pub use file_manager::open_in_file_manager;
pub use input::inject;
pub use permissions::{
    open_permission_settings, permission_status, request_permission, request_permissions,
    reset_permissions, PermissionKind, PermissionStatus,
};

/// Human-readable name of the capture + input backends compiled into this
/// build. Shown in the app's about/diagnostics area.
pub fn backend_name() -> &'static str {
    "xcap 0.10.2 + enigo 0.6.1"
}

#[cfg(test)]
mod api_contract {
    //! Compile-time pin of the public surface agreed with the app crate: if a
    //! name, argument type or return type drifts, this test stops compiling.

    use super::*;
    use lanlink_core::protocol::InputEvent;

    #[test]
    fn public_api_signatures_match_the_contract() {
        let _capture: fn(u32, u8) -> anyhow::Result<CapturedFrame> = capture_primary_jpeg;
        let _inject: fn(&InputEvent) -> anyhow::Result<()> = inject;
        let _status: fn() -> PermissionStatus = permission_status;
        let _request: fn() = request_permissions;
        let _request_one: fn(PermissionKind) = request_permission;
        let _reset: fn() -> anyhow::Result<()> = reset_permissions;
        let _open_settings: fn(PermissionKind) -> anyhow::Result<()> = open_permission_settings;
        let _backend: fn() -> &'static str = backend_name;
        let _open: fn(&std::path::Path) -> anyhow::Result<()> = open_in_file_manager;

        // `CapturedFrame` has public fields and is Clone + Debug.
        let frame = CapturedFrame {
            width: 1,
            height: 2,
            jpeg: vec![1, 2, 3],
        };
        let frame2 = frame.clone();
        assert_eq!((frame2.width, frame2.height), (1, 2));
        assert!(format!("{frame:?}").contains("CapturedFrame"));

        // `PermissionStatus` has public Option<bool> fields and is Default + Clone + Debug.
        let status = PermissionStatus {
            screen_recording: None,
            accessibility: Some(true),
            elevated: Some(false),
        };
        let status2 = status.clone();
        assert_eq!(status2.accessibility, Some(true));
        assert_eq!(PermissionStatus::default().elevated, None);
        assert!(format!("{status:?}").contains("PermissionStatus"));

        assert!(!backend_name().is_empty());
    }
}
