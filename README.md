# LanLink · 内网互联

两台设备（macOS Apple Silicon + Windows）在同一个局域网里的聊天、文件互传和远程桌面，
也可以和 iPhone 上的 LocalSend App 互传文件。
**纯 Rust**（GPUI Kit / GPUI + tokio），没有 Electron、Node、WebView 或中心服务器；端到端加密，所有数据只在本机之间流动。

> 当前版本 0.4.1，范围就是「两台个人设备、同一局域网」。Windows 上是主要验证平台；
> 本次 GPUI Kit UI 重做只在 Windows 11 上验证；macOS 15+（arm64）的构建待 CI / 真机复验。旧版 eframe 界面曾在 CI 的 `macos-15` runner 上完成编译与打包。

仓库：<https://github.com/zunff/lanlink> ・ Windows 与 macOS（Apple Silicon）构建见 [Releases](https://github.com/zunff/lanlink/releases/latest)。

## 界面预览

界面已用 **GPUI Kit** 重做：更窄的会话侧栏、一屏可读的聊天、图标化操作和更少的说明文字。

浅色 · 松烟墨绿强调色

![浅色聊天界面](docs/screenshots/chat-light.png)

深色 · 松烟墨绿强调色

![深色聊天界面](docs/screenshots/chat-dark.png)

设置（外观 / 通用 / 远程控制 / 网络与权限 / 关于）

![设置 · 外观](docs/screenshots/settings-appearance.png)

![连接设备](docs/screenshots/connect.png)

![新群聊](docs/screenshots/new-group.png)

## 应用图标

![应用图标 16–128 px 在深/浅背景上的预览](docs/icon-sizes.png)

松烟绿底 + 双环印记。每个尺寸都由 `scripts/gen-icon.py` 按矢量几何原生渲染（8× 超采样），不是把一张大图缩小：16 px 标题栏、24/32 px 任务栏、Alt-Tab 和资源管理器里都能看清双环。Windows 的 `.ico`（16–256 px 共 9 个尺寸）已嵌入 exe，macOS 的 `.icns`（16–512 px）随 `.app` 分发。

## 功能

- **文字消息**：私聊和群聊（当前只有两台设备，群聊的成员即这两台；可以建多个群）、送达回执、未读提示；对方离线时消息留在“发送中”，上线后自动重发。
- **文件传输**：发送/接收进度、BLAKE3 完整性校验、自动保存到下载目录、发送/接收完成后可在文件管理器中定位；应用不重启时，连接断开会等待重连并从已收到的字节处续传。
- **远程桌面**：首次请求由对方确认（允许控制 / 仅查看 / 拒绝）；允许后按已配对设备身份记住授权，之后直接接入，不再弹窗，IP 变化也不影响。被控端显示红色横幅并可「立即断开」，Windows 下窗口会保持置顶；断线自动结束会话。远控进行中可点「消息与文件」回到会话收发消息和文件，远控保持连接。控制端按 `Ctrl+V`（macOS 为 `⌘V`）可把本机剪贴板的纯文本输入远端，`Ctrl+Shift+V`（macOS 为 `⌘⇧V`）仍转发给被控端。
- **发现与配对**：UDP 局域网广播自动发现；首次配对需要另一端在弹窗中确认并核对指纹。UDP 广播被防火墙挡住时，可输入对方的 `IP:端口` 手动连接。侧栏「已配对设备」始终列出已配对设备及其地址（在线地址或上次可用地址），离线时可直接重连；聊天顶部也会显示对方 IP。UDP 发现不到不会影响已配对设备聊天、传文件或远控。
- **LocalSend 兼容（实验性）**：实现 LocalSend v2 协议，同一 Wi-Fi 下的 iPhone / iPad / Android 官方 LocalSend App 可以发现本机并互传文件，不需要在手机上安装 LanLink。每次接收都在本机弹窗确认；LocalSend 设备不会成为已配对设备。
- **安全**：Noise XX 握手（X25519 + ChaCha20-Poly1305 + BLAKE2s），配对的公钥固定；未配对设备不能发消息、传文件或请求远控。解除配对会通知另一端。
- **外观**：浅色 / 深色 / 跟随系统；默认跟随系统明暗并在变化时实时切换，也可在「设置 → 外观」或侧栏顶部的图标按钮手动切换。选择即时生效并自动保存。界面使用 GPUI Kit 的组件与主题，保留松烟墨绿强调色；品牌使用内置 Noto Serif SC，正文使用 Noto Sans SC。旧版本设置的 `theme` 字段仍保留在配置文件中，但不再影响界面。
- **关闭到托盘待机（Windows）**：点窗口关闭按钮或 Alt+F4 不再退出，而是隐藏到右下角通知区域继续在后台运行（收消息、文件传输、LocalSend 监听都不中断）；左键单击托盘图标恢复并置前，右键菜单可「打开主窗口 / 退出 LanLink」。本机用户确认类弹窗（配对、远控请求、LocalSend）到来时会自动恢复窗口；远程控制进行中不允许隐藏到托盘。Windows 单实例：已有 LanLink（包括托盘待机中）时再次启动 exe 只会把已有窗口叫回前台后退出，不会多开第二个进程抢占 LocalSend/发现端口。macOS 暂未接入状态栏。
- **macOS 权限引导**：首次启动检测到屏幕录制 / 辅助功能未开启时自动显示权限清单；可一键打开对应的「系统设置 → 隐私与安全性」页面。返回 LanLink 后状态自动刷新，「设置 → 网络与权限」里也始终可以查看状态并再次跳转。

