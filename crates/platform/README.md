# lanlink-platform

LanLink 的平台层：**主显示器 JPEG 采集** + **本机输入注入**，以及权限查询、系统文件管理器定位文件等宿主能力。  
纯 Rust（`unsafe` 仅用于 Win32 / macOS 的少量系统调用 FFI），不依赖 WebView、Electron 或任何 C++ 构建脚本。

```toml
lanlink-platform = { path = "crates/platform" }
```

后端版本固定为 **xcap 0.10.2**（采集）与 **enigo 0.6.1**（注入），`backend_name()` 返回 `"xcap 0.10.2 + enigo 0.6.1"`。

## 公开 API

```rust
use lanlink_core::protocol::{InputEvent, KeyCode, MouseButton, Modifiers};

#[derive(Clone, Debug)]
pub struct CapturedFrame { pub width: u32, pub height: u32, pub jpeg: Vec<u8> }

/// 采集主显示器一帧，JPEG 编码。阻塞调用（放 spawn_blocking）。
pub fn capture_primary_jpeg(max_width: u32, quality: u8) -> anyhow::Result<CapturedFrame>;

/// 注入一条输入事件；坐标 0.0..=1.0 相对被采集的主显示器。
pub fn inject(event: &InputEvent) -> anyhow::Result<()>;

#[derive(Clone, Debug, Default)]
pub struct PermissionStatus {
    pub screen_recording: Option<bool>,
    pub accessibility: Option<bool>,
    pub elevated: Option<bool>,
}
pub fn permission_status() -> PermissionStatus;
pub fn request_permissions();
pub fn backend_name() -> &'static str;
pub fn open_in_file_manager(path: &std::path::Path) -> anyhow::Result<()>;
```

`inject` 的签名是同步、`&InputEvent`、`anyhow::Result<()>`；它内部把事件交给专用工作线程并等待结果，见下文。

## 文件

| 文件 | 内容 |
| --- | --- |
| `src/lib.rs` | 模块组织、重新导出、crate 级文档（坐标约定） |
| `src/capture.rs` | `CapturedFrame`、`capture_primary_jpeg`、等比缩放/质量钳制/JPEG 编码、Windows 线程 DPI 守卫 |
| `src/input.rs` | 输入工作线程（`OnceLock` + `mpsc`）、`inject`、逐事件语义、坐标换算、`KeyCode → enigo::Key`、滚轮累积 |
| `src/permissions.rs` | `PermissionStatus`、Windows 令牌提权检测、macOS Screen Recording / Accessibility 预检与提示 FFI |
| `src/file_manager.rs` | `open_in_file_manager` |
| `examples/probe.rs` | 只读冒烟：真实采集若干尺寸并解码校验（**不注入任何输入**） |
| `examples/inject_probe.rs` | 最小侵入冒烟：仅向**当前光标位置**发一次 `MouseMove`，验证工作线程与坐标换算（不点击/不按键） |

## 采集 `capture_primary_jpeg(max_width, quality)`

- 每次调用都重新 `xcap::Monitor::all()`，优先 `is_primary() == true` 的显示器；若没有任何显示器报告 primary（个别虚拟显示驱动），退回第一个显示器；没有显示器则返回明确错误。
- `max_width == 0`：不缩放。`max_width > 0` 且原宽 `> max_width`：宽度精确缩到 `max_width`，高度按比例四舍五入（最小 1px）；**不放大**。缩放用 `image::imageops::resize(..., FilterType::Triangle)`。
- `quality` 钳制到 `1..=100`（0 → 1，>100 → 100），不会因为对端传来的坏值而失败。
- 编码：`image::codecs::jpeg::JpegEncoder::new_with_quality(&mut Vec<u8>, q)` + `encode_image`，直接吃 `RgbaImage`（JPEG 丢弃 alpha）。`CapturedFrame.width/height` 是**编码后**尺寸。
- `image` 依赖只开 `jpeg` 特性（`default-features = false`），xcap 只带 `png`；没有 rayon/默认格式全家桶。
- 错误一律转成带上下文的 `anyhow::Error`（不依赖 `XCapError: Send + Sync` 的细节；xcap 的错误类型只用于 `Display`）。
- **Windows 物理像素保证**：xcap 0.10.2 的显示器 GDI `BitBlt` 自身不设置 DPI 上下文。本 crate 在采集线程上临时 `SetThreadDpiAwarenessContext(PER_MONITOR_AWARE_V2)`，用 RAII 守卫在返回前恢复原上下文。因此在 per-monitor-aware 的 eframe 进程里是 no-op；在 DPI-unaware 的进程（测试二进制等）里也能拿到完整物理分辨率，而不是被虚拟化的逻辑像素。`SetThreadDpiAwarenessContext` 不可用（Win10 1607 之前）时守卫为空，不影响编译/运行。
- **macOS**：`is_primary()` 即 `CGDisplayIsMain`；`capture_image()` 是 `CGDisplayBounds` 区域的 `CGWindowListCreateImage`，返回的是物理像素图像（`bounds × scale_factor`），缩放按图像实际像素宽高做。
- 调用方：放进 `tokio::task::spawn_blocking`。本函数不缓存、不加全局锁，可从任意线程反复/并发调用（实测 4 次连续采集均成功）。
- 安全桌面 / 锁屏下 GDI 采集可能失败或得到黑帧，返回 `Err` 由 UI 处理。

