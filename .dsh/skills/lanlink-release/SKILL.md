---
name: lanlink-release
description: "发布 LanLink 桌面版：用 scripts/release.py 一次完成版本号更新、测试、release 构建、刷新 dist 桌面副本，并提交、打 tag、推送和发布 GitHub Release。"
whenToUse: "当用户要求给 LanLink 打包、更新桌面快捷方式指向的版本、做发布前检查、发版、打 tag 或发布/重发 GitHub Release 时使用。"
---

# LanLink 打包与发布

所有构建、桌面副本刷新和 GitHub Release 都只走 [`scripts/release.py`](../../../scripts/release.py)。不要手工重复 `cargo build`、复制 exe、另造 zip 名字或在网页上手动上传资产；那样正是过去多个副本版本不一致的原因。

## 产物只有一个来源

| 位置 | 内容 | 谁维护 |
|---|---|---|
| `target/release/lanlink.exe`（macOS 为 `lanlink`） | cargo 的原始 release 输出 | 仅 `release.py` 构建一次 |
| `dist/LanLink.exe` + `dist/README.md` | 桌面快捷方式实际启动的副本（固定相对路径，不随版本号变化） | `release.py build` 原子替换 |
| 当前用户桌面 `LanLink.lnk` | 指向 `dist/LanLink.exe`、工作目录为 `dist` 的快捷方式 | 本地 Windows 的 `release.py build/release` 自动更新（CI 跳过） |
| `dist/LanLink-v<版本>-windows-x64.zip` | 同一批 dist 副本 + README 打成的包 | `release.py` |
| `dist/LanLink-v<版本>-macos-arm64.zip` | macOS 的 `.app`（macOS 本机构建，或 Windows 上拉取同提交 CI 的 `lanlink-macos-arm64` artifact） | `release.py` |
| GitHub Release `v<版本>` | 原样上传上述 `LanLink.exe` 与版本化 zip；下载列表和 SHA-256 由脚本生成 | `release.py release` |

GitHub Actions 只负责构建测试和提供 macOS artifact，不再手工打包另一套上传。`dist/`、`target/` 都被 `.gitignore` 忽略。

## 运行环境

- 需要 Python 3.10+、Rust 1.100+、Git；发布还需要已登录的 `gh`（`gh auth status` 成功）。
- Windows 上本机的 `python` 可能是 Microsoft Store 的占位程序。若 `python --version` 不是真 Python，改用 DSH 内置解释器（先用 `load_workspace_dependencies` 取路径），本机为：
  `C:\Users\zunff\.dsh\dsh-runtimes\dsh-primary-runtime\dependencies\python\python.exe`
- 下文命令都从仓库根目录运行；把 `<py>` 换成可用的 Python 解释器。

## macOS 固定签名（必须保留）

- macOS TCC（屏幕录制、辅助功能）把授权绑定到代码签名的 designated requirement。ad-hoc 签名的 requirement 是某次构建的 cdhash，升级后旧开关看起来仍开着，但新版本已经无法匹配。发布用的 macOS 包必须用同一张证书签名。
- 仓库 Actions Secrets：`MACOS_SIGNING_P12`（PKCS#12 的 base64）和 `MACOS_SIGNING_P12_PASSWORD`。CI 的 macOS job 会把证书导入临时 keychain，并设置 `LANLINK_MACOS_SIGN_IDENTITY=LanLink Release Signing`；`scripts/release.py` 用该身份签名、校验 `codesign --verify`，并要求 designated requirement 包含 `certificate` 且不含 `cdhash`，否则构建失败。公钥证书是 `packaging/macos/lanlink-release-signing.pem`（证书名 `LanLink Release Signing`，有效期至 2036-12）。
- 私钥只存在 GitHub Actions Secrets，**不要**把 `.p12`、密码或私钥写进仓库或日志。`main` / 手动 CI 缺少 secret 会失败；只有 fork PR 和本地未设置 `LANLINK_MACOS_SIGN_IDENTITY` 的 macOS 构建会回退 ad-hoc（仅供开发）。
- 检查构建日志里的 `macOS designated requirement` 必须是 `identifier "com.lanlink.desktop" and certificate ...` 形式。更换证书、改变 bundle identifier 或回退 ad-hoc 都会让所有用户的旧授权失效，需要再次重新授权；除轮换证书外不要改动签名身份。
- 用户侧修复入口：权限引导与「设置 → 网络与权限」的「重新授权…」会调用 `tccutil reset ScreenCapture/Accessibility com.lanlink.desktop`，随后重新申请两项权限；屏幕录制仍需退出并重开 LanLink。手动命令相同。仅处理 LanLink 自己的授权，不得重置全局 TCC。

## 只打包 / 刷新桌面副本（不发布）

```powershell
& <py> scripts/release.py build
# 已确认不需要测试时才用：
& <py> scripts/release.py build --skip-tests
```

它会跑 `lanlink-core` 与 `lanlink-app` 测试，执行一次 `cargo build --release -p lanlink-app`，原子替换 `dist/LanLink.exe`/`README.md`，生成当前版本 zip，并打印每个产物的 SHA-256。本地 Windows 还会把当前用户桌面的 `LanLink.lnk` 更新为指向 `dist/LanLink.exe`（`--no-shortcut` 可关闭；CI 或 `--dist-dir PATH` 试跑不会改快捷方式）。不会提交、推送或碰 GitHub。

## 正式发布（需要用户明确给出目标版本）

前提：

