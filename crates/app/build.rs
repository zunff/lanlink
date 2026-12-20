//! Windows-only: embed the multi-size application icon into the .exe.
//!
//! The runtime window icon (title bar / taskbar) is set separately from the
//! embedded 256 px PNG via `app_icon()` in `src/main.rs`.  This resource is
//! what Explorer, shortcuts and pinned taskbar entries read from the file.

fn main() {
    println!("cargo:rerun-if-changed=assets/icon/lanlink.ico");

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icon/lanlink.ico");
        res.compile()
            .expect("failed to embed assets/icon/lanlink.ico (is the Windows SDK installed?)");
    }
}