## 快速开始

### 环境

- Windows 10/11 x64：**Rust 1.100+**（rustup，`stable-x86_64-pc-windows-msvc`）+ **Visual Studio Build Tools 的「使用 C++ 的桌面开发」与 Windows SDK**，并确保 **CMake 在 PATH 中**（Build Tools 自带，路径通常是 `...\BuildTools\Common7\IDE\CommonExtensions\Microsoft\CMake\CMake\bin`）。
  只装 Build Tools 即可，不必装 Visual Studio IDE，也不需要 VS Code 来编译。
  GPUI Kit 目前只支持 MSVC 工具链。
  没有管理员权限安装 Build Tools 时的备选：本仓库也验证过 `stable-x86_64-pc-windows-gnu` + WinLibs MinGW-w64 + CMake/Ninja + Windows SDK 的 `fxc.exe` 在 Windows 10 上完成开发构建与启动；需把 MinGW、CMake、Ninja 加入 PATH，并设 `GPUI_FXC_PATH` 指向 `fxc.exe`（`fxc` 可从 Windows SDK layout 的 DirectX MSI 解出）。正式发布仍建议按 MSVC 流程复验。
- macOS 15+（Apple Silicon）：Rust 1.100+（rustup）+ Xcode Command Line Tools（`xcode-select --install`）。GPUI Kit 当前要求 macOS 15 或更高版本。

### 构建与运行

```powershell
# Windows
cargo build --release -p lanlink-app
.\target\release\lanlink.exe
```