## 注入 `inject(&InputEvent)`

### 线程模型（为什么不用全局 `Mutex<Enigo>` 直接给调用方）

`enigo::Enigo` 持有事件源、按住的键、双击计时等状态；macOS 上创建时还会检查辅助功能权限。本 crate 不让调用方接触 `Enigo`：

```
调用线程 A ─┐                         ┌─> worker 线程 "lanlink-input"（唯一持有 Enigo）
调用线程 B ─┼─ inject() → mpsc::channel ─┤   一次处理一个 Job { event, reply }
tokio 线程 ─┘   (只锁 send，不锁等待)    └─> catch_unwind(dispatch) → reply
```

- `static WORKER: OnceLock<Result<Worker, String>>`，`Worker { tx: Mutex<Sender<Job>> }`（`Sender` 不是 `Sync`，故用 `Mutex` 只包住非阻塞的 `send`）。首次 `inject` 时 spawn 名为 `lanlink-input` 的 OS 线程；**不要求调用线程是主线程**（Windows `SendInput` 无此要求；macOS 在 worker 线程 post CGEvent 正是 enigo 的用法）。
- `inject` 同步等待 `sync_channel(1)` 回复，超时 **10s** 返回错误，不会无限挂起。线程创建失败的错误会缓存并原样报出（`input worker is unavailable: ...`）。
- `Enigo` **惰性创建**、失败后**下一次事件会重试**：macOS 用户被提示授权后无需重启 app（若系统要求重启会另行说明）。初始化失败信息：Windows 下为 `failed to initialize the input backend (enigo): ...`；macOS 权限不足时给出 `grant Accessibility access in System Settings → Privacy & Security → Accessibility ...` 的明确提示。
- `dispatch` 用 `catch_unwind(AssertUnwindSafe(...))` 包裹；若 enigo/我们的代码 panic：重建 `WorkerState`（drop 旧 `Enigo`，其 `Drop` 会释放仍按住的键），本次调用返回 `input injection panicked; the input backend was reset`，worker 继续服务。
- 并发调用按入队顺序串行执行，每个事件是原子的（修饰键按下→动作→释放都在同一 Job 内）。
- 创建 `Enigo` 时设置 `open_prompt_to_get_permissions = false`：**不会因为收到一个远程鼠标移动就弹系统授权框**；提示只由显式调用 `request_permissions()` 触发。

### 坐标：归一化 → 绝对坐标

`normalized_to_axis(v, extent) = round(clamp(v, 0, 1) * (extent - 1))`；NaN 视为 0；`1.0` 落在最后一个可寻址像素/点；越界钳制。`extent == 0` 由调用路径提前报错。