1. 要发布的代码改动已经提交并推送到 `origin/main`，工作区干净；发布必须在 `main` 上。
2. 在 `docs/releases/v<版本>.md` 写好并提交给用户看的变更说明（新增、修复、已知限制）。不要在里面写下载大小/SHA-256，脚本会自动追加「下载与校验」一节。
3. **关闭正在运行的 LanLink**（包括 `dist\LanLink.exe`）。Windows 不允许覆盖运行中的 exe，脚本会在构建前检测并给出明确报错。
4. 用户已明确同意发布该版本。版本号 `X.Y.Z` 是 semver，由用户指定或确认；不要自行猜测并公开发布。

一条命令完成剩余全部步骤：

```powershell
& <py> scripts/release.py release 0.3.0 --title "LanLink v0.3.0 — GPUI 界面重做" --notes docs/releases/v0.3.0.md
```

执行顺序：

1. 预检：`main`、干净工作区、`gh auth`、`origin/main` 是 HEAD 祖先、本地/远端 tag 与 Release 不冲突、桌面 exe 未被占用、发布说明存在。
2. 把 `0.3.0` 写进 `Cargo.toml`（workspace）、`Cargo.lock` 三个 lanlink 包、`README.md`（当前版本与示例包名）、`packaging/macos/Info.plist`（短版本 + `CFBundleVersion` 加 1）。不要手改这些版本字段。
3. 测试 → release 构建一次 → 更新 `dist/LanLink.exe` 和 zip；本地 Windows 同时把桌面 `LanLink.lnk` 指到该固定路径。
4. 提交 `chore(release): v0.3.0`，创建附注 tag `v0.3.0`，推送 `main` 和 tag。
5. 整理这次要上传的同一批 dist 资产：Windows 默认只有 `LanLink.exe` 与 `LanLink-v0.3.0-windows-x64.zip`；如果加了 `--fetch-macos`，会等待本次提交的 `build.yml` macOS job 成功（artifact 就绪即可，不等待同 run 的 Windows job），下载 `lanlink-macos-arm64` artifact，改名为 `dist/LanLink-v0.3.0-macos-arm64.zip` 一起上传；macOS 本机则直接用本地 `.app`。随后创建**草稿** Release，上传资产、写入说明与校验值，最后才设为 published + latest。
6. 打印 Release URL、桌面副本路径、各资产大小和 SHA-256。

常用选项：

- Windows 默认只发布 Windows 产物（快且不依赖 macOS runner）。用户要求附带 macOS 包、且 CI 正常时，加 `--fetch-macos` 等待本次提交的 macOS job 完成并上传 `lanlink-macos-arm64` artifact。
- `--macos-zip PATH`：改用已下载/已构建的 macOS arm64 zip（仍是同一提交的话），不再等待 CI。
- `--ci-timeout SECONDS`：等待 macOS CI 的秒数，默认 1800。
- `--skip-tests`：只限用户明确要求跳过；发版默认必须跑测试。
- `--no-shortcut`：不在本机桌面创建/更新 `LanLink.lnk`（默认本地 Windows 会更新；CI 自动跳过）。
- 不给 `--title` 时标题为 `LanLink v<版本>`；不给 `--notes` 时使用默认路径 `docs/releases/v<版本>.md`。

发布说明模板：

```markdown
一句话概括这个版本。

## 新增
- ...

## 修复
- ...

## 已知限制
- ...
```

## 失败与续跑

- **构建/测试失败**：脚本会把已改写的版本文件恢复到 git 干净状态；修复后重跑同一命令。看最后一段错误和 `git status`。
- **网络/TLS 抖动**：`git fetch/push`、`gh` 都带自动重试。`gh auth status` 报 TLS handshake timeout 通常是暂时网络问题，不是没登录；稍后重跑或先测 `git ls-remote origin`。
- **提交已产生但推送/上传失败**：版本文件与 tag 已在本地。先确认 `git log -1 --oneline` 是 `chore(release): v<版本>` 且 `git status` 干净，然后**重跑同一条 release 命令**。脚本识别 `Cargo.toml` 已是目标版本，会复用本地 tag、补推、复用草稿 Release 并以 `--clobber` 补传缺失资产；不要手工删除 tag 或重建版本提交。
- **macOS CI 排队过久、被取消或下载失败**：Windows 构建和桌面副本已更新、发布提交已推送，Release 尚未创建。先查 `gh run view <id> --json status,conclusion,jobs`；runner 不可用时去掉 `--fetch-macos` 重跑同版本命令即可只发布 Windows 产物（或稍后把 `--macos-zip PATH` 补传），不会生成第二个版本提交。不要反复无谓等待被取消的 job。
- **`dist\LanLink.exe` 被占用**：关闭 LanLink 窗口（必要时确认旧进程 `Get-Process lanlink` 已退出）后重跑；不要杀掉用户正在用的窗口而不说明。
- 任何一步失败都要如实报告卡在哪里、哪些远端状态已改变（是否已 push/tag、是否留下 draft Release）；不要把未完成的发布说成已发布。

## 发布后核对

```powershell
git status -sb
git log -1 --oneline
gh release view v0.4.0 --json isDraft,url,assets,body
Get-FileHash dist\LanLink.exe -Algorithm SHA256
Get-FileHash target\release\lanlink.exe -Algorithm SHA256   # 两者应相同
$s=(New-Object -ComObject WScript.Shell).CreateShortcut("$([Environment]::GetFolderPath('Desktop'))\LanLink.lnk"); $s.TargetPath; $s.WorkingDirectory
```

Release 必须是 `isDraft: false`，资产名与 `dist/` 中脚本生成的产物一致；Windows 资产的 SHA-256 应与脚本输出、Release 说明一致。只读检查或用户问「发了吗」时，用这些命令回答，不要触发构建或发布。
