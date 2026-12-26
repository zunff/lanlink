#!/usr/bin/env python3
"""LanLink 的唯一打包/发版入口。

    python scripts/release.py build
        跑测试 -> release 构建一次 -> 刷新 dist/ 桌面副本 -> 生成版本化 zip。
        本地 Windows 构建还会更新桌面快捷方式，使其始终指向
        dist/LanLink.exe 这个稳定路径。只改本地产物，不提交、不推送、不碰 GitHub。

    python scripts/release.py release 0.4.0 --notes docs/releases/v0.4.0.md
        在上面全部动作之前自动更新版本号，之后提交版本提交、打 tag、推送，
        并把同一批 dist 产物发布为 GitHub Release。Windows 上默认只发布
        Windows 产物；加 --fetch-macos 会等待本次提交的 Actions 成功，下载
        macOS arm64 artifact 一起上传（也可用 --macos-zip 提供现成 zip）。

只依赖 Python 3.10+ 标准库，以及 PATH 里的 cargo / git / gh（gh 仅发布时需要）。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path


def _use_utf8_stdio() -> None:
    """Windows 非交互管道默认可能是 cp1252；日志含中文时会 UnicodeEncodeError。"""
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure is not None:
            try:
                reconfigure(encoding="utf-8", errors="replace")
            except (AttributeError, ValueError, OSError):
                pass


_use_utf8_stdio()

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
CARGO_TOML = ROOT / "Cargo.toml"
CARGO_LOCK = ROOT / "Cargo.lock"
README = ROOT / "README.md"
INFO_PLIST = ROOT / "packaging" / "macos" / "Info.plist"
VERSION_FILES = (CARGO_TOML, CARGO_LOCK, README, INFO_PLIST)
APP_EXE = ROOT / "target" / "release" / ("lanlink.exe" if os.name == "nt" else "lanlink")
MAC_APP = ROOT / "target" / "release" / "lanlink"
MAC_ICON = ROOT / "crates" / "app" / "assets" / "icon" / "lanlink.icns"

VERSION_RE = re.compile(r"^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$")
WINDOWS_ZIP_RE = "LanLink-v{version}-windows-x64.zip"
MACOS_ZIP_RE = "LanLink-v{version}-macos-arm64.zip"
MAC_ARTIFACT = "lanlink-macos-arm64"
MAC_BUNDLE_ID = "com.lanlink.desktop"
MAC_SIGN_IDENTITY_ENV = "LANLINK_MACOS_SIGN_IDENTITY"


class ReleaseError(RuntimeError):
    pass


def info(message: str) -> None:
    print(f"==> {message}", flush=True)


def warn(message: str) -> None:
    print(f"warning: {message}", file=sys.stderr, flush=True)


def short_error(error: object, limit: int = 500) -> str:
    text = " ".join(str(error).split())
    return text if len(text) <= limit else text[: limit - 3] + "..."


def run_cmd(
    cmd: list[str],
    *,
    cwd: Path = ROOT,
    env: dict[str, str] | None = None,
    capture: bool = False,
    check: bool = True,
    show: bool = True,
) -> subprocess.CompletedProcess[str]:
    if show:
        info("$ " + " ".join(str(part) for part in cmd))
    if capture:
        result = subprocess.run(
            cmd,
            cwd=cwd,
            env=env,
            text=True,
            encoding="utf-8",
            errors="replace",
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
    else:
        result = subprocess.run(cmd, cwd=cwd, env=env)
    if check and result.returncode != 0:
        if capture:
            detail = (result.stderr or result.stdout or "").strip()
            raise ReleaseError(
                f"命令失败（exit {result.returncode}）：{' '.join(str(p) for p in cmd)}"
                + (f"\n{detail}" if detail else "")
            )
        raise ReleaseError(
            f"命令失败（exit {result.returncode}）：{' '.join(str(p) for p in cmd)}"
        )
    return result


def git(*args: str, check: bool = True) -> subprocess.CompletedProcess[str]:
    return run_cmd(["git", *args], capture=True, check=check, show=False)


def retry_network(label: str, action, *, attempts: int = 4, base_delay: float = 2.0):
    last: Exception | None = None
    for attempt in range(1, attempts + 1):
        try:
            return action()
        except ReleaseError as error:
            last = error
            if attempt == attempts:
                break
            delay = base_delay * attempt
            warn(
                f"{label} 失败（{short_error(error, 220)}），"
                f"{delay:.0f}s 后重试（{attempt}/{attempts - 1}）"
            )
            time.sleep(delay)
    assert last is not None
    raise ReleaseError(f"{label} 重试 {attempts} 次后仍失败：{short_error(last)}")


def run_network(cmd: list[str], *, attempts: int = 4, show: bool = True):
    if show:
        info("$ " + " ".join(cmd))

    def attempt():
        result = run_cmd(cmd, capture=True, check=False, show=False)
        if result.returncode == 0:
            return result
        detail = (result.stderr or result.stdout or "").strip()
        raise ReleaseError(detail or f"exit {result.returncode}")

    return retry_network(" ".join(cmd[:3]), attempt, attempts=attempts)


def gh_capture(args: list[str], *, allow_not_found: bool = False, attempts: int = 4):
    cmd = ["gh", *args]
    info("$ " + " ".join(cmd))

    def attempt():
        result = run_cmd(cmd, capture=True, check=False, show=False)
        if result.returncode == 0:
            return result
        detail = (result.stderr or result.stdout or "").strip()
        lowered = detail.lower()
        if allow_not_found and ("not found" in lowered or "http 404" in lowered):
            return None
        raise ReleaseError(detail or f"exit {result.returncode}")

    return retry_network("gh " + args[0], attempt, attempts=attempts)


def require_tool(name: str) -> None:
    if shutil.which(name) is None:
        raise ReleaseError(f"找不到 `{name}`，请先安装并确保它在 PATH 中。")


# ---------------------------------------------------------------------------
# 版本号与版本化文件
# ---------------------------------------------------------------------------


def parse_version(version: str) -> tuple[int, int, int]:
    match = VERSION_RE.match(version)
    if not match:
        raise ReleaseError(f"版本号必须是 X.Y.Z（例如 0.3.0），收到：{version!r}")
    return int(match.group(1)), int(match.group(2)), int(match.group(3))


def read_text_exact(path: Path) -> str:
    return path.read_bytes().decode("utf-8")


def write_text_exact(path: Path, text: str) -> None:
    path.write_bytes(text.encode("utf-8"))


def read_workspace_version() -> str:
    text = read_text_exact(CARGO_TOML)
    match = re.search(r"(?ms)^\[workspace\.package\]\s*$(.*?)(?=^\[|\Z)", text)
    if not match:
        raise ReleaseError("Cargo.toml 里找不到 [workspace.package]。")
    version = re.search(r'(?m)^version\s*=\s*"([^"]+)"', match.group(1))
    if not version:
        raise ReleaseError("Cargo.toml 的 [workspace.package] 里找不到 version。")
    return version.group(1)


def _sub_once(pattern: str, repl, text: str, what: str) -> str:
    updated, count = re.subn(pattern, repl, text)
    if count == 0:
        raise ReleaseError(f"更新版本号失败：在 {what} 中找不到预期的版本字段。")
    return updated


def bump_version_files(old: str, new: str) -> list[Path]:
    """把 old 改成 new；任何一步失败都会恢复原文。返回实际改动的文件。"""
    originals: dict[Path, str] = {}
    updated: dict[Path, str] = {}
    try:
        # Cargo.toml：只改 [workspace.package] 里的 version。
        text = read_text_exact(CARGO_TOML)
        originals[CARGO_TOML] = text
        pattern = re.compile(r"(?ms)^\[workspace\.package\]\s*$(.*?)(?=^\[|\Z)")
        match = pattern.search(text)
        if not match:
            raise ReleaseError("Cargo.toml 里找不到 [workspace.package]。")
        section = _sub_once(
            r'(?m)^version\s*=\s*"[^"]+"',
            f'version = "{new}"',
            match.group(1),
            "Cargo.toml",
        )
        updated[CARGO_TOML] = text[: match.start(1)] + section + text[match.end(1) :]

        # Cargo.lock：三个 workspace crate 的 version。
        text = read_text_exact(CARGO_LOCK)
        originals[CARGO_LOCK] = text
        pattern = re.compile(
            r'(\[\[package\]\]\r?\nname = "lanlink-(?:app|core|platform)"\r?\nversion = ")[^"]+(")'
        )
        lock_text, count = pattern.subn(lambda m: m.group(1) + new + m.group(2), text)
        if count != 3:
            raise ReleaseError(
                f"Cargo.lock 里预期有 3 个 lanlink workspace 包，实际匹配到 {count} 个。"
            )
        updated[CARGO_LOCK] = lock_text

        # README：当前版本与示例下载文件名。
        text = read_text_exact(README)
        originals[README] = text
        if f"当前版本 {old}" not in text:
            raise ReleaseError(f"README.md 里找不到「当前版本 {old}」。")
        readme_text = text.replace(f"当前版本 {old}", f"当前版本 {new}")
        readme_text = readme_text.replace(f"LanLink-v{old}-", f"LanLink-v{new}-")
        updated[README] = readme_text

        # macOS Info.plist：营销版本 + 递增的构建号。
        text = read_text_exact(INFO_PLIST)
        originals[INFO_PLIST] = text
        plist_text = _sub_once(
            r"(<key>CFBundleShortVersionString</key>\s*<string>)[^<]+(</string>)",
            lambda m: m.group(1) + new + m.group(2),
            text,
            "packaging/macos/Info.plist",
        )
        build_match = re.search(
            r"(<key>CFBundleVersion</key>\s*<string>)(\d+)(</string>)", plist_text
        )
        if not build_match:
            raise ReleaseError(
                "更新版本号失败：在 packaging/macos/Info.plist 中找不到 CFBundleVersion。"
            )
        build_number = int(build_match.group(2)) + 1
        updated[INFO_PLIST] = (
            plist_text[: build_match.start(2)]
            + str(build_number)
            + plist_text[build_match.end(2) :]
        )

        changed: list[Path] = []
        for path in VERSION_FILES:
            if updated[path] != originals[path]:
                write_text_exact(path, updated[path])
                changed.append(path)
        return changed
    except Exception:
        for path, original in originals.items():
            try:
                write_text_exact(path, original)
            except OSError:
                pass
        raise


def restore_from_git(paths: list[Path]) -> None:
    relative = [str(path.relative_to(ROOT)).replace("\\", "/") for path in paths]
    if relative:
        git("checkout", "--", *relative, check=False)


# ---------------------------------------------------------------------------
# 构建、桌面副本与打包
# ---------------------------------------------------------------------------


def ensure_not_locked(path: Path, what: str) -> None:
    """Windows 上正在运行的 exe 不能被覆盖；在构建前就给出明确提示。"""
    if os.name != "nt" or not path.exists():
        return
    try:
        with open(path, "r+b"):
            pass
    except PermissionError as error:
        raise ReleaseError(
            f"{path} 正在被占用（很可能 {what} 还开着）。请先关闭 LanLink，再重新运行。"
        ) from error
    except OSError as error:
        if getattr(error, "winerror", None) == 32:
            raise ReleaseError(
                f"{path} 正在被占用（很可能 {what} 还开着）。请先关闭 LanLink，再重新运行。"
            ) from error
        raise ReleaseError(f"无法检查 {path} 是否可写：{error}") from error


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def human_size(size: int) -> str:
    return f"{size:,} B ({size / (1024 * 1024):.2f} MiB)"


def copy_atomic(source: Path, destination: Path) -> None:
    if source.resolve() == destination.resolve():
        return
    destination.parent.mkdir(parents=True, exist_ok=True)
    temporary = destination.with_name(destination.name + ".new")
    try:
        shutil.copy2(source, temporary)
        os.replace(temporary, destination)
    except PermissionError as error:
        raise ReleaseError(
            f"无法写入 {destination}：文件可能正在被 LanLink 占用，请先关闭应用。"
        ) from error
    finally:
        if temporary.exists():
            temporary.unlink()


def ensure_windows_shortcut(dist_dir: Path) -> Path | None:
    """让桌面快捷方式指向稳定的 dist/LanLink.exe（不随版本号变化）。

    只使用 Windows 自带的 WScript.Shell COM 对象，不引入第三方 Python 包。
    CI 上没有桌面，调用方会跳过这里。
    """
    if os.name != "nt":
        return None
    target = (dist_dir / "LanLink.exe").resolve()
    if not target.is_file():
        raise ReleaseError(f"无法创建桌面快捷方式：找不到 {target}")
    shell = shutil.which("powershell") or shutil.which("pwsh")
    if not shell:
        raise ReleaseError("无法创建桌面快捷方式：找不到 PowerShell。")
    script = (
        "$ErrorActionPreference='Stop';"
        "$desktop=[Environment]::GetFolderPath('Desktop');"
        "if(-not $desktop){throw 'Desktop folder not found'};"
        "$path=Join-Path $desktop 'LanLink.lnk';"
        "$shell=New-Object -ComObject WScript.Shell;"
        "$link=$shell.CreateShortcut($path);"
        "$link.TargetPath=$env:LANLINK_SHORTCUT_TARGET;"
        "$link.WorkingDirectory=$env:LANLINK_SHORTCUT_WORKDIR;"
        "$link.IconLocation=($env:LANLINK_SHORTCUT_TARGET + ',0');"
        "$link.Description='LanLink';"
        "$link.Save();"
        "Write-Output $path"
    )
    env = os.environ.copy()
    env["LANLINK_SHORTCUT_TARGET"] = str(target)
    env["LANLINK_SHORTCUT_WORKDIR"] = str(target.parent)
    result = run_cmd(
        [shell, "-NoProfile", "-NonInteractive", "-Command", script],
        env=env,
        capture=True,
        check=False,
        show=False,
    )
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip()
        raise ReleaseError(f"无法更新桌面快捷方式：{detail or f'exit {result.returncode}'}")
    lines = [line.strip() for line in result.stdout.splitlines() if line.strip()]
    shortcut = Path(lines[-1]) if lines else Path("LanLink.lnk")
    info(f"桌面快捷方式已更新：{shortcut} -> {target}")
    return shortcut


def maybe_update_desktop_shortcut(dist_dir: Path, disabled: bool) -> None:
    """本地 Windows 默认更新桌面快捷方式；CI / 自定义 dist 试跑目录不碰桌面。"""
    if (
        os.name != "nt"
        or disabled
        or os.environ.get("CI")
        or os.environ.get("GITHUB_ACTIONS")
        or dist_dir.resolve() != DIST.resolve()
    ):
        return
    try:
        ensure_windows_shortcut(dist_dir)
    except ReleaseError as error:
        # 快捷方式不是发布资产，失败时不要让已经成功的构建/发布中断。
        warn(f"{error}；exe 仍在固定路径 {dist_dir / 'LanLink.exe'}")


def run_tests(skip_tests: bool) -> None:
    if skip_tests:
        warn("已按 --skip-tests 跳过测试。")
        return
    env = os.environ.copy()
    if os.name == "nt":
        # 本机 MSVC 编译 ring 调试信息会报 D8050；与 README 的验证方式一致。
        env["CARGO_PROFILE_DEV_DEBUG"] = "0"
        # tempfile::tempdir() 在本机系统 Temp 下可能因 ACL 报 PermissionDenied；
        # 测试临时目录改到仓库已忽略的 target/tmp 内，避免依赖外部 Temp 权限。
        test_temp = ROOT / "target" / "tmp" / "test-temp"
        test_temp.mkdir(parents=True, exist_ok=True)
        env["TEMP"] = str(test_temp)
        env["TMP"] = str(test_temp)
    info("运行测试（lanlink-core + lanlink-app）")
    run_cmd(["cargo", "test", "-p", "lanlink-core"], env=env)
    run_cmd(["cargo", "test", "-p", "lanlink-app"], env=env)


def build_release_binary() -> None:
    info("release 构建（只构建这一次）")
    run_cmd(["cargo", "build", "--release", "-p", "lanlink-app"])
    if not APP_EXE.is_file():
        raise ReleaseError(f"构建结束但找不到产物：{APP_EXE}")


def remove_stale_archives(dist_dir: Path, pattern: str, keep: Path) -> None:
    for old in dist_dir.glob(pattern):
        if old.resolve() != keep.resolve() and old.is_file():
            try:
                old.unlink()
                info(f"清理旧归档 {old}")
            except OSError as error:
                warn(f"无法清理旧归档 {old}：{error}")


def package_windows(dist_dir: Path, version: str) -> list[Path]:
    dist_dir.mkdir(parents=True, exist_ok=True)
    desktop_exe = dist_dir / "LanLink.exe"
    desktop_readme = dist_dir / "README.md"
    copy_atomic(APP_EXE, desktop_exe)
    copy_atomic(README, desktop_readme)

    archive = dist_dir / WINDOWS_ZIP_RE.format(version=version)
    temporary = archive.with_name(archive.name + ".tmp")
    try:
        with zipfile.ZipFile(
            temporary, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=6
        ) as bundle:
            bundle.write(desktop_exe, arcname="LanLink.exe")
            bundle.write(desktop_readme, arcname="README.md")
        os.replace(temporary, archive)
    finally:
        if temporary.exists():
            temporary.unlink()
    remove_stale_archives(dist_dir, "LanLink-v*-windows-x64.zip", archive)
    info(f"桌面副本已更新：{desktop_exe}")
    info(f"Windows 发布包：{archive}（{human_size(archive.stat().st_size)}）")
    return [desktop_exe, archive]


def package_macos(dist_dir: Path, version: str) -> list[Path]:
    if shutil.which("ditto") is None:
        raise ReleaseError("macOS 打包需要 `ditto`。")
    dist_dir.mkdir(parents=True, exist_ok=True)
    app_bundle = dist_dir / "LanLink.app"
    if app_bundle.exists():
        shutil.rmtree(app_bundle)
    (app_bundle / "Contents" / "MacOS").mkdir(parents=True)
    (app_bundle / "Contents" / "Resources").mkdir(parents=True)
    binary = app_bundle / "Contents" / "MacOS" / "lanlink"
    shutil.copy2(MAC_APP, binary)
    binary.chmod(binary.stat().st_mode | 0o111)
    shutil.copy2(INFO_PLIST, app_bundle / "Contents" / "Info.plist")
    shutil.copy2(MAC_ICON, app_bundle / "Contents" / "Resources" / "lanlink.icns")
    (app_bundle / "Contents" / "PkgInfo").write_text("APPL????", encoding="ascii")

    sign_macos_bundle(app_bundle)

    archive = dist_dir / MACOS_ZIP_RE.format(version=version)
    if archive.exists():
        archive.unlink()
    run_cmd(
        [
            "ditto",
            "-c",
            "-k",
            "--sequesterRsrc",
            "--keepParent",
            str(app_bundle),
            str(archive),
        ],
        capture=True,
    )
    remove_stale_archives(dist_dir, "LanLink-v*-macos-arm64.zip", archive)
    info(f"桌面 .app 已更新：{app_bundle}")
    info(f"macOS 发布包：{archive}（{human_size(archive.stat().st_size)}）")
    return [archive]


def sign_macos_bundle(app_bundle: Path) -> None:
    """用固定签名身份给 .app 签名，并确认 designated requirement 不含 cdhash。

    背景：macOS TCC 把屏幕录制、辅助功能授权绑定到代码的 designated
    requirement。ad-hoc 签名的 requirement 是本次构建的 cdhash，升级后
    哈希变化，系统设置里旧开关仍是开的，但新进程已经不再匹配。发布构建
    必须使用同一个证书（`LANLINK_MACOS_SIGN_IDENTITY`）才能让授权跨版本
    保留；只有本地开发构建才回退到 ad-hoc。
    """
    identity = os.environ.get(MAC_SIGN_IDENTITY_ENV, "").strip() or None
    if shutil.which("codesign") is None:
        if identity:
            raise ReleaseError(
                f"已设置 {MAC_SIGN_IDENTITY_ENV}={identity!r}，但找不到 codesign，"
                "无法生成可保留 macOS 权限的安装包。"
            )
        warn("找不到 codesign；.app 将保持未签名，系统权限每次构建后都会失效。")
        return

    if identity is None:
        sign = ["codesign", "--force", "--deep", "--sign", "-", str(app_bundle)]
    else:
        # 显式固定 identifier 和证书；--timestamp=none 让自签证书签名不必访问
        # Apple 时间戳服务。证书本身（包括公钥）会随签名一起写入 .app。
        sign = [
            "codesign",
            "--force",
            "--deep",
            "--sign",
            identity,
            "--identifier",
            MAC_BUNDLE_ID,
            "--timestamp=none",
            str(app_bundle),
        ]
    signed = run_cmd(sign, capture=True, check=False, show=False)
    if signed.returncode != 0:
        detail = (signed.stderr or signed.stdout or "").strip()
        if identity:
            raise ReleaseError(
                f"macOS 固定签名失败（{identity}）：{detail or f'exit {signed.returncode}'}。"
                "请确认签名证书已导入且 codesign 能访问其私钥。"
            )
        warn(f"ad-hoc codesign 失败；.app 将保持未签名或旧签名：{short_error(detail, 240)}")
        return

    verified = run_cmd(
        ["codesign", "--verify", "--deep", "--strict", "--verbose=2", str(app_bundle)],
        capture=True,
        check=False,
        show=False,
    )
    if verified.returncode != 0:
        detail = (verified.stderr or verified.stdout or "").strip()
        if identity:
            raise ReleaseError(
                f"macOS 签名校验失败：{detail or f'exit {verified.returncode}'}"
            )
        warn(f"ad-hoc 签名校验失败：{short_error(detail, 240)}")

    requirement = run_cmd(
        ["codesign", "-d", "-r-", str(app_bundle)],
        capture=True,
        check=False,
        show=False,
    )
    requirement_text = "\n".join(
        part.strip()
        for part in (requirement.stdout or "", requirement.stderr or "")
        if part.strip()
    )
    if identity is None:
        warn(
            "macOS 使用 ad-hoc 签名：系统授权绑定本次构建的 cdhash，"
            "每次构建/升级后都可能需要重新授权。发布构建请设置 "
            f"{MAC_SIGN_IDENTITY_ENV}。"
        )
        return
    if "certificate" not in requirement_text or "cdhash" in requirement_text:
        raise ReleaseError(
            "macOS 签名没有产生证书绑定的 designated requirement，"
            "系统权限仍会随构建失效。\n"
            f"identity={identity}\n{requirement_text or '（codesign 没有输出 requirement）'}"
        )
    info(f"macOS 固定签名身份：{identity}")
    info(f"macOS designated requirement：{requirement_text}")


def build_and_stage(version: str, dist_dir: Path, skip_tests: bool) -> list[Path]:
    ensure_not_locked(dist_dir / "LanLink.exe", "dist/LanLink.exe（桌面快捷方式指向它）")
    ensure_not_locked(APP_EXE, "target/release/lanlink.exe")
    run_tests(skip_tests)
    build_release_binary()
    if os.name == "nt":
        return package_windows(dist_dir, version)
    if sys.platform == "darwin":
        return package_macos(dist_dir, version)
    raise ReleaseError("仅支持在 Windows 或 macOS 上打包 LanLink。")


def cmd_build(args: argparse.Namespace) -> int:
    require_tool("cargo")
    if sys.platform not in ("win32", "darwin"):
        raise ReleaseError("仅支持在 Windows 或 macOS 上打包 LanLink。")
    version = read_workspace_version()
    parse_version(version)
    dist_dir = Path(args.dist_dir).expanduser().resolve() if args.dist_dir else DIST
    assets = build_and_stage(version, dist_dir, args.skip_tests)
    info(f"构建完成：{version}")
    for asset in assets:
        info(f"  {asset}  sha256={sha256_file(asset)}")
    maybe_update_desktop_shortcut(dist_dir, args.no_shortcut)
    return 0


# ---------------------------------------------------------------------------
# GitHub Actions 的 macOS 产物
# ---------------------------------------------------------------------------


def validate_macos_zip(path: Path) -> None:
    if not path.is_file():
        raise ReleaseError(f"找不到 macOS 包：{path}")
    try:
        with zipfile.ZipFile(path) as bundle:
            names = bundle.namelist()
    except zipfile.BadZipFile as error:
        raise ReleaseError(f"{path} 不是有效的 zip：{error}") from error
    if not any(name.startswith("LanLink.app/") for name in names):
        raise ReleaseError(f"{path} 里没有 LanLink.app，不像是 macOS 发布包。")


def stage_macos_zip(source: Path, dist_dir: Path, version: str) -> Path:
    validate_macos_zip(source)
    target = dist_dir / MACOS_ZIP_RE.format(version=version)
    copy_atomic(source, target)
    remove_stale_archives(dist_dir, "LanLink-v*-macos-arm64.zip", target)
    return target


def run_has_successful_macos_job(run_id: int) -> bool:
    """Whether this run's macOS job already uploaded its artifact.

    A matrix run is only marked successful after every OS finishes. Windows
    can take much longer than macOS, but the macOS artifact is ready as soon as
    its own job completes, so `--fetch-macos` does not need to wait for the
    unrelated Windows job.
    """
    result = gh_capture(["run", "view", str(run_id), "--json", "jobs"], attempts=2)
    try:
        jobs = json.loads(result.stdout or "{}").get("jobs", [])
    except json.JSONDecodeError as error:
        raise ReleaseError(f"无法解析 run {run_id} 的 jobs：{error}") from error
    return any(
        "macos" in str(job.get("name", "")).lower()
        and job.get("status") == "completed"
        and job.get("conclusion") == "success"
        for job in jobs
    )


def fetch_macos_artifact(
    commit: str, dist_dir: Path, version: str, timeout: int, poll: int = 8
) -> Path:
    """等待本次提交的 CI 完成，下载 macos-15 构建的 zip 并放进 dist。"""
    info(f"等待 GitHub Actions 为 {commit[:12]} 构建 macOS 包（超时 {timeout}s）")
    deadline = time.monotonic() + timeout
    last_line: str | None = None
    success_run: int | None = None
    while time.monotonic() < deadline:
        result = gh_capture(
            [
                "run",
                "list",
                "--workflow",
                "build.yml",
                "--commit",
                commit,
                "--limit",
                "10",
                "--json",
                "databaseId,headSha,status,conclusion,createdAt,url",
            ],
            attempts=3,
        )
        try:
            runs = json.loads(result.stdout or "[]")
        except json.JSONDecodeError as error:
            raise ReleaseError(f"无法解析 gh run list 输出：{error}") from error
        runs = [run for run in runs if run.get("headSha") == commit]
        if runs:
            summary = ", ".join(
                f"{run.get('databaseId')}:{run.get('status')}/{run.get('conclusion') or '-'}"
                for run in runs
            )
            if summary != last_line:
                info(f"CI 状态：{summary}")
                last_line = summary
            successful = [
                run
                for run in runs
                if run.get("status") == "completed" and run.get("conclusion") == "success"
            ]
            if successful:
                success_run = int(successful[0]["databaseId"])
                break
            for run in runs:
                run_id = int(run["databaseId"])
                try:
                    mac_ready = run_has_successful_macos_job(run_id)
                except ReleaseError as error:
                    # A transient jobs query failure should not throw away a
                    # run that may finish on the next poll.
                    info(f"暂时无法读取 run {run_id} 的 jobs：{short_error(error, 160)}")
                    continue
                if mac_ready:
                    success_run = run_id
                    info(
                        f"macOS CI job 已成功（run {run_id}），开始下载 artifact，"
                        "无需等待同一次运行的 Windows job。"
                    )
                    break
            if success_run is not None:
                break
            active = [run for run in runs if run.get("status") != "completed"]
            if not active:
                failed = ", ".join(str(run.get("url") or run.get("databaseId")) for run in runs)
                raise ReleaseError(f"CI 已结束但没有成功运行：{failed}")
        else:
            if last_line != "waiting":
                info("CI 尚未创建本次提交的运行，继续等待...")
                last_line = "waiting"
        time.sleep(poll)
    if success_run is None:
        raise ReleaseError(
            f"等待 macOS CI 产物超时（{timeout}s）。可用 `gh run list --commit {commit}` 查看；"
            "CI 成功后重新运行本命令即可继续上传发布。"
        )

    info(f"下载 CI 产物 {MAC_ARTIFACT}（run {success_run}）")
    last_error: Exception | None = None
    for attempt in range(1, 4):
        with tempfile.TemporaryDirectory(prefix="lanlink-macos-ci-") as temp_dir:
            download = run_cmd(
                [
                    "gh",
                    "run",
                    "download",
                    str(success_run),
                    "--name",
                    MAC_ARTIFACT,
                    "--dir",
                    temp_dir,
                ],
                capture=True,
                check=False,
                show=False,
            )
            if download.returncode == 0:
                candidates = sorted(Path(temp_dir).rglob("*.zip"))
                for candidate in candidates:
                    try:
                        validate_macos_zip(candidate)
                    except ReleaseError:
                        continue
                    target = stage_macos_zip(candidate, dist_dir, version)
                    info(f"macOS 发布包已就绪：{target}（{human_size(target.stat().st_size)}）")
                    return target
                last_error = ReleaseError("下载的 CI artifact 里找不到有效的 LanLink.app zip。")
            else:
                last_error = ReleaseError(
                    (download.stderr or download.stdout or "gh run download 失败").strip()
                )
        if attempt < 3:
            delay = 3 * attempt
            warn(f"下载 macOS 产物失败，{delay}s 后重试：{short_error(last_error, 220)}")
            time.sleep(delay)
    raise ReleaseError(f"下载 macOS 产物失败：{short_error(last_error)}")


# ---------------------------------------------------------------------------
# GitHub Release
# ---------------------------------------------------------------------------


def release_view(tag: str) -> dict | None:
    result = gh_capture(
        ["release", "view", tag, "--json", "isDraft,assets,url"],
        allow_not_found=True,
    )
    if result is None:
        return None
    try:
        return json.loads(result.stdout)
    except json.JSONDecodeError as error:
        raise ReleaseError(f"无法解析 gh release view 输出：{error}") from error


def render_release_notes(notes: str, assets: list[Path]) -> str:
    lines = [notes.strip(), "", "## 下载与校验（scripts/release.py 自动生成）", ""]
    for asset in assets:
        name = asset.name
        if name == "LanLink.exe":
            description = "Windows x64 单文件"
        elif name.endswith("-windows-x64.zip"):
            description = "Windows x64（exe + README）"
        elif name.endswith("-macos-arm64.zip"):
            description = "macOS 15+ Apple Silicon（.app）"
        else:
            description = "附加产物"
        size = asset.stat().st_size
        lines.append(
            f"- `{name}` — {description}，{size:,} B（{size / (1024 * 1024):.2f} MiB），"
            f"SHA-256：`{sha256_file(asset)}`"
        )
    lines.append("")
    return "\n".join(lines)


def publish_release(tag: str, title: str, notes: str, assets: list[Path]) -> str:
    notes_handle = tempfile.NamedTemporaryFile(
        "w", encoding="utf-8", newline="\n", suffix=".md", delete=False
    )
    notes_path = Path(notes_handle.name)
    try:
        notes_handle.write(notes)
        notes_handle.close()

        existing = release_view(tag)
        if existing is None:
            info(f"创建草稿 Release {tag}")
        else:
            info(f"更新已有 Release {tag}（草稿={existing.get('isDraft')}）")

        def ensure_draft() -> None:
            if release_view(tag) is not None:
                return
            created = run_cmd(
                [
                    "gh",
                    "release",
                    "create",
                    tag,
                    "--draft",
                    "--verify-tag",
                    "--title",
                    title,
                    "--notes-file",
                    str(notes_path),
                ],
                capture=True,
                check=False,
                show=False,
            )
            if created.returncode != 0 and release_view(tag) is None:
                detail = (created.stderr or created.stdout or "").strip()
                raise ReleaseError(detail or f"gh release create exit {created.returncode}")

        retry_network("创建 GitHub Release 草稿", ensure_draft, attempts=5)
        info("$ gh release edit " + tag + " --title --notes-file")
        retry_network(
            "更新 Release 标题与说明",
            lambda: _must_succeed(
                [
                    "gh",
                    "release",
                    "edit",
                    tag,
                    "--title",
                    title,
                    "--notes-file",
                    str(notes_path),
                ]
            ),
            attempts=5,
        )
        for asset in assets:
            info(f"上传 {asset.name}（{human_size(asset.stat().st_size)}）")
            retry_network(
                f"上传 {asset.name}",
                lambda asset=asset: _must_succeed(
                    ["gh", "release", "upload", tag, str(asset), "--clobber"]
                ),
                attempts=5,
                base_delay=3.0,
            )
        retry_network(
            "发布 Release",
            lambda: _must_succeed(
                ["gh", "release", "edit", tag, "--draft=false", "--latest"]
            ),
            attempts=5,
        )
        final = release_view(tag)
        if final is None:
            raise ReleaseError(f"发布后找不到 Release {tag}")
        if final.get("isDraft"):
            raise ReleaseError(f"Release {tag} 仍处于草稿状态。")
        uploaded = {a.get("name"): a.get("state") for a in final.get("assets", [])}
        for asset in assets:
            state = uploaded.get(asset.name)
            if state not in ("uploaded", "starter"):
                raise ReleaseError(f"Release 资产 {asset.name} 状态异常：{state!r}")
        url = str(final.get("url") or "")
        info(f"GitHub Release 已发布：{url}")
        return url
    finally:
        try:
            notes_path.unlink()
        except OSError:
            pass


def _must_succeed(cmd: list[str]) -> None:
    result = run_cmd(cmd, capture=True, check=False, show=False)
    if result.returncode != 0:
        detail = (result.stderr or result.stdout or "").strip()
        raise ReleaseError(detail or f"exit {result.returncode}")


# ---------------------------------------------------------------------------
# 完整发布流程
# ---------------------------------------------------------------------------


def check_git_prerequisites(version: str, resuming: bool) -> str:
    branch = git("rev-parse", "--abbrev-ref", "HEAD").stdout.strip()
    if branch != "main":
        raise ReleaseError(f"发布必须在 main 分支进行，当前在 {branch!r}。")
    dirty = git("status", "--porcelain").stdout.strip()
    if dirty:
        raise ReleaseError(
            "工作区不干净。请先提交或清理以下改动，再运行发布：\n" + dirty
        )
    run_network(["gh", "auth", "status"])
    run_network(["git", "fetch", "origin", "main"])
    ancestor = run_cmd(
        ["git", "merge-base", "--is-ancestor", "origin/main", "HEAD"],
        capture=True,
        check=False,
        show=False,
    )
    if ancestor.returncode != 0:
        raise ReleaseError("本地 main 落后于 origin/main，请先同步（pull/rebase）再发布。")

    head = git("rev-parse", "HEAD").stdout.strip()
    tag = f"v{version}"
    local = git("rev-parse", "-q", "--verify", f"refs/tags/{tag}", check=False)
    if local.returncode == 0:
        if not resuming:
            raise ReleaseError(f"本地已存在 tag {tag}，但当前版本是 {read_workspace_version()}。")
        tagged = git("rev-list", "-n", "1", tag).stdout.strip()
        if tagged != head:
            raise ReleaseError(f"本地 tag {tag} 指向 {tagged[:12]}，不是当前 HEAD {head[:12]}。")

    remote = run_network(
        ["git", "ls-remote", "--tags", "origin", f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"]
    )
    remote_lines = [line.split() for line in remote.stdout.splitlines() if line.strip()]
    if remote_lines:
        remote_commit = remote_lines[-1][0]
        if remote_commit != head:
            raise ReleaseError(
                f"远端 tag {tag} 已存在并指向 {remote_commit[:12]}，不能重发到 {head[:12]}。"
            )
        if not resuming:
            raise ReleaseError(f"远端 tag {tag} 已存在。")

    existing = release_view(tag)
    if existing is not None and not resuming:
        raise ReleaseError(f"GitHub Release {tag} 已存在；只有续传同版本发布时才允许复用。")
    return head


def cmd_release(args: argparse.Namespace) -> int:
    version = args.version
    parse_version(version)
    for tool in ("cargo", "git", "gh"):
        require_tool(tool)
    if sys.platform not in ("win32", "darwin"):
        raise ReleaseError("仅支持在 Windows 或 macOS 上发布 LanLink。")
    if args.macos_zip and args.fetch_macos:
        raise ReleaseError("--macos-zip 与 --fetch-macos 不能同时使用。")

    title = args.title or f"LanLink v{version}"
    notes_path = (
        Path(args.notes).expanduser().resolve()
        if args.notes
        else (ROOT / "docs" / "releases" / f"v{version}.md")
    )
    if not notes_path.is_file():
        raise ReleaseError(
            f"找不到发布说明：{notes_path}。请先写好并提交，或用 --notes 指定文件。"
        )
    notes = notes_path.read_text(encoding="utf-8").strip()
    if not notes:
        raise ReleaseError(f"发布说明是空的：{notes_path}")

    current = read_workspace_version()
    old_tuple = parse_version(current)
    new_tuple = parse_version(version)
    if new_tuple < old_tuple:
        raise ReleaseError(f"不能从 {current} 降级发布到 {version}。")
    resuming = current == version

    info(f"目标版本 {version}（当前 Cargo.toml 版本 {current}）")
    head = check_git_prerequisites(version, resuming)
    ensure_not_locked(DIST / "LanLink.exe", "dist/LanLink.exe（桌面快捷方式指向它）")
    ensure_not_locked(APP_EXE, "target/release/lanlink.exe")

    if resuming:
        head_subject = git("log", "-1", "--format=%s").stdout.strip()
        if head_subject != f"chore(release): v{version}":
            warn(f"版本号已经是 {version}，当前提交 {head_subject!r} 不是版本提交；直接打包发布现有版本。")

    bumped: list[Path] = []
    if not resuming:
        info(f"更新版本号 {current} -> {version}（Cargo.toml / Cargo.lock / README / Info.plist）")
        bumped = bump_version_files(current, version)
    try:
        assets = build_and_stage(version, DIST, args.skip_tests)
        maybe_update_desktop_shortcut(DIST, args.no_shortcut)
    except Exception:
        if bumped:
            warn("构建或打包失败，恢复被脚本改写的版本文件。")
            restore_from_git(bumped)
        raise

    if bumped:
        status_lines = [
            line for line in git("status", "--porcelain").stdout.splitlines() if line.strip()
        ]
        allowed = {
            str(path.relative_to(ROOT)).replace("\\", "/"): path for path in bumped
        }
        unexpected = [
            line for line in status_lines if line[3:].strip() not in allowed
        ]
        if unexpected:
            restore_from_git(bumped)
            raise ReleaseError(
                "打包过程改动了版本文件之外的内容，已恢复版本文件，请检查：\n"
                + "\n".join(unexpected)
            )
        changed = [line[3:].strip() for line in status_lines]
        if not changed:
            restore_from_git(bumped)
            raise ReleaseError("版本文件没有产生任何变化，已恢复。")
        git("add", "--", *changed)
        info(f"$ git commit -m 'chore(release): v{version}'")
        commit = run_cmd(
            ["git", "commit", "-m", f"chore(release): v{version}"],
            capture=True,
            check=False,
            show=False,
        )
        if commit.returncode != 0:
            detail = (commit.stderr or commit.stdout or "").strip()
            raise ReleaseError(f"版本提交失败：{detail}")
        info(f"已提交版本变更：{f'chore(release): v{version}'}")
        head = git("rev-parse", "HEAD").stdout.strip()

    tag = f"v{version}"
    local_tag = git("rev-parse", "-q", "--verify", f"refs/tags/{tag}", check=False)
    if local_tag.returncode != 0:
        info(f"创建附注 tag {tag}")
        git("tag", "-a", tag, "-m", title)
    else:
        info(f"复用已有 tag {tag}")

    info("推送 main 与 tag 到 origin")
    run_network(["git", "push", "origin", "HEAD:main"])
    run_network(["git", "push", "origin", tag])

    # 同一批 dist 产物既留给桌面，也原样上传到 GitHub Release。
    if os.name == "nt":
        if args.macos_zip:
            mac_zip = stage_macos_zip(Path(args.macos_zip).expanduser().resolve(), DIST, version)
            assets.append(mac_zip)
        elif args.fetch_macos:
            mac_zip = fetch_macos_artifact(head, DIST, version, args.ci_timeout)
            assets.append(mac_zip)
        else:
            info("本次只发布 Windows 产物；要附带 macOS 包请加 --fetch-macos 或 --macos-zip。")
    elif sys.platform == "darwin":
        if args.macos_zip:
            warn("当前在 macOS 上，忽略 --macos-zip（已使用本地构建的 .app）。")
        info("macOS 本地已生成 .app 包；本脚本在 macOS 上不额外拉取 Windows 产物。")

    # 去重（例如重试时同一路径已在列表里）。
    unique_assets: list[Path] = []
    seen: set[str] = set()
    for asset in assets:
        if asset.name not in seen:
            seen.add(asset.name)
            unique_assets.append(asset)
    final_notes = render_release_notes(notes, unique_assets)
    url = publish_release(tag, title, final_notes, unique_assets)

    info("完成。产物只来自同一批构建：")
    info(f"  桌面快捷方式：{DIST / 'LanLink.exe' if os.name == 'nt' else DIST / 'LanLink.app'}")
    for asset in unique_assets:
        info(f"  Release 资产：{asset.name}  {human_size(asset.stat().st_size)}  sha256={sha256_file(asset)}")
    info(f"  Release：{url}")
    return 0


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="release.py",
        description="LanLink 的唯一打包/发版入口：构建一次，同时服务桌面副本与 GitHub Release。",
        formatter_class=argparse.RawDescriptionHelpFormatter,
        epilog=(
            "示例：\n"
            "  python scripts/release.py build\n"
            "  python scripts/release.py build --skip-tests\n"
            "  python scripts/release.py release 0.4.0 --title \"LanLink v0.4.0 — 权限引导、远控免重复确认与设备地址\" "
            "--notes docs/releases/v0.4.0.md\n"
            "  python scripts/release.py release 0.4.0 --notes docs/releases/v0.4.0.md --fetch-macos\n"
        ),
    )
    sub = parser.add_subparsers(dest="command", required=True)

    build = sub.add_parser(
        "build",
        help="测试 + release 构建一次，更新 dist 桌面副本和版本化 zip（不碰 Git/GitHub）",
    )
    build.add_argument("--skip-tests", action="store_true", help="跳过测试（只在明确需要省时间时用）")
    build.add_argument(
        "--dist-dir",
        help="把桌面副本和 zip 写到别的目录（CI/试跑用；默认是仓库的 dist/）",
    )
    build.add_argument(
        "--no-shortcut",
        action="store_true",
        help="不在本机桌面创建/更新 LanLink.lnk（CI 会自动跳过）",
    )
    build.set_defaults(func=cmd_build)

    release = sub.add_parser(
        "release",
        help="完整发版：更新版本号 -> 测试与构建 -> 更新 dist -> 提交/tag/推送 -> GitHub Release",
    )
    release.add_argument("version", help="目标版本号 X.Y.Z（脚本自动写进所有版本文件）")
    release.add_argument("--title", help="Release 标题与附注 tag 的消息（默认 LanLink vX.Y.Z）")
    release.add_argument(
        "--notes",
        help="发布说明 Markdown 路径（默认 docs/releases/vX.Y.Z.md）；下载列表与 SHA-256 由脚本追加",
    )
    release.add_argument("--skip-tests", action="store_true", help="跳过测试（不建议）")
    release.add_argument(
        "--no-shortcut",
        action="store_true",
        help="不在本机桌面创建/更新 LanLink.lnk（CI 会自动跳过）",
    )
    release.add_argument(
        "--fetch-macos",
        action="store_true",
        help="Windows 上额外等待本次提交的 CI 构建 macOS 包并一起上传（较慢；CI 不可用时不要加）",
    )
    release.add_argument(
        "--macos-zip",
        help="Windows 上改用这份已构建的 macOS arm64 zip（不再等待 CI）",
    )
    release.add_argument(
        "--ci-timeout",
        type=int,
        default=1800,
        help="等待 macOS CI 产物的秒数（默认 1800）",
    )
    release.set_defaults(func=cmd_release)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return int(args.func(args))
    except ReleaseError as error:
        print(f"error: {error}", file=sys.stderr, flush=True)
        return 1
    except KeyboardInterrupt:
        print("interrupted", file=sys.stderr)
        return 130


if __name__ == "__main__":
    raise SystemExit(main())