| 平台 | `extent` 取自 | 理由 |
| --- | --- | --- |
| Windows | `enigo.main_display()`（`GetSystemMetrics(SM_CXSCREEN/SM_CYSCREEN)`） | enigo 的 `move_mouse(.., Coordinate::Abs)` 内部正是把 `0..=w-1` 线性映射到 `0..=65535` 并发送不带 `VIRTUALDESK` 的 `MOUSEEVENTF_ABSOLUTE`（→ 只寻址主显示器，左上角为原点，即使副屏在负坐标）。用**同一个** extent 换算，保证 `norm → norm*65535` 与进程是否 DPI-aware 无关（DPI-unaware 时 `SM_CXSCREEN` 是逻辑像素，线性映射后归一化比例不变，仅舍入差 <1px）。采集侧单独保证物理像素全分辨率。 |
| macOS | xcap 主屏 `Monitor::width()/height()`（`CGDisplayBounds`，**点/points**） | 采集图像是**物理像素**（`bounds × scale`）；而 enigo `Coordinate::Abs` 的 `(x,y)` 直接进 `CGEventCreateMouseEvent`，其全局显示坐标是**点**（主屏左上角原点、y 向下）。按 `CGDisplayBounds`（点）缩放才能得到 CGEvent 要的点坐标；不能用 enigo 的 `main_display()`（它返回 `CGDisplay::pixels_wide()` 物理像素，Retina 下会偏大 scale 倍）。例如 2880×1800 像素 / 1440×900 点的 Retina：`norm=0.5 → (720, 450)` 点 = 屏幕正中。 |
| 其他（fallback，非支持目标） | `enigo.main_display()` | 同 Windows 思路。 |

macOS 分支在每次指针事件时现取 `xcap::Monitor::all()` + `CGDisplayBounds`（只走 CG API，不碰 AppKit/NSScreen，可在 worker 线程调用），动态适应分辨率/缩放变化。

### 事件语义

| 事件 | 行为 |
| --- | --- |
| `MouseMove { x, y }` | 换算 → `move_mouse(px, py, Coordinate::Abs)`。 |
| `MouseButton { button, pressed, x, y, modifiers }` | **先**移动到 `(x,y)`；按下 `modifiers` 中的修饰键（顺序 Ctrl → Alt → Shift → Meta）；`button(Direction::Press/Release)`；**逆序**释放修饰键。动作失败时仍会释放已按下的修饰键；释放失败只在没有更早错误时才上报。 |
| `Wheel { dx, dy, x, y }` | **先**移动到 `(x,y)`；然后滚轮。符号见下；dx/dy 以「滚轮档位（notch）」为单位，假分数跨事件累积在 worker 中（每轴一个 `f32`）；单事件最多 ±100 格。先竖后横（各自非 0 才发）。 |
| `KeyChord { key, modifiers }` | 按下修饰键 → `key(enigo_key, Direction::Click)` → 逆序释放修饰键（同上清理逻辑）。 |
| `Text { text }` | `enigo.text(text)`：Windows 用 `KEYEVENTF_UNICODE` 逐 UTF-16 码元发送（**不受键盘布局/IME 影响**，中文、emoji 直接可用；`\n`→Enter、`\t`→Tab 由 enigo 转键）；macOS 用 `CGEventKeyboardSetUnicodeString` 分块（20 字符/块）。空串直接 `Ok`；含 `\0` 在调用 OS 前返回明确错误。 |

**Wheel 符号（已核对 egui 0.38.1 源码）**：

- egui `Event::MouseWheel.delta`：`+y` = 内容向下移动 = **向上滚**；`+x` = 内容向右移动（触控板自然滚动向右滑）= 向左滚（`egui/src/data/input/event.rs` 注释）。
- enigo `scroll(length, axis)`：`Axis::Vertical` 正数 = 向下滚；`Axis::Horizontal` 正数 = 向右滚（`enigo/src/lib.rs` 文档 + Windows 实现在垂直方向取负 `-length * WHEEL_DELTA`、水平方向 `+length * WHEEL_DELTA`）。
- 所以本 crate 约定与 egui **同号**：`dy > 0` 向上滚、`dx > 0` 内容右移；`dispatch` 里 **两轴都取反**再调用 `enigo.scroll`。
- 单位与 app 的约定：egui `unit == Line` 时 `delta` 直接传（1.0 = 一格）；`unit == Point`（触控板）由 app 除以 ~40 换算成格后再发。worker 的累积器让 0.25×4 也能滚一格。NaN/∞ 被忽略；单事件与累积器都钳制在 ±100。
- 例：`Wheel { dy: 1.0 }` → `enigo.scroll(-1, Vertical)` → 滚轮向上；`Wheel { dy: -2.0 }` → `scroll(2, Vertical)` → 向下两格。

