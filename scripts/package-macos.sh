#!/usr/bin/env bash
# Build LanLink on macOS (Apple Silicon / Intel) and wrap the binary in a .app.
# Usage: bash scripts/package-macos.sh
set -euo pipefail

cd "$(dirname "$0")/.."

echo "==> cargo build --release -p lanlink-app"
cargo build --release -p lanlink-app

APP="dist/LanLink.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/lanlink "$APP/Contents/MacOS/lanlink"
cp packaging/macos/Info.plist "$APP/Contents/Info.plist"
cp crates/app/assets/icon/lanlink.icns "$APP/Contents/Resources/lanlink.icns"
printf 'APPL????' > "$APP/Contents/PkgInfo"
chmod +x "$APP/Contents/MacOS/lanlink"

# Ad-hoc signature is enough to launch locally. macOS TCC permissions (Screen
# Recording / Accessibility) are tied to the code signature: rebuilding with a
# different ad-hoc signature may ask for permissions again. For day-to-day use,
# sign with a stable local certificate or an Apple Developer ID.
if command -v codesign >/dev/null 2>&1; then
    codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || \
        echo "warning: ad-hoc codesign failed; the app is unsigned"
fi

echo "==> built $APP"
echo "    first launch: open dist/LanLink.app   (or double-click in Finder)"
echo "    macOS will ask for 屏幕录制 (host) and 辅助功能 (control) permissions."
