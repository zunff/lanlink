# LanLink · 内网互联

两台设备（macOS Apple Silicon + Windows）在同一个局域网里的聊天、文件互传和远程桌面。
**纯 Rust**（egui / eframe + tokio），没有 Electron、Node、WebView 或中心服务器；端到端加密，所有数据只在本机之间流动。

> 当前版本 0.1.1，范围就是「两台个人设备、同一局域网」。Windows 上是主要验证平台；
> macOS（arm64）已在 CI 的 `macos-15` runner 上编译并打包成功；尚未在 M1 真机运行验证，第一次在真机运行如遇问题请带日志反馈。

仓库：<https://github.com/zunff/lanlink> ・ Windows 与 macOS（Apple Silicon）构建见 [Releases](https://github.com/zunff/lanlink/releases/latest)。

## 界面预览

浅色 · 松烟（欢迎页与聊天）

![浅色松烟 · 欢迎页](docs/screenshots/welcome-light.png)

![浅色松烟 · 聊天与文件传输](docs/screenshots/chat-light.png)

深色 · 松烟

![深色松烟 · 聊天与文件传输](docs/screenshots/chat-dark.png)

设置 → 外观：跟随系统 / 浅色 / 深色，以及 4 套主题

![设置 · 外观](docs/screenshots/settings-appearance.png)

![深色 · 松烟外观设置](docs/screenshots/theme-pine-dark.png)

![远程控制请求授权](docs/screenshots/remote-request.png)

更多截图见 [docs/screenshots](docs/screenshots)：[海盐深色](docs/screenshots/theme-tide-dark.png)、[陶土浅色](docs/screenshots/theme-clay-light.png)、[石墨浅色](docs/screenshots/theme-graphite-light.png)、[配对请求](docs/screenshots/pairing-request.png)、[等待对方确认](docs/screenshots/pairing-waiting-light.png)。

## 应用图标

![应用图标 16–128 px 在深/浅背景上的预览](docs/icon-sizes.png)

松烟绿底 + 双环印记。每个尺寸都由 `scripts/gen-icon.py` 按矢量几何原生渲染（8× 超采样），不是把一张大图缩小：16 px 标题栏、24/32 px 任务栏、Alt-Tab 和资源管理器里都能看清双环。Windows 的 `.ico`（16–256 px 共 9 个尺寸）已嵌入 exe，macOS 的 `.icns`（16–512 px）随 `.app` 分发；运行时窗口图标使用 256 px 母版。

## 功能

- **文字消息**：私聊和群聊（当前只有两台设备，群聊的成员即这两台；可以建多个群）、送达回执、未读提示；对方离线时消息留在“发送中”，上线后自动重发。
- **文件传输**：发送/接收进度、BLAKE3 完整性校验、自动保存到下载目录、发送/接收完成后可在文件管理器中定位；应用不重启时，连接断开会等待重连并从已收到的字节处续传。
- **远程桌面**：对方逐次确认（允许控制 / 仅查看 / 拒绝）；被控端显示置顶的红色横幅并可「立即断开」；断线自动结束会话。
- **发现与配对**：UDP 局域网广播自动发现；首次配对需要另一端在弹窗中确认并核对指纹。UDP 广播被防火墙挡住时，可输入对方的 `IP:端口` 手动连接。
- **安全**：Noise XX 握手（X25519 + ChaCha20-Poly1305 + BLAKE2s），配对的公钥固定；未配对设备不能发消息、传文件或请求远控。解除配对会通知另一端。
- **外观与主题**：4 套主题（**松烟 / 海盐 / 陶土 / 石墨**）× 浅色/深色；默认 **跟随主机明暗** 并在 Windows/macOS 主题变化时实时切换，也可在「设置 → 外观」或侧栏右下角的快捷按钮固定为浅色/深色。选择即时生效并自动保存。品牌与标题使用内置 Noto Serif SC，桌面端采用克制的编辑式排版、细线图标与安静中性色。

## 快速开始

### 环境

- Windows 10/11 x64：Rust（rustup，stable）+ **Visual Studio Build Tools 的 C++ 生成工具与 Windows SDK**。
  只装 Build Tools 即可，不必装 Visual Studio IDE，也不需要 VS Code 来编译。
  （如果不想装 MSVC 工具链，也可以用 `stable-x86_64-pc-windows-gnu` + MinGW，但标准方案是 MSVC。）
- macOS 12.3+（Apple Silicon）：Rust（rustup）+ Xcode Command Line Tools（`xcode-select --install`）。

### 构建与运行

```powershell
# Windows
cargo build --release -p lanlink-app
.\target\release\lanlink.exe
```