### `KeyCode → enigo::Key`（75 个变体全覆盖；穷尽 `match`，core 新增变体会编译失败提醒）

**Windows**：字母 → `Key::A..Z`；数字 → `Key::Num0..Num9`（即 `VK_A..`/`VK_0..`，与键盘布局无关）；F1–F12、方向键、Home/End/PageUp/PageDown/Delete/Insert、Enter→`Return`、Escape、Tab、Backspace、Space、CapsLock 用同名 enigo 变体；标点用 US 布局物理键位 `VK_OEM_*`：

| KeyCode | enigo Key | VK |
| --- | --- | --- |
| Minus | `OEMMinus` | `VK_OEM_MINUS` |
| Equal | `OEMPlus` | `VK_OEM_PLUS` |
| Comma | `OEMComma` | `VK_OEM_COMMA` |
| Period | `OEMPeriod` | `VK_OEM_PERIOD` |
| Slash | `OEM2` | `VK_OEM_2` |
| Semicolon | `OEM1` | `VK_OEM_1` |
| Quote | `OEM7` | `VK_OEM_7` |
| Backquote | `OEM3` | `VK_OEM_3` |
| BracketLeft | `OEM4` | `VK_OEM_4` |
| BracketRight | `OEM6` | `VK_OEM_6` |
| Backslash | `OEM5` | `VK_OEM_5` |

> 为什么 Windows 不用 `Key::Unicode` 做 chord：enigo 的 `Key::Unicode(c)` 走 `VkKeyScanExW`，返回值的**高字节 shift 状态会被原样塞进 `VIRTUAL_KEY`**（enigo 0.6.1 的实现），在需要 Shift 才能打数字/标点的布局（如 AZERTY）上会失效；用原生 VK 变体则稳定。修饰键：`Key::Control`(VK_CONTROL)、`Key::Alt`(VK_MENU)、`Key::Shift`(VK_SHIFT)、`Key::Meta`(VK_LWIN)。

**macOS / 非 Windows**：字母、数字、标点用 `Key::Unicode`（小写字母/无 Shift 字符；enigo 在 macOS 上经当前键盘布局解析成 key code，并把已按住的修饰键转成 CGEventFlags）；其余用同名变体。**`KeyCode::Insert` 在 macOS 上无 enigo 变体（`Key::Insert` 被 `cfg` 排除），返回 `Err("... no enigo::Key equivalent for Insert on macOS")`，不 panic、不猜测硬件 key code**；Windows 正常映射 `Key::Insert`。

`Text` 与 `KeyChord` 是分开的：快捷键走 `KeyChord`，任意文字（含中文/标点/IME 提交）走 `Text`。

## 权限 `permission_status` / `request_permissions`

| 平台 | screen_recording | accessibility | elevated |
| --- | --- | --- | --- |
| Windows | `None`（普通桌面进程无此权限门槛） | `None`（`SendInput` 无需授权） | `Some(bool)`：`OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY)` + `GetTokenInformation(TokenElevation)`；失败时 fail-closed 为 `false`；句柄总会 `CloseHandle` |
| macOS | `Some(CGPreflightScreenCaptureAccess() != 0)` | `Some(AXIsProcessTrusted() != 0)` | `None` |
| 其他 | `None` | `None` | `None` |

- `request_permissions()`：Windows/其他为 no-op。macOS 调 `CGRequestScreenCaptureAccess()`（弹出屏幕录制授权提示/把 app 加入系统设置列表）并用 `AXIsProcessTrustedWithOptions` + `kAXTrustedCheckOptionPrompt = true` 的 `CFDictionary` 触发辅助功能授权提示（与 enigo 自己的 `has_permission()` 同款构造，`core-foundation 0.10`）。两个调用都立即返回、不阻塞等待用户操作；之后重新调用 `permission_status()` 查看结果。
- macOS 分支用 `#[link(name = "ApplicationServices", kind = "framework")]` 与 `#[link(name = "CoreGraphics", kind = "framework")]` 声明 `AXIsProcessTrusted`、`AXIsProcessTrustedWithOptions`、`kAXTrustedCheckOptionPrompt`、`CGPreflightScreenCaptureAccess`、`CGRequestScreenCaptureAccess`（返回 `u8`，按 `!= 0` 判断）。
- Windows 用 `windows-sys 0.61`（仅 `Win32_Foundation` / `Win32_Security` / `Win32_System_Threading` / `Win32_UI_HiDpi` 特性），不引入额外的 `windows` 大 crate。
- 已知语义：Windows 上若接收端窗口以管理员身份运行，普通权限的 LanLink 受 UIPI 限制无法向它注入输入 —— UI 可依据 `elevated` 提示用户以管理员身份重启。

