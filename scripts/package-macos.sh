#!/usr/bin/env bash
# 兼容旧入口：macOS 上构建并打包 dist/LanLink.app + 版本化 zip。
# 真正的构建/打包/桌面副本刷新逻辑只有一份：scripts/release.py。
# 用法：bash scripts/package-macos.sh [build 的额外参数，例如 --skip-tests]
set -euo pipefail
cd "$(dirname "$0")/.."
exec python3 scripts/release.py build "$@"
