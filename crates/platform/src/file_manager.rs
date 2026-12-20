//! Reveal a file in the system file manager ("Show in folder").
//!
//! Success here only means the launcher process was spawned; both Explorer
//! and `open` finish their work asynchronously after detaching. Callers that
//! need a hard guarantee should treat an `Err` as "fall back to opening the
//! containing folder yourself".

use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::Command;

/// Reveal `path` in the system file manager.
///
/// * Windows: `explorer.exe /select,"<absolute path>"` — opens the containing
///   folder with the item selected. The absolute path is passed with
///   `raw_arg` so the exact `explorer` syntax is emitted even when the path
///   contains spaces, commas or `&`. Relative paths are made absolute first
///   because Explorer resolves them against its own working directory.
/// * macOS: `open -R <path>` (Finder reveals and selects the item).
/// * Other platforms (compile-time fallback only): `xdg-open` on the parent
///   directory.
///
/// Returns an error when the path does not exist (checked first, so we never
/// silently open an unrelated Explorer window) or when the launcher cannot be
/// spawned. The spawned process is **not** waited on.
pub fn open_in_file_manager(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty() {
        bail!("cannot reveal an empty path in the file manager");
    }
    if !path.exists() {
        bail!("path does not exist: {}", path.display());
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;

        // Explorer's /select expects the target right after the comma. An
        // absolute path avoids any dependency on our working directory.
        let absolute = std::path::absolute(path)
            .with_context(|| format!("failed to resolve path {}", path.display()))?;
        let target = absolute.display().to_string();
        // Windows file names cannot contain a double quote, so wrapping the
        // path in quotes needs no further escaping. `raw_arg` emits the text
        // verbatim: explorer.exe /select,"C:\dir with spaces\file.txt"
        Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{target}\""))
            .spawn()
            .with_context(|| format!("failed to launch explorer.exe to reveal {target}"))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .with_context(|| format!("failed to launch `open -R` for {}", path.display()))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let directory = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .filter(|parent| !parent.as_os_str().is_empty())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| Path::to_path_buf(Path::new(".")))
        };
        Command::new("xdg-open")
            .arg(&directory)
            .spawn()
            .with_context(|| format!("failed to launch xdg-open for {}", directory.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A path that certainly does not exist (unique per process + nanosecond).
    fn missing_path() -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        std::env::temp_dir()
            .join(format!(
                "lanlink-platform-missing-{}-{nonce}",
                std::process::id()
            ))
            .join("file-that-does-not-exist.txt")
    }

    #[test]
    fn missing_path_is_an_error_and_never_spawns_a_launcher() {
        let path = missing_path();
        assert!(!path.exists());
        let err = open_in_file_manager(&path).expect_err("missing path must fail");
        let message = format!("{err:#}");
        assert!(
            message.contains("does not exist"),
            "unexpected error: {message}"
        );
    }

    #[test]
    fn empty_path_is_an_error() {
        let err = open_in_file_manager(Path::new("")).expect_err("empty path must fail");
        assert!(format!("{err:#}").contains("empty path"));
    }
}