## `open_in_file_manager(path)`

- 路径为空或**不存在** → `Err`（先检查，避免 Explorer 静默打开无关窗口）。
- Windows：`std::path::absolute(path)` 后 `Command::new("explorer.exe").raw_arg(format!("/select,\"{target}\""))`，例如 `explorer.exe /select,"C:\Users\me\Downloads\LanLink\报告 final.pdf"`。`raw_arg` 绕过 Rust 的 MSVC 参数转义以发出 Explorer 要求的精确 `/select,"..."` 语法；Windows 文件名不能含 `"`，所以无需再转义；含空格、逗号、`&`、中文都 OK。**不等待**子进程（`spawn` 成功即 `Ok`；Explorer 即使成功也可能返回非 0 退出码，故不检查退出码）。
- macOS：`open -R <path>`，不等待。
- 其他平台（仅编译 fallback）：`xdg-open` 父目录。

## 依赖

| crate | 版本 | 用途 / 许可 |
| --- | --- | --- |
| `lanlink-core` | path `../core` | 协议类型（`InputEvent`/`KeyCode`/`MouseButton`/`Modifiers`） |
| `anyhow` | 1 | 错误 |
| `xcap` | `=0.10.2` | 采集；Apache-2.0；默认特性（Windows GDI 路径，不启用 `wgc`） |
| `enigo` | `=0.6.1` | 注入；MIT；默认特性 |
| `image` | 0.25（`default-features = false`, `jpeg`） | 缩放 + JPEG；MIT/Apache-2.0 |
| `windows-sys`（仅 Windows） | 0.61 | 提权检测 + 线程 DPI；MIT/Apache-2.0 |
| `core-foundation`（仅 macOS） | 0.10 | 构造 AX 提示用 CFDictionary；MIT/Apache-2.0 |

无 GPL/AGPL 依赖，无 C/C++ 构建脚本。

## 验证记录（2026-12-20，Windows 11 x64 / Rust 1.100.1 MSVC，RTX 3050，1920×1080 @96 DPI 单屏）

| 检查 | 结果 |
| --- | --- |
| `cargo check -p lanlink-platform`（根 workspace，Windows MSVC） | **通过**，`Finished dev profile`，本 crate 0 warning |
| `cargo test -p lanlink-platform` | **27 passed; 0 failed**（公开 API 签名/结构体字段的编译期契约测试；纯函数：缩放尺寸、JPEG 编解码、质量钳制、归一化↔像素（端点/中心/NaN/±∞/越界/单调）、修饰键顺序、滚轮整格/小数累积/负数余量/NaN/上限、75 个 KeyCode 映射、Windows 原生 VK 映射、权限状态 no-op、缺失路径错误、worker 往返 + 4 线程并发空 Text、NUL 拒绝） |
| `cargo clippy -p lanlink-platform --all-targets` | **通过**，0 warning（本 crate） |
| `cargo check -p lanlink-platform --tests --examples --target aarch64-apple-darwin` | **通过**（macOS cfg 分支、权限 FFI、core-foundation 调用、`Insert` 的 Err 分支、测试/示例全部通过**类型检查**；未链接/未运行） |
| `cargo run -p lanlink-platform --example probe`（真实采集） | 见下 |
| `cargo run -p lanlink-platform --example inject_probe`（真实注入，仅移动到原位） | 见下 |

`probe` 实测输出（本机真实桌面 1920×1080）：

```
backend: xcap 0.10.2 + enigo 0.6.1
permissions: screen_recording=None accessibility=None elevated=Some(false)
[full]  max_width=0    quality=75 -> 1920x1080 jpeg=366399 bytes in 100.5 ms; decodes OK as 1920x1080
[w1600] max_width=1600 quality=75 -> 1600x900  jpeg=217390 bytes in 175.8 ms; decodes OK as 1600x900
[w640]  max_width=640  quality=50 -> 640x360   jpeg=28094  bytes in  64.4 ms; decodes OK as 640x360
[w1]    max_width=1    quality=40 -> 1x1       jpeg=628    bytes in  36.7 ms; decodes OK as 1x1
repeated captures: OK (a=800x450 46288B, b=800x450 46273B)
```