不想自己编译的话，从 [Releases](https://github.com/zunff/lanlink/releases/latest) 下载：Windows 用 `LanLink.exe`（或带 README 的 zip），macOS（Apple Silicon）用 `LanLink-v0.4.1-macos-arm64.zip`。macOS 包使用 LanLink 固定的项目自签证书（不是 Apple Developer ID，未公证），首次打开若被 Gatekeeper 拦住请右键「打开」；同一证书签名的后续版本会保留系统隐私授权。

```bash
# macOS：构建并打包成 dist/LanLink.app
bash scripts/package-macos.sh
open dist/LanLink.app
```

### 打包与发布（唯一入口）

日常打包、更新桌面副本和发版都走 [`scripts/release.py`](scripts/release.py)（Python 3.10+，只用标准库），不要再手工复制 exe、改快捷方式或另造包名：

```powershell
# 测试 -> cargo release 构建一次 -> 刷新 dist\LanLink.exe + dist\README.md -> 生成版本化 zip -> 更新桌面 LanLink.lnk
python scripts/release.py build

# 正式发布：自动更新版本号与发布说明引用 -> 同上构建/打包 -> chore(release) 提交 + tag -> push -> GitHub Release
python scripts/release.py release 0.4.0 --fetch-macos --title "LanLink v0.4.0 — 权限引导、远控免重复确认与设备地址" --notes docs/releases/v0.4.0.md
```

- `dist/LanLink.exe` 是桌面快捷方式唯一的稳定相对路径（`dist` 被忽略、不进 Git，但每次构建都会原子替换且不改变路径）；`dist/LanLink-v<版本>-windows-x64.zip`、`dist/LanLink-v<版本>-macos-arm64.zip` 是版本化产物。Release 原样上传同一批文件并附带 SHA-256。
- 本地 Windows 执行 `build` 或 `release` 时，脚本会把当前用户桌面 `LanLink.lnk` 更新为指向 `dist/LanLink.exe`（工作目录为 `dist`）；CI 上没有桌面，自动跳过。不希望改快捷方式时加 `--no-shortcut`；`--dist-dir PATH` 的试跑不会改桌面快捷方式。
- 发版前需要干净的 `main`、已登录的 `gh`、已提交的 `docs/releases/v<版本>.md`，并先关闭正在运行的 LanLink（Windows 会锁住 `dist/LanLink.exe`）。版本号由脚本统一写入 `Cargo.toml`、`Cargo.lock`、`README.md` 和 `packaging/macos/Info.plist`。
- Windows 上默认只发布本次构建的 Windows 产物；需要一起上传 macOS 包时加 `--fetch-macos`（等待本次提交的 macOS CI job 成功并自动下载 `lanlink-macos-arm64` artifact，不必等同一 run 的 Windows job 结束），或用 `--macos-zip PATH` 使用已有包。CI 不可用/排队过久时不要加 `--fetch-macos`。`--skip-tests` 仅限明确需要时；网络失败等情况可直接重跑同一命令续传。
- 仓库内的 DSH skill [`.dsh/skills/lanlink-release/SKILL.md`](.dsh/skills/lanlink-release/SKILL.md) 记录了完整流程、失败续跑与发布后核对，agent 发版会按它执行。
- macOS 发布必须使用固定证书签名：CI 从仓库 Secrets 的 `MACOS_SIGNING_P12`（PKCS#12 的 base64）和 `MACOS_SIGNING_P12_PASSWORD` 导入临时 keychain，再由发布脚本用 `LANLINK_MACOS_SIGN_IDENTITY=LanLink Release Signing` 签名并校验 designated requirement 包含证书而不是 `cdhash`。公钥证书在 [`packaging/macos/lanlink-release-signing.pem`](packaging/macos/lanlink-release-signing.pem)。`main` 或手动触发的 CI 缺少该 secret 会直接失败，避免把 ad-hoc 包当正式包发布；本地 macOS 未设置该环境变量时仍可 ad-hoc 构建（仅供开发，升级后会失去授权）。

第一次启动 Windows 会弹出防火墙询问：请允许 **专用网络**。若当时点了取消或收不到连接，可在管理员 PowerShell 执行：

```powershell
pwsh -ExecutionPolicy Bypass -File scripts\allow-firewall.ps1
```

（规则名 `LanLink (Private)`，只对指定 `lanlink.exe` 的专用网络入站放行；卸载：`Remove-NetFirewallRule -DisplayName 'LanLink (Private)'`。）
CI（`.github/workflows/build.yml`）在 `windows-latest` 和 `macos-15`（arm64）上调用同一个 `scripts/release.py build`，运行测试、构建并上传版本化 zip 作为 artifact；Windows 发布时加 `--fetch-macos` 会让脚本下载本次提交的 macOS artifact 并上传到 GitHub Release。

### 第一次配对

1. 让两台设备连到同一个局域网（同一个 Wi-Fi / 路由器；访客网络或“AP 隔离”会挡住设备互通）。
2. 两台都启动 LanLink。左侧「附近设备」会列出通过 UDP 发现到的未配对设备；在设备旁点「配对」。已经配对过的设备始终显示在上方「已配对设备」里，不依赖 UDP 发现。
3. 另一台设备会弹出「配对请求」，核对两边显示的设备指纹后选择「允许配对」。
4. 配对后两台自动上线；聊天、发文件、远控都从会话里发起。

UDP 广播不通时：点侧栏「附近设备」右侧的链接按钮，输入对方的地址，例如 `192.168.1.23:47821`（端口以对方界面显示为准；端口被占用时可能回退到临时端口）。本机地址在侧栏底部和「设置 → 网络与权限」中；已配对设备的地址显示在侧栏「已配对设备」以及私聊顶部。

### LocalSend 兼容（实验性）

这一层是通过公开的 [LocalSend v2 协议](https://github.com/localsend/protocol) 实现的，不与 LanLink 自己的协议混用。手机端安装官方 [LocalSend（App Store）](https://apps.apple.com/cn/app/localsend/id1661733229) 即可。

- **默认开启**；可在「设置 → 通用 → LocalSend 兼容」关闭。**开关、设备名称、下载目录的变更在重启 LanLink 后生效**。
- **iPhone → 电脑**：在同一个 Wi-Fi 下打开 LocalSend，在附近设备里选本机（显示为 LanLink 的设备名称）→ 选择文件发送 → 本机弹出「LocalSend 文件请求」→ 确认接收。文件保存到 LanLink 的下载目录。
- **电脑 → iPhone**：左侧「LocalSend 设备」里点「发文件」→ 选择文件 → 在 iPhone 的 LocalSend 中确认接收。
- 每次请求都要在本机确认，没有自动接受；收到文字消息时会以提示条显示。文件发送/接收期间请保持 iPhone 的 LocalSend 打开。
- 网络：HTTPS（自签证书 + 证书指纹固定）TCP `53317`；UDP 组播 `224.0.0.167:53317` 用于发现。TLS 身份保存在数据目录的 `localsend-cert.pem` / `localsend-key.pem`，删除后会生成新的设备指纹。
- 如果电脑上同时运行了 LocalSend 桌面版，两者会争用 `53317` 端口；退出其中一个即可。手机和电脑必须在同一局域网，且路由器未开启 AP 隔离。
- LocalSend 是**未配对设备**：不会写入已配对设备列表，不能打开 LanLink 会话、不能聊 LanLink 消息，也不能请求远程控制；它只能经本机用户确认后收发文件（以及发送文字消息）。
- 当前未实现：PIN 配对、LocalSend 收藏设备/自动接受、反向下载链接、自定义端口。设置只在启动时读取。

### 外观与明暗

首次启动使用「跟随系统」：跟随 Windows / macOS 的深浅色，系统切换时界面实时变化。也可以直接选「跟随系统 / 浅色 / 深色」；侧栏顶部的太阳/月亮按钮按「跟随系统 → 浅色 → 深色」循环。
选择会立即生效并写入 `settings.json` 的 `appearance` 字段，重启后保持。截图中的松烟墨绿强调色来自 GPUI Kit 主题上的一次自定义（`crates/app/src/theme.rs`）；不再提供旧版的 4 套自定义主题，旧配置里的 `theme` 字段只会被忽略。

### 远程控制

在私聊顶部点「远程控制」→ 对方首次收到请求后选择「允许控制」或「仅查看」→ 被控端窗口会出现红色提示条（Windows 下同时置顶）；控制器可以看画面、移动鼠标、点击、滚轮和键盘输入，点击画面捕获键盘，`Esc` 释放键盘，「结束远控」随时退出。

允许后，LanLink 会按**已配对设备身份**（设备 ID 与固定公钥，不是 IP）记住这次远控权限。同一设备之后发起请求会直接以已记住的权限接入，不再弹出确认框，即使它的 IP 地址变了也有效。授权可在「设置 → 远程控制 → 已记住的远控权限」里改为「仅查看」/「允许控制」或「撤销」；撤销或被控端解绑都会让它失效。若 macOS 所需权限当前未开启，不会自动接入，而是回到请求确认框并提示修复权限。

远控过程中点顶部「消息与文件」即可回到会话，能正常发送文字和文件；调用顶部细条「返回远控」恢复画面，会话不会中断。远控期间如果只是切到聊天窗口，不会把聊天输入发送到远端。`结束远控` 仍是显式结束会话的入口。

权限说明：

- **Windows**：普通权限的 LanLink 可以控制普通窗口，但控制不了“以管理员身份运行”的窗口——请右键 **以管理员身份运行** LanLink。UAC 安全桌面和锁屏界面无论如何都无法用这种方式控制（需要额外的系统服务，本版本不做）。
- **macOS**：被控端需要「屏幕录制」权限；控制端/被控端注入输入需要「辅助功能」权限；macOS 15 及以上还需要允许 LanLink 访问「本地网络」，否则局域网发现或连接可能被系统拦截。首次启动的权限引导和「设置 → 网络与权限」会逐项显示已开启 / 未生效 / 需确认（本地网络由系统设置管理，应用无法自动读取开关），点击「打开设置」直接跳到屏幕录制或辅助功能的「系统设置 → 隐私与安全性」页面，本地网络会打开隐私列表供你切换，返回后自动刷新状态。首次开启「屏幕录制」后需退出并重新打开 LanLink。
- **升级后权限显示「未生效」**：TCC 权限与代码签名绑定。v0.4.0 及更早版本的 macOS 包使用 ad-hoc 签名，requirement 是每次构建都会变的 cdhash；升级后系统设置里的旧开关仍可能显示开启，但新版本无法匹配旧授权。此时在启动权限引导或「设置 → 网络与权限」中点「重新授权…」，确认后 LanLink 只清除自己的屏幕录制与辅助功能授权并重新申请；按提示重新开启两项权限，屏幕录制开启后再完全退出并重新打开 LanLink。也可以在终端执行 `tccutil reset ScreenCapture com.lanlink.desktop` 和 `tccutil reset Accessibility com.lanlink.desktop` 后重新打开应用。从 v0.4.1 起 macOS 发布包改用固定证书签名，完成这一次重新授权后，后续升级不需要重复开启。

## 数据与日志

- 数据目录：Windows `%APPDATA%\LanLink`；macOS `~/Library/Application Support/LanLink`。
  可用环境变量 `LANLINK_DATA_DIR` 指到别处（也方便本机双实例测试）。
- 文件：`identity.json`（设备私钥，**不要外传**）、`settings.json`、`peers.json`（已配对设备公钥、最后可用地址、按设备记住的远控权限）、`state.json`（会话与消息历史）。均为本机明文 JSON，请依赖系统账户权限保护；消息历史没有额外加密。
- LocalSend 兼容的 TLS 身份：`localsend-cert.pem` / `localsend-key.pem`（在同一个数据目录；私钥不要外传）。
- 默认接收目录：`<下载>/LanLink`（可在设置里改）。接收中的文件是 `.part`，校验通过后改名为正式文件。
- 开发时可一次启动两个隔离的本机实例：

```powershell
cargo build -p lanlink-app
.\scripts\dev-two-instances.ps1 -Reset
```

  两个实例分别用端口 47821 / 47831、独立数据目录；在任一窗口手动连接 `127.0.0.1:47821` 即可互相配对。同机只有一个实例能占用 UDP 发现端口，所以另一个会提示自动发现不可用，这是预期现象。

## 网络与安全模型

- 端口：TCP `47821`（被占用时回退临时端口；实际端口通过 UDP 广播通告并在界面显示）；UDP `47822` 用于存在广播。启用 LocalSend 兼容时还会监听 TCP `53317`，并加入 UDP 组播 `224.0.0.167:53317`。
- 握手：Noise XX（`Noise_XX_25519_ChaChaPoly_BLAKE2s`）。每条 TCP 连接先握手，再核对 Hello 里的设备 ID 与握手公钥派生出的 ID。Hello（协议 v2）同时携带发送方的 TCP 监听端口，因此收到对方拨入的连接后保存的是可再次拨号的地址，而不是临时源端口。设备 ID = 静态公钥的 BLAKE3 前 8 字节（16 位小写十六进制）。**v2 与 v0.3.0 的协议 v1 不兼容，两台设备需要安装同一版新构建。**
- 配对：未知设备发起连接后发送 `PairRequest`，本机必须由用户确认才会把它的公钥写入信任表（`peers.json`）。已配对设备重连自动通过。解除配对发送 `Unpair` 通知，另一端同时移除信任，避免互相反复重拨。
- 传输：握手后的每个分片都用 Noise transport 加密并认证；较大的逻辑消息（视频帧、文件块封装）在传输层分片重组。可靠消息每条连接有 64 项背压队列；视频帧走「最新一帧」槽位，网络慢时丢旧帧而不是累积延迟。
- 远控：`RemoteRequest` 首次到达时由本机用户同意；允许后按已配对设备 ID/公钥在 `peers.json` 记住同一权限，后续请求自动接入（可随时在设置里改权限或撤销）。记住的授权只匹配该配对设备，不包含 IP，所以设备换地址不会失效；macOS 必需权限关闭时会重新弹窗。`ViewOnly` 会话会忽略 `Input`；`session_id` 不匹配的帧/输入被忽略；连接断开即结束并清理会话。控制端只接受当前会话的帧。
- 信任边界：这套设计防的是局域网上的被动窃听、未配对设备和误连；**不防已经配对且被允许的设备**（它本来就能看你的屏幕、发文件）；不防本机账户被攻破后读取明文历史和私钥；没有针对 DoS 的加固。不要在路由器上把端口映射到公网。UDP 广播会向局域网暴露设备名、设备 ID、TCP 端口，但不含消息内容。
- LocalSend 兼容的信任模型不同：它是局域网内自签 HTTPS，按证书指纹固定；对端是未配对设备，每次 `prepare-upload` 都必须由本机用户确认。LocalSend 设备不能进入 LanLink 的 Noise/配对信任表，也不能使用聊天或远程控制。没有开放 LocalSend 的自动接受或 PIN 功能。

## 已知限制 / 尚未实现

- 仅支持同一个局域网；没有 NAT 穿透、中继或公网模式（以后可以接 Tailscale 之类）。
- 范围是两台设备。协议里的 `Conversation`/群成员结构为更多设备预留了空间，但多设备群聊的同步/中继还没做。
- 远控只采集和操作**主显示器**；没有声音、剪贴板同步、文件拖放传输、远程光标绘制（控制端用本机光标）、多显示器选择。
- 视频是 JPEG 帧（目标 10 fps、质量 75、最大宽度 1600），不是硬件 H.264；本次 Windows 测试机走 GDI 抓屏，1600×900 实测约 4–5 fps，可在设置里调低「最大宽度」/帧率来提速。高帧率/低带宽场景可以后续换成 VideoToolbox / Media Foundation。
- 文件续传只在两端应用都不重启的情况下有效；重启后旧的文件消息会显示为传输记录失效，需要重新发送。
- Windows 上控制管理员窗口需要 LanLink 自身以管理员运行；UAC 安全桌面/锁屏不可控。macOS 上 `Insert` 键没有对应映射。
- 剪贴板图片、消息撤回/编辑、已读回执、系统通知、自动更新、Apple Developer ID 签名与公证等未做（macOS 目前使用固定的项目自签证书）。
- LocalSend 兼容使用默认 TCP/UDP `53317`（不支持自定义端口），暂不支持 PIN、收藏设备自动接收、反向下载链接；设备名、开关与下载目录修改后要重启才生效。它只解决文件互传，不能和 iPhone 聊天或远程控制。
- macOS 的屏幕采集与输入路径用同一套 `xcap` / `enigo` 跨平台库实现，已在 Windows 机器上交叉 `cargo check --target aarch64-apple-darwin`，并在 GitHub Actions 的 `macos-15` arm64 runner 上完成 release 构建与 `.app` 打包；但尚未在 M1 真机实际跑完整流程；遇到问题请先确认屏幕录制/辅助功能授权。
- 本次 GPUI Kit UI 重做只在 Windows 11 x64 上验证；macOS 15+（arm64）的构建与运行尚未复验。
- GPUI 版远控目前转发鼠标、滚轮、物理键盘和字符输入，并桥接纯文本剪贴板（单次最多 256 KB）；系统输入法组合输入以及图片、文件剪贴板尚未支持。

## 工程结构

```
crates/core/        lanlink-core：设备身份、Noise 传输、TCP/UDP 节点、配对、消息/文件/远控协议、JSON 状态
  src/protocol.rs   线上消息与共享类型（WireMessage 等）
  src/transport.rs  Noise XX 握手 + 分片加密帧
  src/node.rs       TCP 监听、UDP 广播、配对、连接仲裁/自动重连、事件
  src/localsend.rs  LocalSend v2 兼容层（HTTPS/发现/文件收发，独立于 Noise）
  src/store.rs      identity/settings/peers/state JSON 原子写入
  tests/node_flow.rs 两个真实 TCP 节点的集成测试
  tests/localsend_flow.rs LocalSend 兼容层的回环 HTTPS 收发集成测试
crates/platform/    lanlink-platform：xcap 抓主屏并编码 JPEG、enigo 注入鼠标键盘、权限与文件管理器辅助
crates/app/         lanlink-app：GPUI Kit 桌面界面与业务控制器（聊天、文件传输状态机、远控窗口）
  src/main.rs        gpui-kit 启动与窗口选项
  src/theme.rs       字体注册、明暗模式与松烟墨绿强调色
  src/ui/mod.rs      新界面：侧栏、会话、消息、设置 / 弹窗、远控视图
  src/native.rs      Windows 辅助（远控置顶、原生标题栏明暗同步）
  src/transfer.rs    文件传输状态机
  src/remote.rs      远控状态机
  src/localsend_ui.rs LocalSend 状态与事件泵
docs/research/      部分为旧 egui 版本的 API 调研记录（以当前源码为准）
scripts/            release.py（唯一打包/发布入口）、Windows 防火墙规则、双实例开发脚本
.dsh/skills/        项目级 DSH skill，lanlink-release 记录打包与发版流程
packaging/macos/    Info.plist
```

## 开发与测试

```powershell
cargo test -p lanlink-core        # 协议、持久化、Noise 传输、双节点配对/聊天/自动重连
cargo test -p lanlink-core --test localsend_flow -- --test-threads=1  # LocalSend 兼容闭环
cargo test -p lanlink-platform    # 纯函数测试（尺寸换算、按键映射等）
cargo test -p lanlink-app         # 应用层：文件名清洗、键鼠映射等工具函数
cargo check -p lanlink-app
cargo build --release -p lanlink-app
```

细节见 [docs/research/api-notes.md](docs/research/api-notes.md)（当前版本 crate 的真实 API，含踩坑）。
核心测试不依赖屏幕，使用回环 TCP（随机端口，禁用 UDP 发现）；`localsend_flow` 使用回环 HTTPS，
并会临时占用 LocalSend 的 UDP 发现端口 `53317`（建议加 `--test-threads=1` 运行）。

### 本机验证记录（Windows 11 x64，2026-12-23，GPUI Kit UI 重做）

- `cargo check -p lanlink-app`、`cargo test -p lanlink-app`（7 个测试通过）、`cargo build --release -p lanlink-app` 通过；本机为 Rust 1.100.1 + MSVC + GPUI Kit 1.1.0。本机 MSVC 的 `cl.exe` 在编译 `ring` 的调试记录时报 D8050，开发构建时用 `CARGO_PROFILE_DEV_DEBUG=0` 绕开。
- 用合成 profile 启动真实窗口并截图核对：浅色 / 深色聊天页、设置的五个标签页、连接设备、新群聊；聊天消息覆盖日期分隔、文本气泡、过期文件卡、发送状态和未读徽标。截图见 `docs/screenshots/`。
- 本次没有自动化点击测试；带新 UI 的双实例配对、真实文件传输、远控画面与输入、LocalSend 流程仍需要在 Windows 和 macOS 15+ 上真机验收。
- 旧版 eframe 界面下完成的详细验证（Windows 双实例、LocalSend 回环、远控授权等）见 v0.2.0 的提交历史；本次重做没有复跑其中的 macOS 交叉检查。

### 托盘待机验证记录（Windows 11 x64，2026-12-24）

- 使用隔离的 `LANLINK_DATA_DIR` 以普通完整性级别启动真实窗口：`Shell_NotifyIconGetRect` 确认图标已注册在右下角通知区域；点击关闭后进程存活、主窗口隐藏且未销毁，随后左键托盘回调能恢复原窗口尺寸并置前；托盘「退出」命令让进程正常退出；缩到托盘后再次启动 exe，第二个进程自动退出并把第一个实例叫回前台，本机始终只有一个 LanLink 进程。`cargo check`、`scripts/release.py build`（含 core/app 测试）通过。
- 右键弹出菜单的鼠标人工点选未自动化覆盖；其命令通道与左键/退出共用同一套轮询和退出路径。

### 文件选择框闪退、重连提示与侧栏样式修复记录（Windows 11 x64，2026-12-24）

- 根因：侧栏「发送」在 GPUI 点击回调仍持有 `App` 可变借用时直接调用同步 `rfd::FileDialog`。Windows 原生对话框在调用线程内泵消息，重入 GPUI 后触发 `RefCell already borrowed` panic。聊天附件、设置里的下载目录选择同样有此隐患。
- 修复：所有原生文件/文件夹选择改走 `rfd::AsyncFileDialog`（`util::pick_files` / `util::pick_folder`），由独立线程运行 Windows 对话框，选中的路径回到 GPUI 前台更新后才修改状态。保留无对话框的自动化环境变量钩子。
- 真机窗口验证（隔离 profile、普通完整性 debug 构建）：点击「发送」打开真实 `#32770` 原生文件框（标题「选择要发送给 LocalSend 设备的文件」），主进程保持存活；关闭对话框取消后主进程仍存活且响应正常；用确定性文件钩子再次点击，LocalSend 提交路径正常执行并显示结果提示，无 panic、无新增 stderr。该验证使用合成发现公告，不代表已完成真实 iPhone 的端到端文件落盘验收。
- 重连提示：已配对设备的旧地址在 Noise 握手后、激活前断开时，节点原先每 4 秒后台自动重拨都会发出 `PairingRejected`，界面反复弹出「配对未完成」。现在仅对非已配对设备的失败发出该事件；已配对设备的后台重连断开只记 debug 日志。新增双节点回归测试（真实 Noise 握手后 EOF）确认不再发出 `PairingRejected`。
- 左侧栏样式：LocalSend 状态点右对齐，设备行改为 28px 图标底块 + 中等字重名称 + `outline` 发送按钮，并补齐设备行悬停底色，与「附近设备」行的头像/配对按钮对齐。
- `scripts/release.py build`：core 13 个单元测试 + `localsend_flow` 4 个 + `node_flow` 4 个、app 7 个测试全部通过。

### 四项体验修复验证记录（Windows 10 x64，2026-12-25）

- 构建环境：Rust/Cargo 1.101.0、Cargo 依赖缓存、WinLibs MinGW-w64 GCC 16.2.0、CMake 4.5.2、Ninja 1.13.2 和 Windows SDK 10.0.28000.0 的 `fxc.exe` 均装在 D 盘；用 `stable-x86_64-pc-windows-gnu` 完成 debug 构建并启动真实窗口，进程响应正常、窗口标题正确，监听 TCP `47821` 和 LocalSend `53317`。`GPUI_FXC_PATH` 指向 D 盘的 `fxc.exe`。
- `python scripts/release.py build` 实测通过：release 构建耗时约 8 分钟，原子刷新 `dist/LanLink.exe` 和版本化 zip，并把桌面 `LanLink.lnk` 更新为 `TargetPath = dist/LanLink.exe`、`WorkingDirectory = dist`。`dist/LanLink.exe` 与 `target/release/lanlink.exe` 的 SHA-256 一致；直接从该稳定路径启动的 release exe 响应正常、监听 `47821` 与 `53317`、stderr 为空。`--fetch-macos` 只等待本次提交的 macOS CI job 成功，不等待同 run 的 Windows job。
- `cargo test --workspace -- --test-threads=1`：65 个测试全部通过（app 11、core 单元 15、`localsend_flow` 4、`node_flow` 4、platform 31）。
- 新增回归覆盖：双节点入站/出站连接都从 `Hello` 学到真实监听端口（不再保存临时源端口）；已记住的远控授权经 `peers.json` 重启保留，并在同一设备地址变化后仍有效；旧版 `peers.json` 缺省继续每次确认；macOS 缺少屏幕录制 / 辅助功能时禁止自动接入；权限状态、系统设置深链、剪贴板纯文本输入校验。
- 隔离 profile 启动真实窗口，并用 debug 专用 `LANLINK_ALLOW_MULTI=1` 同时启动两个本地实例：两个窗口均保持响应（`scripts/dev-two-instances.ps1` 已同步该开关）。
- 尚未真机验证：当前主机为 Windows 10，macOS 权限清单与打开系统设置、Windows + macOS 真机上的「第二次远控自动接受」「远控中发消息 / 传文件」点击链路仍需在两端复验；发版前不要只依赖这些单元/节点测试。

### LocalSend 兼容验证记录（Windows 11 x64，2026-12-22，UI 重做前）

- 当时（旧 egui 界面）：`cargo test -p lanlink-core -- --test-threads=1`：13 个单元测试 + 4 个 `localsend_flow` 集成测试 + 3 个双节点测试全部通过；`cargo test -p lanlink-app`：17 个测试通过；`cargo check -p lanlink-core -p lanlink-app` 无错误。GPUI 重做后 app 测试变为 7 个工具函数测试（见上）。
- `localsend_flow` 用真实的本机 HTTPS 监听跑了完整闭环：收到 `prepare-upload` 后先发出待确认请求（不会自动保存），确认后才写入接收目录，校验 SHA-256 后的文件内容一致；反向由 LanLink 发起时固定对端自签证书指纹，`SendStarted`/`SendProgress`/`SendDone` 事件齐全，接收端保存的字节与源文件一致。
- 文字消息：接受一条 preview 携带正文的 LocalSend offer 后触发 `TextReceived`，不会生成 `.txt` 文件。
- 用隔离的 `LANLINK_DATA_DIR` 启动 `lanlink.exe`：确认进程监听 TCP `53317` 与 UDP `53317`，数据目录生成 `localsend-cert.pem` / `localsend-key.pem`。
- 尚未在真实 iPhone（官方 LocalSend App）与真实 macOS 设备上完成收发验证；上面的“对端”是与桥接层相同的 `localsend-rs` 协议实现（回环，不是官方 Flutter App）。LocalSend 弹窗与侧栏区块也还没有在真实桌面完成点击验收（已通过编译与核心状态测试）。
- 新增 `localsend-rs` 后，本机从 Windows 交叉 `cargo check --target aarch64-apple-darwin` 因缺少 macOS C 工具链（`ring` 的构建脚本找不到 `cc`）未能复核；macOS 原生构建仍需由 macOS CI/真机确认。

## 许可

MIT（见 `LICENSE`）。内置 Noto Sans SC / Noto Serif SC 字体按其 OFL 许可（见 `crates/app/assets/fonts/OFL.txt` 与 `OFL-NotoSerif.txt`）。LocalSend 兼容层使用 MIT 许可的 [localsend-rs](https://github.com/CrossCopy/localsend-rs)。