不想自己编译的话，从 [Releases](https://github.com/zunff/lanlink/releases/latest) 下载：Windows 用 `LanLink.exe`（或带 README 的 zip），macOS（Apple Silicon）用 `LanLink-v0.1.1-macos-arm64.zip`。macOS 包是 ad-hoc 签名的 `.app`，首次打开若被 Gatekeeper 拦住请右键「打开」。

```bash
# macOS：构建并打包成 dist/LanLink.app
bash scripts/package-macos.sh
open dist/LanLink.app
```

第一次启动 Windows 会弹出防火墙询问：请允许 **专用网络**。若当时点了取消或收不到连接，可在管理员 PowerShell 执行：

```powershell
pwsh -ExecutionPolicy Bypass -File scripts\allow-firewall.ps1
```

（规则名 `LanLink (Private)`，只对指定 `lanlink.exe` 的专用网络入站放行；卸载：`Remove-NetFirewallRule -DisplayName 'LanLink (Private)'`。）
CI（`.github/workflows/build.yml`）会在 `windows-latest` 和 `macos-15`（arm64）上运行核心测试、构建并上传产物；双平台构建均已通过。

### 第一次配对

1. 让两台设备连到同一个局域网（同一个 Wi-Fi / 路由器；访客网络或“AP 隔离”会挡住设备互通）。
2. 两台都启动 LanLink。左侧「发现设备」会列出同一局域网里的设备；在未配对设备旁点「配对」。
3. 另一台设备会弹出「配对请求」，核对两边显示的设备指纹后选择「允许配对」。
4. 配对后两台自动上线；聊天、发文件、远控都从会话里发起。

UDP 广播不通时：在侧栏「手动连接」里输入对方的地址，例如 `192.168.1.23:47821`（端口以对方界面显示为准；端口被占用时可能回退到临时端口）。对方的地址也显示在侧栏/设置里。

### 主题与明暗

首次启动默认主题「松烟」、明暗模式「跟随系统」：跟随 Windows/macOS 的深浅色，系统切换时界面实时变化。
打开「设置 → 外观」可以在四种主题间切换，每套主题都有完整的浅色与深色两套配色；也可以直接选「跟随系统 / 浅色 / 深色」。侧栏右下角的太阳/月亮/自动小按钮会按「跟随系统 → 浅色 → 深色」循环，快速预览。
主题与明暗选择会立即应用到整个窗口并写入 `settings.json`（`theme`、`appearance` 字段），重启后保持。未知主题 ID 会回退到「松烟」，旧版本配置文件不需要手动迁移。

主题一览：

| 主题 | 气质 | 浅色 | 深色 |
|---|---|---|---|
| 松烟 `pine`（默认） | 墨绿 · 暖纸 | 暖纸底 + 墨绿点缀 | 墨绿黑底 + 灰绿点缀 |
| 海盐 `tide` | 钢青 · 瓷白 | 冷瓷白 + 钢青 | 冷石墨蓝 + 灰蓝 |
| 陶土 `clay` | 赭棕 · 奶油 | 奶油沙色 + 赭陶棕 | 暖棕黑 + 陶土橙 |
| 石墨 `graphite` | 墨黑 · 素灰 | 素白 + 墨黑 | 近黑 + 暖白 |

### 远程控制

在私聊顶部点「远程控制」→ 对方收到请求后选择「允许控制」或「仅查看」→ 被控端窗口会置顶并出现红色提示条；控制器可以看画面、移动鼠标、点击、滚轮和键盘输入，点击画面捕获键盘，`Esc` 释放键盘，「结束远控」随时退出。
每次请求都要对方重新同意，没有“永久允许”。

权限说明：

- **Windows**：普通权限的 LanLink 可以控制普通窗口，但控制不了“以管理员身份运行”的窗口——请右键 **以管理员身份运行** LanLink。UAC 安全桌面和锁屏界面无论如何都无法用这种方式控制（需要额外的系统服务，本版本不做）。
- **macOS**：被控端需要「屏幕录制」权限；控制端/被控端注入输入需要「辅助功能」权限。授权后通常要重启 LanLink（系统会提示）。系统设置 → 隐私与安全性 → 屏幕录制 / 辅助功能 中勾选 LanLink（或从终端运行时勾选终端）。macOS 15 及以上还需要允许 LanLink 访问「本地网络」（系统设置 → 隐私与安全性 → 本地网络），否则局域网连接可能被系统拦截。TCC 权限与代码签名绑定：每次重新构建的 ad-hoc 签名可能变化，可能导致需要重新授权；日常使用建议用固定证书签名。

## 数据与日志

- 数据目录：Windows `%APPDATA%\LanLink`；macOS `~/Library/Application Support/LanLink`。
  可用环境变量 `LANLINK_DATA_DIR` 指到别处（也方便本机双实例测试）。
- 文件：`identity.json`（设备私钥，**不要外传**）、`settings.json`、`peers.json`（已配对设备公钥/地址）、`state.json`（会话与消息历史）。均为本机明文 JSON，请依赖系统账户权限保护；消息历史没有额外加密。
- 默认接收目录：`<下载>/LanLink`（可在设置里改）。接收中的文件是 `.part`，校验通过后改名为正式文件。
- 开发时可一次启动两个隔离的本机实例：

```powershell
cargo build -p lanlink-app
.\scripts\dev-two-instances.ps1 -Reset
```

  两个实例分别用端口 47821 / 47831、独立数据目录；在任一窗口手动连接 `127.0.0.1:47821` 即可互相配对。同机只有一个实例能占用 UDP 发现端口，所以另一个会提示自动发现不可用，这是预期现象。

## 网络与安全模型

- 端口：TCP `47821`（被占用时回退临时端口；实际端口通过 UDP 广播通告并在界面显示）；UDP `47822` 用于存在广播。
- 握手：Noise XX（`Noise_XX_25519_ChaChaPoly_BLAKE2s`）。每条 TCP 连接先握手，再核对 Hello 里的设备 ID 与握手公钥派生出的 ID。设备 ID = 静态公钥的 BLAKE3 前 8 字节（16 位小写十六进制）。
- 配对：未知设备发起连接后发送 `PairRequest`，本机必须由用户确认才会把它的公钥写入信任表（`peers.json`）。已配对设备重连自动通过。解除配对发送 `Unpair` 通知，另一端同时移除信任，避免互相反复重拨。
- 传输：握手后的每个分片都用 Noise transport 加密并认证；较大的逻辑消息（视频帧、文件块封装）在传输层分片重组。可靠消息每条连接有 64 项背压队列；视频帧走「最新一帧」槽位，网络慢时丢旧帧而不是累积延迟。
- 远控：每次 `RemoteRequest` 都由本机用户同意；`ViewOnly` 会话会忽略 `Input`；`session_id` 不匹配的帧/输入被忽略；连接断开即结束并清理会话。控制端只接受当前会话的帧。
- 信任边界：这套设计防的是局域网上的被动窃听、未配对设备和误连；**不防已经配对且被允许的设备**（它本来就能看你的屏幕、发文件）；不防本机账户被攻破后读取明文历史和私钥；没有针对 DoS 的加固。不要在路由器上把端口映射到公网。UDP 广播会向局域网暴露设备名、设备 ID、TCP 端口，但不含消息内容。

## 已知限制 / 尚未实现

- 仅支持同一个局域网；没有 NAT 穿透、中继或公网模式（以后可以接 Tailscale 之类）。
- 范围是两台设备。协议里的 `Conversation`/群成员结构为更多设备预留了空间，但多设备群聊的同步/中继还没做。
- 远控只采集和操作**主显示器**；没有声音、剪贴板同步、文件拖放传输、远程光标绘制（控制端用本机光标）、多显示器选择。
- 视频是 JPEG 帧（目标 10 fps、质量 75、最大宽度 1600），不是硬件 H.264；本次 Windows 测试机走 GDI 抓屏，1600×900 实测约 4–5 fps，可在设置里调低「最大宽度」/帧率来提速。高帧率/低带宽场景可以后续换成 VideoToolbox / Media Foundation。
- 文件续传只在两端应用都不重启的情况下有效；重启后旧的文件消息会显示为传输记录失效，需要重新发送。
- Windows 上控制管理员窗口需要 LanLink 自身以管理员运行；UAC 安全桌面/锁屏不可控。macOS 上 `Insert` 键没有对应映射。
- 剪贴板图片、消息撤回/编辑、已读回执、系统通知、自动更新、安装包签名等未做。
- macOS 的屏幕采集与输入路径用同一套 `xcap` / `enigo` 跨平台库实现，已在 Windows 机器上交叉 `cargo check --target aarch64-apple-darwin`，并在 GitHub Actions 的 `macos-15` arm64 runner 上完成 release 构建与 `.app` 打包；但尚未在 M1 真机实际跑完整流程；遇到问题请先确认屏幕录制/辅助功能授权。

## 工程结构

```
crates/core/        lanlink-core：设备身份、Noise 传输、TCP/UDP 节点、配对、消息/文件/远控协议、JSON 状态
  src/protocol.rs   线上消息与共享类型（WireMessage 等）
  src/transport.rs  Noise XX 握手 + 分片加密帧
  src/node.rs       TCP 监听、UDP 广播、配对、连接仲裁/自动重连、事件
  src/store.rs      identity/settings/peers/state JSON 原子写入
  tests/node_flow.rs 两个真实 TCP 节点的集成测试
crates/platform/    lanlink-platform：xcap 抓主屏并编码 JPEG、enigo 注入鼠标键盘、权限与文件管理器辅助
crates/app/         lanlink-app：egui 桌面界面与业务控制器（聊天、文件传输状态机、远控窗口）
docs/research/      API 调研速查（egui 0.38.1 / snow / xcap / enigo 等，以源码为准）
scripts/            Windows 防火墙规则、macOS 打包、双实例开发脚本
packaging/macos/    Info.plist
```

## 开发与测试

```powershell
cargo test -p lanlink-core        # 协议、持久化、Noise 传输、双节点配对/聊天/自动重连
cargo test -p lanlink-platform    # 纯函数测试（尺寸换算、按键映射等）
cargo test -p lanlink-app         # 应用层：文件名清洗、远控模态布局、状态机等
cargo check -p lanlink-app
cargo build --release -p lanlink-app
```

细节见 [docs/research/api-notes.md](docs/research/api-notes.md)（当前版本 crate 的真实 API，含踩坑）。
核心测试不依赖屏幕或网络访问，使用回环 TCP（随机端口，禁用 UDP 发现）。

### 本机验证记录（Windows 11 x64，2026-12-20）

- 自动化测试（全部通过，0 failed）：`lanlink-core` 13 个单元测试 + 3 个双节点集成测试；`lanlink-platform` 27 个测试；`lanlink-app` 17 个单元测试（含 8 套调色板对比度、外观解析/主题回退、无头 egui 的远控授权模态与连续消息布局回归）。
- 真实桌面双实例（两个隔离数据目录，手动连接 `127.0.0.1`）：配对等待提示 → 配对请求/接受/指纹 → 私聊「已送达」→ 群聊创建/未读/发送者名；发送 51 B 文本文件和 8,400,953 B 二进制文件，接收端文件 SHA-256 与源一致、BLAKE3 校验通过、界面状态为「已送达 · 对方校验通过」。
- 远控：请求 → 授权模态（允许控制/仅查看/拒绝）→ 仅查看画面（工具栏分辨率/FPS/帧数）→ 被控端红色置顶横幅 → 被控端「立即断开」/主控端「结束远控」→ 双方状态清理与 toast；拒绝请求路径也验证。
- 平台层：真实抓取主屏 1920×1080 得到完整帧并编码；真实注入做了「把光标移到原位」的验证（不改动桌面），键盘/点击未对活跃桌面做注入测试。
- 交叉类型检查：`cargo check -p lanlink-core -p lanlink-platform --target aarch64-apple-darwin` 通过（macOS 分支仅检查，未实机运行）。
- GitHub Actions：`windows-latest` 与 `macos-15`（arm64）job 均成功，macOS 的 `.app` 打包与 artifact 上传成功（未真机运行）。
- 图标（v0.1.1）：从当前窗口读取到的 HICON 为 16×16 与 32×32，二者都已从新的 256 px 母版清晰缩放为双环（旧版 32 px 下只剩两个灰点）；`LanLink.exe` 的资源管理器图标也已从系统通用图标变为 LanLink 图标。多尺寸 `.ico`/`.icns` 经 Pillow 回读校验，16–512 px 齐全。
- UI 第二轮：4 主题 × 浅/深共 8 套调色板全部完成并通过对比度单测；真实桌面实测了快捷切换（跟随系统 → 浅色 → 深色 → 跟随系统）、设置中的四张主题卡、外观落盘，以及第二轮重绘后的欢迎页、聊天（日期分隔/分组气泡/发送状态）、文件卡片、配对与远控授权模态、仅查看远控画面。

未在本轮实机验证的路径：macOS 真机完整流程；桌面端键盘/鼠标注入的端到端效果（依赖 enigo，单测与平台探针已覆盖映射/注入接口）；断线后续传；拖拽发送；系统文件管理器定位（平台函数只验证了缺失路径报错）。这些功能已实现，但请按自己的环境验收。

## 许可

MIT（见 `LICENSE`）。内置 Noto Sans SC / Noto Serif SC 字体按其 OFL 许可（见 `crates/app/assets/fonts/OFL.txt` 与 `OFL-NotoSerif.txt`）。