采到的 `w640.jpg` 目视确认是完整桌面（不是黑帧/裁剪帧）。`probe` 不注入任何输入。

`inject_probe` 实测（仅向当前光标位置发 `MouseMove`，不点击/不按键；前后用 `GetCursorPos` 对照）：

```
cursor before: 844,229
[first]   MouseMove to normalized (0.43981, 0.21223) -> Ok in 21.37 ms; cursor (844,229) -> (844,229) unchanged (OK)
[reuse]   MouseMove to normalized (0.43981, 0.21223) -> Ok in  0.09 ms; cursor (844,229) -> (844,229) unchanged (OK)
[thread-1..3, thread-0]  ... Ok in 0.15–0.22 ms; cursor (844,229) -> (844,229) unchanged (OK)
inject_probe: ALL CHECKS PASSED
cursor after: 844,229
```

这验证了：worker 线程创建、`Enigo` 在 worker 上初始化、`inject` 同步往返、归一化 → 绝对像素换算（回头仍落在同一像素）、复用与 4 线程并发。首次含 `Enigo` 创建约 21ms，之后约 0.1–0.2ms/事件。

## 未验证 / 已知限制（诚实清单）

1. **macOS 只做了 `cargo check --target aarch64-apple-darwin`（含 tests/examples）类型检查，没有在 Mac 上链接或运行**。权限 FFI、提示字典、point/pixel 换算、CGEvent 行为均未实机验证；如 Mac 上遇问题优先查 `pointer_extent`（点 vs 像素）、辅助功能/屏幕录制授权（授权后通常需重启 app）与 enigo 的 macOS 输入监控要求。
2. **真实点击/滚轮/键盘/文本注入未在本次自动化里对桌面实际触发**（避免打扰正在使用的桌面）。这些路径通过：enigo 源码核对（符号、API、修饰键标志）、clippy/编译、纯函数单测；唯一真实注入是上文「移动到原位」。首次端到端使用时请人工试一下 click / Ctrl+C / 中文输入 / 滚轮方向。
3. `open_in_file_manager` 只测了「缺失路径 → Err、不启动进程」；**未实际弹 Explorer 窗口**验证 `/select,"..."` 的选中效果（语法与 `raw_arg` 用法按 Explorer 已知行为编写）。
4. Windows 限制：UIPI（低权限进程不能给管理员窗口注入）、安全桌面/锁屏/UAC 提示期间注入被系统忽略、`SendInput` 可能受前台窗口/输入法状态影响；`KeyChord` 的标点按 US 布局物理键位（其它布局上符号可能不同，字母/数字/功能键不受影响）；`Text` 是唯一布局无关的文本通道。
5. macOS 限制：`KeyCode::Insert` 无映射（明确 `Err`）；`KeyChord` 的字母/数字/标点经 `Key::Unicode` 依赖当前键盘布局；enigo 在 macOS 上可能受 Input Monitoring / 辅助功能授权与重启要求影响。
6. 坐标只相对**主显示器**（Windows 的 `MOUSEEVENTF_ABSOLUTE` 不带 `VIRTUALDESK` 本身即只能寻址主屏）；多显示器/负坐标副屏上的事件不支持；Windows 主屏边界按 enigo 的 `main_display()`，macOS 按 `CGDisplayBounds` 的 points。
7. 滚轮单位为「格」并带跨事件累积：纯 `Point` 单位的触控板 delta 需要 app 侧先换算（约定 ÷~40）；`dx/dy` 极大的单事件会被截到 ±100 格。
8. Windows 上采集线程 DPI 守卫依赖 `SetThreadDpiAwarenessContext`（Win10 1607+）；本机为 100% 缩放，缩放屏上的效果为代码推理 + 设计保证，未在 125%/150% 显示器实测。
9. 权限状态是轮询快照（非事件）；macOS 授权后可能需重启进程才在 `permission_status` 中变为 `true`（取决于系统版本）。
