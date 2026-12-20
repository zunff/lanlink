# LanLink API 速查（以 crates.io 下载的源码为准）

> 调研范围：`eframe 0.38.1` / `egui 0.38.1` / `snow 0.10.3` / `xcap 0.10.2` / `enigo 0.6.1` / `rfd 0.18.0` / `directories 6.0.0` / `image 0.25.10`（tokio 1.54.2 无 API 变化，略）。
>
> 方法：从 `https://crates.io/api/v1/crates/<crate>/<version>/download` 下载 `.crate`，解压到 `%TEMP%\ll-crates\` 逐个读 `src/` 与 `Cargo.toml`。另外把本文所有 Rust 片段放进一个临时校验工程（`eframe/egui/image/xcap/enigo/snow/rfd/directories/tokio` 全部按上列版本）用 `cargo check` 编译通过（Windows，`rustc 1.100.1`，2026-12-20）；文中标注「已编译验证」的片段即为该工程中的原文。**未在 macOS 实机运行过**：所有 macOS 行为来自源码阅读，已在相应位置标注。
>
> 只读调研，未修改任何项目代码。

## 0. 先看这里：最关键的「反直觉」变更

| # | 事项 | 结论 |
|---|------|------|
| 1 | **eframe 0.38 的 `App` trait 没有 `update` 了** | 必须实现 `fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame)`；原来是 `fn update(&mut self, ctx, frame)`。`ctx` 用 `ui.ctx().clone()` 拿。 |
| 2 | **`SidePanel` / `TopBottomPanel` 已被删除** | 统一成 `egui::Panel::left("id") / right / top / bottom`，且 `.show(ui, ...)` 吃 `&mut Ui`，不再吃 `&Context`。`CentralPanel::default().show(ui, ...)` 同样吃 `&mut Ui`。 |
| 3 | **eframe 默认渲染后端是 wgpu，不是 glow** | 默认 features 含 `wgpu`、`system_fonts`、`default_fonts`、`clipboard`、`accesskit`；`glow` 是可选 feature。 |
| 4 | **eframe 0.38.1 要求 `rust-version = "1.95"`、`edition = "2024"`** | 本机 rustc 1.100.1 可以；旧工具链会直接拒编。 |
| 5 | **`TextureHandle::size()/size_vec2()` 已弃用** | 用 `resolution()` / `resolution_vec2()`；`set(image, options)` 仍然要 `&mut self`（内部是 interior mutability，但签名是 `&mut`）。 |
| 6 | **中文默认可能就能显示** | eframe 默认 feature `system_fonts` + `NativeOptions::system_font_fallback: true` 会按需加载系统 CJK 字体；想保证两台机器一致仍建议自带字体（见 1.8）。 |
| 7 | **`TextEdit::multiline` 的默认 `return_key` 会把 Shift+Enter 也当换行匹配** | 它用 `Modifiers::matches_logically`（忽略多余的 Shift/Alt），所以默认 `return_key = Modifiers::NONE + Enter` 时 Shift+Enter 也换行。要「Enter 发送 / Shift+Enter 换行」必须显式改 `return_key` 并在绘制 TextEdit **之前**消费掉无 Shift 的 Enter（见 1.6，已编译验证）。 |
| 8 | **`i.key_pressed(Key::Enter)` 不区分修饰键** | 只按 `key` 过滤 `Event::Key { pressed: true, .. }`。要区分 Shift 必须自己遍历 `i.events` 的 `modifiers.shift`（或 `consume_key`，但注意 `matches_logically` 的坑）。 |
| 9 | **xcap 0.10.2 没有 `Monitor::primary_monitor()`** | 用 `Monitor::all()?.into_iter().find(|m| m.is_primary().unwrap_or(false))`。且 `x()`/`y()`/`width()`/`height()`/`name()` 全部返回 `XCapResult<T>`，不是裸值。 |
| 10 | **`xcap::Monitor` 在 Windows 上不是 `Send` 也不是 `Sync`**（已用编译断言验证：`windows 0.62` 的 `HMONITOR(*mut c_void)` 未实现 Send/Sync）。 | 不能把它移进 `tokio::spawn_blocking` 闭包外再捕获，也不能跨 `.await` 持有；**在 `spawn_blocking` 闭包内部重新 `Monitor::all()` 并当场截图**（见 3.5，已编译验证）。 |
| 11 | **enigo 0.6.1 的 `Key::A..Z`、`Key::Num0..Num9` 只在 Windows 上存在** | `#[cfg(target_os = "windows")]`。跨平台请用 `Key::Unicode('a')`；`Insert`/`PrintScr`/`Pause` 在 macOS 上也没有。 |
| 12 | **enigo 在 Windows 上的绝对坐标只覆盖主屏** | `move_mouse(Abs)` 用 `GetSystemMetrics(SM_CXSCREEN/SM_CYSCREEN)` 归一化到 0..65535，标志位只有 `MOUSEEVENTF_ABSOLUTE`，**没有** `MOUSEEVENTF_VIRTUALDESK`；多屏负坐标走不通。详见 4.5。 |
| 13 | **snow 0.10.3 默认就是纯 Rust 实现** | 默认 features = `default-resolver` + `default-resolver-crypto`（aes-gcm / chacha20poly1305 / blake2 / sha2 / curve25519-dalek / getrandom）+ `std`，不需要 `ring`。`ring-accelerated` 才是引入 C/asm。 |
| 14 | **rfd 同步 `FileDialog::pick_file()` 会阻塞当前线程** | 在 eframe 里可直接在按钮点击分支调用（模态阻塞 UI 线程是预期行为）；不要在 tokio worker 上调同步版，改用 `AsyncFileDialog` 或 `spawn_blocking`。macOS 建议主线程调用。 |

---

## 1. eframe 0.38.1 / egui 0.38.1

来源：`eframe-0.38.1/src/{lib.rs,epi.rs}`、`egui-0.38.1/src/{lib.rs,context.rs,viewport.rs,ui.rs,response.rs}`、`egui-0.38.1/src/containers/{panel.rs,scroll_area.rs,frame.rs,window.rs}`、`egui-0.38.1/src/widgets/{button.rs,text_edit/builder.rs,text_edit/output.rs}`、`egui-0.38.1/src/{input_state/mod.rs,data/input/event.rs,data/input/modifiers.rs,data/input/raw_input.rs,data/input/dropped_file.rs,data/input/hovered_file.rs,data/input/keyboard_shortcut.rs}`、`epaint-0.38.1/src/{text/font_definitions.rs,text/font_data.rs,text/font_id.rs,texture_handle.rs,image.rs,margin.rs,corner_radius.rs}`。
对应文档：<https://docs.rs/eframe/0.38.1/eframe/>、<https://docs.rs/egui/0.38.1/egui/>。

### 1.1 Cargo 依赖与 feature

`eframe-0.38.1/Cargo.toml:13-14, 55-121`：

```toml
[package]
rust-version = "1.95"   # 实测本机 rustc 1.100.1 可编译
edition = "2024"
```

> 使用方 crate 不必是 edition 2024：eframe README 明确写「either use `edition = "2024"`, or set `resolver = "2"` in the `[workspace]`」。本仓库根 `Cargo.toml` 已有 `resolver = "2"`，所以 `crates/*` 保持 `edition = "2021"` 可以正常依赖 eframe 0.38.1（只要 rustc ≥ 1.95）。

eframe 的 **default features** 实际是：
`accesskit, clipboard, default_fonts, links, system_fonts, wayland, web_screen_reader, wgpu, winit/default, x11`。
其中 `system_fonts` 会启用 `egui_system_font_provider`（按需加载系统字体，含 CJK 回退）；`wgpu` 是默认渲染器；`glow` 是可选 feature（与 `wgpu` 可同时开，同时开时 `Renderer::default()` 选 `Wgpu`，`epi.rs:677-700`）。

LanLink 建议直接：

```toml
[dependencies]
eframe = "0.38.1"
egui = "0.38.1"       # 与 eframe 内部版本必须一致；也可以用 eframe::egui 而不单列
image = { version = "0.25.10", default-features = false, features = ["jpeg", "png"] }
```

如果想改用 OpenGL（老机器/虚拟机兜底）：`default-features = false` 时**必须**显式带 `default_fonts`、`clipboard` 等，例如
`eframe = { version = "0.38.1", default-features = false, features = ["glow", "default_fonts", "system_fonts", "clipboard", "accesskit"] }`，并设 `NativeOptions { renderer: eframe::Renderer::Glow, ..Default::default() }`。Windows/macOS 不需要 `x11`/`wayland`。

### 1.2 最小完整示例（已编译验证）

```rust
use eframe::egui;
use egui::{RichText, ViewportBuilder};

fn main() -> eframe::Result {
    let native_options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([880.0, 560.0])
            .with_title("LanLink"),
        ..Default::default()
    };
    eframe::run_native(
        "LanLink",
        native_options,
        Box::new(|cc| Ok(Box::new(LanLinkApp::new(cc)))),
    )
}

struct LanLinkApp {
    draft: String,
}

impl LanLinkApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // 字体在这里安装：install_cjk_font(&cc.egui_ctx); 见 1.8
        Self { draft: String::new() }
    }
}

impl eframe::App for LanLinkApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(RichText::new("LanLink").size(22.0).strong());
                if ui.button("设置").clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
            });
        });

        egui::Panel::left("peer_list")
            .default_size(220.0)
            .min_size(160.0)
            .resizable(true)
            .show(ui, |ui| {
                ui.label("设备");
            });

        egui::CentralPanel::default().show(ui, |ui| {
            ui.label("Hello, LanLink");
            ui.text_edit_singleline(&mut self.draft);
        });
    }
}
```

关键签名（`eframe-0.38.1/src/lib.rs:293-299`、`epi.rs:49-50`）：

```rust
pub fn run_native(
    app_name: &str,
    native_options: NativeOptions,
    app_creator: AppCreator<'_>,
) -> eframe::Result;

pub type AppCreator<'app> =
    Box<dyn 'app + FnOnce(&CreationContext<'_>) -> Result<Box<dyn 'app + App>, DynError>>;
// DynError = Box<dyn core::error::Error + Send + Sync>
// eframe::Result = Result<(), eframe::Error>  (lib.rs:621-622)
```

即 creator 闭包返回 `Result<Box<dyn App>, Box<dyn Error + Send + Sync>>`；写 `Box::new(|cc| Ok(Box::new(MyApp::new(cc))))` 让类型推断即可。`run_native` 是 `#[cfg(not(target_arch = "wasm32"))]` + 启用了 `glow` 或 `wgpu` 之一才存在。
另外 0.38 新增了更简单的 `eframe::run_ui_native(app_name, options, |ui, frame| { ... })`（`lib.rs:483-503`），不需要自定义 struct，适合小工具；**没有 `run_simple_native` 了**。
`NativeOptions::default()`（`epi.rs:507-552`）里与 UI 相关的默认值：`viewport: Default::default()`、`centered: false`、`persist_window: true`、`system_font_fallback: true`、`clipboard_shortcuts: true`、`dithering: true`、`renderer: Renderer::default()`。

### 1.3 `App` trait（`epi.rs:164-309`）

```rust
pub trait App {
    /// 每帧绘制前调用（包括窗口隐藏但 request_repaint 时）；这里不能绘制 UI。
    fn logic(&mut self, ctx: &egui::Context, frame: &mut Frame) {}   // 可选

    /// 必需：每帧绘制。传入的 Ui 无 margin、无背景色；
    /// 建议包一层 CentralPanel 或 Frame::central_panel。
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut Frame);

    fn save(&mut self, _storage: &mut dyn Storage) {}                // 可选，persistence feature
    fn on_exit(&mut self, _gl: Option<&glow::Context>) {}           // 仅启用 glow feature 时是这个签名
    // fn on_exit(&mut self) {}                                     // 未启用 glow（默认 wgpu）时是这个签名
    fn auto_save_interval(&self) -> core::time::Duration { ... }
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] { ... }
    fn persist_egui_memory(&self) -> bool { true }
    fn raw_input_hook(&mut self, _ctx: &egui::Context, _raw_input: &mut egui::RawInput) {}
    fn output_hook(&mut self, _ctx: &egui::Context, _output: &mut egui::FullOutput) {}
}
```

- **没有 `update` 方法**；`impl eframe::App` 只实现 `ui` 即可。
- `on_exit` 的签名随 `glow` feature 变化：默认 wgpu 构建写 `fn on_exit(&mut self) {}`；启用 `glow` 后写 `fn on_exit(&mut self, _gl: Option<&glow::Context>) {}`（`epi.rs:236-243`）。
- 关闭前拦截：`App::save` 文档提示检查 `ctx.input(|i| i.viewport().close_requested())` 并回 `ViewportCommand::CancelClose`（`epi.rs:229-232`）。
- `Frame` 上常用：`frame.winit_window() -> Option<&Arc<winit::window::Window>>`（`epi.rs:873`，Windows/macOS 原生可用于给 rfd 设 parent）、`frame.storage()`、`frame.info()`。

### 1.4 `NativeOptions` / `ViewportBuilder` / `Frame`

`NativeOptions` 只有 `viewport` 等字段，窗口标题与尺寸都在 `egui::ViewportBuilder` 上（`epi.rs:325-476`）：

```rust
pub struct NativeOptions {
    pub viewport: egui::ViewportBuilder,
    pub multisampling: u16,
    pub depth_buffer: u8,
    pub stencil_buffer: u8,
    pub renderer: Renderer,                  // features 里至少有 glow/wgpu 之一时
    pub run_and_return: bool,                // 默认 true
    pub centered: bool,                      // 默认 false
    pub persist_window: bool,                // 默认 true
    pub system_font_fallback: bool,          // 默认 true
    pub persistence_path: Option<PathBuf>,
    pub dithering: bool,
    pub clipboard_shortcuts: bool,           // 默认 true
    // ...
}
```

`ViewportBuilder`（`egui/src/viewport.rs:361-671`，均是 `mut self -> Self` 链式）：

```rust
ViewportBuilder::default()
    .with_title("LanLink")                    // impl Into<String>
    .with_inner_size([1100.0, 720.0])         // impl Into<Vec2>；[f32; 2] 可
    .with_min_inner_size([880.0, 560.0])
    .with_max_inner_size([2560.0, 1600.0])    // 可选
    .with_resizable(true)
    .with_decorations(true)
    .with_transparent(false)
    .with_position([100.0, 80.0])             // impl Into<Pos2>
    .with_icon(egui::IconData { /* .. */ })   // 可选
    .with_always_on_top()                     // 注意：无 bool 参数！等价于 with_window_level(WindowLevel::AlwaysOnTop)
    // .with_window_level(egui::WindowLevel::AlwaysOnTop)
```

**没有 `with_always_on_top(bool)`**；要动态切换用 `ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop | Normal)`（见 1.11）。

### 1.5 容器：Panel / CentralPanel / ScrollArea / Window / Modal

**breaking**：`SidePanel`、`TopBottomPanel` 在 0.38.1 源码里已经搜不到；只有统一的 `egui::Panel`（`containers/panel.rs:207-430`）。

```rust
// Panel::left / right / top / bottom 都必须给 id_salt（实现 AsIdSalt，&str 即可）
pub fn left(id_salt: impl AsIdSalt) -> Self;    // 默认宽 200、可 resize（默认 resizable=true）
pub fn right(id_salt: impl AsIdSalt) -> Self;
pub fn top(id_salt: impl AsIdSalt) -> Self;     // 默认不可 resize
pub fn bottom(id_salt: impl AsIdSalt) -> Self;  // 默认不可 resize

// 链式（都是 self -> Self）：
.resizable(bool)
.show_separator_line(bool)
.default_size(f32)       // 竖 panel 是宽、横 panel 是高（含 frame margin）
.min_size(f32) / .max_size(f32) / .size_range(impl Into<Rangef>) / .exact_size(f32)
.frame(Frame)

// 显示（注意第一个参数是 &mut Ui！）
pub fn show<R>(self, ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R>;
```

`CentralPanel`（`panel.rs:1345-1396`）：

```rust
#[derive(Default)]
pub struct CentralPanel { /* frame: Option<Frame> */ }
impl CentralPanel {
    pub fn no_frame() -> Self;        // 无 margin、无背景
    pub fn default_margins() -> Self; // 有背景和内边距（默认效果）
    pub fn frame(mut self, frame: Frame) -> Self;
    pub fn show<R>(self, ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R>;
}
```

- 顺序：**先加所有 `Panel::top/bottom/left/right`，最后加 `CentralPanel`**（源码注释 `panel.rs:14, 1327`）。
- `Window` 和 `Modal` 仍然接收 `&Context`：`egui::Window::new("设置").open(&mut open).show(ui.ctx(), |ui| {...}) -> Option<InnerResponse<Option<R>>>`（`containers/window.rs:101,172,542-547`）；`egui::Modal::new(Id::new("x")).show(ctx, |ui| {...})`（`containers/modal.rs:26,77`）。已编译验证 `Window::new("设置").open(&mut settings_open).resizable(false).show(&ctx, |ui| {...})`。

`ScrollArea`（`containers/scroll_area.rs`）：

```rust
ScrollArea::vertical() / horizontal() / both() / new(impl Into<Vec2b>)   // 约 439-464 行
    .max_height(f32) / .max_width(f32)
    .auto_shrink(impl Into<Vec2b>)        // 例：.auto_shrink([false, true])
    .stick_to_bottom(true)                // 约 725 行；只有 stick_to_bottom / stick_to_right，没有 stick_to_end
    .id_salt(impl AsIdSalt)
    .scroll_offset(Vec2)
    .animated(bool)
    .show(ui, |ui| { ... }) -> ScrollAreaOutput<R>            // 1063 行；参数是 &mut Ui
    .show_rows(ui, row_height_sans_spacing: f32, total_rows: usize, |ui, range| { ... })
    .show_viewport(ui, |ui, viewport| { ... })
```

`stick_to_bottom(true)` 语义（`scroll_area.rs:718-728`）：内容变长时滚动条**保持粘在底部**，直到用户手动往上滚才「脱粘」；拖回底部会重新粘住——正好是聊天记录想要的。自动滚到某条消息（如自己刚发出的）：`let resp = ui.label(...); resp.scroll_to_me(Some(egui::Align::Center));`（`response.rs:953`，已编译验证）。相关：`Response::scroll_to_me(align: Option<Align>)`、`Ui::scroll_to_rect(rect, align)`、`Ui::scroll_to_cursor(align)`。

### 1.6 TextEdit::multiline 与 Enter/Shift+Enter（已编译验证）

`egui-0.38.1/src/widgets/text_edit/builder.rs`：

```rust
TextEdit::multiline(&mut String) -> TextEdit<'_>      // 127-171 行；默认 desired_rows=4、return_key=Enter、cursor_at_end=true
    .desired_rows(usize)             // 349 行；默认多行 4 行、单行 1 行
    .desired_width(f32)              // 340 行
    .lock_focus(bool)                // 360 行：参数是 tab_will_indent；true=Tab 插入 '\t' 而不是切焦点（默认 false）
    .return_key(impl Into<Option<KeyboardShortcut>>)  // 455 行
    .hint_text(impl IntoAtoms<'static>)
    .font(impl Into<FontSelection>)  // 如 TextStyle::Monospace
    .frame(Frame)
    .margin(impl Into<Margin>)
    .char_limit(usize)
    .id(Id) / .id_salt(impl AsIdSalt)
    .code_editor()                   // 等号于 .font(TextStyle::Monospace).lock_focus(true)
```

注意 `lock_focus` 参数语义：`true` 表示 Tab 用来缩进（保持焦点、插入 `\t`）；`false`（默认）表示 Tab 切到下一个控件。**不是**「锁住焦点不让点别处」。
`TextEdit::show(self, ui: &mut Ui) -> TextEditOutput`（495 行）；`TextEditOutput`（`text_edit/output.rs`）字段：
`response: WidgetAtomResponse`（可 `.response` 拿 `egui::Response`，`TextEditOutput.response.response`）、`galley: Arc<Galley>`、`galley_pos: Pos2`、`text_clip_rect: Rect`、`state: TextEditState`、`cursor_range: Option<CCursorRange>`。也可以当 `Widget` 用：`ui.add(edit)` 返回普通 `egui::Response`。

**Enter 换行 vs Enter 发送（核心）**：
- TextEdit 内部处理 `Event::Key { key, pressed: true, modifiers, .. }` 时用 `*key == return_key.logical_key && modifiers.matches_logically(return_key.modifiers)`（`builder.rs:1343-1358`）。`matches_logically` 只要求 pattern 里的修饰键被按下，**忽略事件里多出来的 Shift/Alt**（`modifiers.rs:211-220`）。默认 `return_key = Some(KeyboardShortcut::new(Modifiers::NONE, Key::Enter))`（`builder.rs:167`），因此 **Shift+Enter 也会被当成 return_key 插入 `\n`**。
- 想做到「Enter 发送、Shift+Enter 换行」：把 TextEdit 的 `return_key` 改成只匹配 Shift+Enter，让 TextEdit 只负责 Shift+Enter 换行；然后在**绘制 TextEdit 之前**，从 `InputState.events` 中移除「不带 Shift 的 Enter」，避免它再被 TextEdit 处理。发送判断放在 TextEdit 之后（这样如果用户用输入法/粘贴改了 `draft`，拿到的是最新文本）：

```rust
// 必须在 ui.add(TextEdit...) 之前执行！
let send_now = ui.input_mut(|i| {
    let before = i.events.len();
    i.events.retain(|ev| {
        !matches!(
            ev,
            egui::Event::Key {
                key: egui::Key::Enter,
                pressed: true,
                modifiers,
                ..
            } if !modifiers.shift
        )
    });
    i.events.len() != before
});

let edit = egui::TextEdit::multiline(&mut self.draft)
    .desired_rows(2)
    .desired_width(f32::INFINITY)
    .lock_focus(false)
    .return_key(egui::KeyboardShortcut::new(egui::Modifiers::SHIFT, egui::Key::Enter))
    .hint_text("输入消息，Enter 发送，Shift+Enter 换行");
let resp = ui.add(edit);

let clicked_send = ui.button(RichText::new("发送").strong()).clicked();
if send_now || clicked_send {
    let text = self.draft.trim().to_owned();
    if !text.is_empty() {
        self.messages.push(text);
        self.draft.clear();
    }
}
```

要点/坑：
- 不能用 `ui.input(|i| i.key_pressed(Key::Enter))` 判定，因为它对 Shift+Enter 也返回 true（`input_state/mod.rs:767-785` 只匹配 key 与 pressed）。
- 也不建议直接 `i.consume_key(Modifiers::NONE, Key::Enter)` 来「吃掉」Enter：`consume_key` 走 `matches_logically`（`input_state/mod.rs:703-745`），会把 Shift+Enter 也一并吃掉，TextEdit 就收不到换行了。
- 手动 `retain` 时只删 `pressed: true` 且 `!modifiers.shift` 的 Enter；`Event::Text("\n")` 不会由 Enter 产生（`event.rs:47-50` 注释：按 Enter 只发 `Key::Enter` 不发 `Text`）。
- 接收端如果不要求 Enter 发送，仅用默认 TextEdit 即可（Enter 与 Shift+Enter 都换行）。`Key::Enter` 的大小写是 `egui::Key::Enter`；回车键名是 `Key::Enter`，不是 `Key::Return`。
- 想在输入框聚焦时仍响应全局快捷键（如 Ctrl+Enter 发送、Esc 取消）：用 `ui.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter)))` 或在 `consume_key` 之前自己匹配 `Event::Key`；同样注意 `matches_logically`。

### 1.7 输入事件：`ctx.input(|i| ...)` / `Event` / `Modifiers`

`Context::input<R>(&self, reader: impl FnOnce(&InputState) -> R) -> R`（`context.rs:1280`）；`input_mut` 用于消费事件（`context.rs:1292`）。`Ui` 也有 `ui.input` / `ui.input_mut`。

`Event`（`egui/src/data/input/event.rs`；已编译验证字段读写）：

```rust
pub enum Event {
    Copy,
    Cut,
    Paste(String),
    PasteImage(Arc<ColorImage>),
    MiddleClickPaste { pos: Pos2, text: String },
    Text(String),                 // 文本输入（中文输入法上屏、普通字符）；按 Enter 不会发 Text
    Key {
        key: Key,                 // 逻辑键
        physical_key: Option<Key>,
        pressed: bool,
        repeat: bool,
        modifiers: Modifiers,
    },
    ModifiersChanged(Modifiers),
    PointerMoved(Pos2),
    MouseMoved(Vec2),
    PointerButton { pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers },
    PointerGone,
    Zoom(f32),
    Rotate(f32),
    Ime(ImeEvent),
    Touch { device_id: TouchDeviceId, id: TouchId, phase: TouchPhase, pos: Pos2, force: Option<f32> },
    MouseWheel { unit: MouseWheelUnit, delta: Vec2, phase: TouchPhase, source: MouseWheelSource, modifiers: Modifiers },
    WindowFocused(bool),
    AccessKitActionRequest(accesskit::ActionRequest),
    // ...
}
```

`Modifiers` 字段（`modifiers.rs:19-38`）：`pub alt: bool, pub ctrl: bool, pub shift: bool, pub mac_cmd: bool, pub command: bool`。
- 常用常量：`Modifiers::NONE / ALT / CTRL / SHIFT / MAC_CMD / COMMAND`；`Modifiers::COMMAND` 在 macOS 上是 ⌘，在 Windows 上是 Ctrl（跨平台快捷键用它）。
- `modifiers.matches_logically(pattern)` 忽略事件中多余的 Shift/Alt；`matches_exact(pattern)` 要求 Shift/Alt 完全一致；`contains(query)`。要精确判断「仅 Shift+Enter」建议直接看 `modifiers.shift`。
- 读取方式示例（已编译验证）：

```rust
ui.input(|i| {
    for ev in &i.events {
        match ev {
            egui::Event::Key { key: egui::Key::F1, pressed: true, modifiers, .. } if modifiers.ctrl => { /* ... */ }
            egui::Event::Text(t) => { /* 用于自定义输入框 / 快捷键字符 */ let _ = t; }
            _ => {}
        }
    }
    if i.key_pressed(egui::Key::Escape) { ctx.request_repaint(); }
});
```

- `i.key_pressed(Key)` / `i.key_down(Key)` / `i.key_released(Key)` / `i.num_presses(Key)`、`i.consume_key(mods, key)`、`i.consume_shortcut(&KeyboardShortcut)`——均已存在。
- `KeyboardShortcut { pub modifiers: Modifiers, pub logical_key: Key }`，`KeyboardShortcut::new(modifiers, key)` 是 `const fn`（`keyboard_shortcut.rs:11-23`）。`egui::Key` 常见变体：`Enter, Escape, Tab, Space, Backspace, Delete, Insert, Home, End, PageUp, PageDown, ArrowUp/Down/Left/Right, F1..F35`；字母 `A..Z`、数字 `Num0..Num9` 也在 `egui::Key` 上（注意与 enigo 的 Key 不是同一个类型，enigo 的字母只在 Windows 有）。

### 1.8 字体：自带中文字体（FontDefinitions / FontData）

来源：`epaint/src/text/font_definitions.rs:18-60,111-193`、`font_data.rs:7-46`、`font_id.rs:59-80`、`egui/src/context.rs:2513-2571`。

- `FontDefinitions.font_data: BTreeMap<String, std::sync::Arc<FontData>>`
- `FontDefinitions.families: BTreeMap<FontFamily, Vec<String>>`
- `FontFamily` 变体：`Proportional`（默认）、`Monospace`、`Name(Arc<str>)`。
- `FontData::from_static(&'static [u8]) -> FontData`；`FontData::from_owned(Vec<u8>) -> FontData`；`FontData::from_blob(Arc<dyn AsRef<[u8]> + Send + Sync>, index: u32)`；支持 `.ttf` / `.otf`。**必须 `Arc::new(...)` 再 insert**（0.38 的字段值是 `Arc<FontData>`，不是裸 `FontData`）。
- 添加字体：`ctx.set_fonts(fonts)` 整体替换；或 `ctx.add_font(FontInsert::new(name, FontData, vec![InsertFontFamily { family, priority }]))`（0.38 新 API）。`set_fonts` 会覆盖已有字体，但「这些字体优先于系统 fallback」；系统 fallback 仍生效（`context.rs:2523`）。

```rust
use std::sync::Arc;
use egui::{FontData, FontDefinitions, FontFamily};

fn install_cjk_font(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default(); // 含 Ubuntu-Light/Hack/egui-icons

    // 字体文件要提交进仓库，例如 assets/NotoSansSC-Regular.otf
    fonts.font_data.insert(
        "cjk".to_owned(),
        Arc::new(FontData::from_static(include_bytes!("../assets/NotoSansSC-Regular.otf"))),
    );

    // 放到 Proportional 的首位（最高优先级）——中文 UI 主字体
    fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .unwrap()
        .insert(0, "cjk".to_owned());

    // Monospace 里作为最后一个 fallback（拉丁字符仍用 Hack，中文回退到 cjk）
    fonts
        .families
        .get_mut(&FontFamily::Monospace)
        .unwrap()
        .push("cjk".to_owned());

    ctx.set_fonts(fonts);
}
```

在 `LanLinkApp::new(cc)` 里调用 `install_cjk_font(&cc.egui_ctx)`（已编译验证：同样代码只把 `include_bytes!` 指向占位文件，类型/借用/字段全部通过）。
如果字体文件是运行时读的：`FontData::from_owned(std::fs::read(path)?)`，`name` 可自定义。
**懒加载系统字体**：eframe 默认 features 含 `system_fonts`，`NativeOptions::system_font_fallback` 默认 `true`，`epi_integration.rs:261-265` 会 `egui_ctx.add_font_provider(Arc::new(egui_system_font_provider::SystemFontProvider::new()))`；因此即使不装自定义字体，Windows 的微软雅黑 / macOS 的苹方通常也能按需回退显示中文。但为了两台机器观感一致、避免某些字重/字符缺失，仍建议打包一个 CJK 字体；若打包了完整字体可把 `system_font_fallback` 关掉以保证确定性。`FontDefinitions::default()` 的默认字体只含拉丁/西里尔，**不**含 CJK。

### 1.9 常用控件与样式（Button / RichText / Frame / Margin / CornerRadius）

**Button**（`widgets/button.rs:60-317`）：

```rust
Button::new(atoms: impl IntoAtoms<'a>) -> Self
Button::selectable(selected: bool, atoms: impl IntoAtoms<'a>) -> Self
// 链式：
.fill(impl Into<Color32>)
.stroke(impl Into<Stroke>)
.corner_radius(impl Into<CornerRadius>)     // 新名字；旧的 .rounding() 已无
.min_size(Vec2)
.small()
.selected(bool)
.frame(bool) / .frame_when_inactive(bool)
.wrap_mode(TextWrapMode) / .wrap() / .truncate()
.shortcut_text(impl IntoAtoms<'a>) / .left_text(...) / .right_text(...)
```

`ui.button(atoms: impl IntoAtoms<'a>) -> Response`（`ui.rs:2097`）与 `ui.small_button(...)`；`ui.add(Button::new("发送").fill(Color32::from_rgb(56, 132, 255)).corner_radius(8))`。`impl IntoAtoms` 接受 `&str`、`String`、`RichText`、`Image`、`(Image, "文字")` 等（`atomics/atom_kind.rs:246-253` 对 `T: Into<WidgetText>` 的 blanket impl）。已编译验证 `ui.button("设置")`、`ui.button(RichText::new("发送").strong())`。
另外：`ui.selectable_label(checked, text)`、`ui.selectable_value(&mut value, value, text)`、`ui.checkbox(&mut bool, text)`、`ui.radio_value(...)`、`ui.add_enabled(bool, widget)`、`ui.add_sized(size, widget)`、`ui.link("...")`、`ui.hyperlink(url)`、`ui.separator()`。

**RichText**（`widget_text.rs:128-330`）：

```rust
RichText::new(impl Into<String>) -> RichText
    .size(f32)
    .color(impl Into<Color32>)
    .strong() / .weak() / .italics() / .underline() / .strikethrough()
    .monospace() / .heading() / .small() / .code()
    .background_color(impl Into<Color32>)
    .family(FontFamily) / .font(FontId) / .text_style(TextStyle)
```
`ui.label(impl Into<WidgetText>)`、`ui.heading(impl Into<RichText>)`、`ui.monospace(impl Into<RichText>)`。`RichText` 也直接实现 `IntoAtoms`，可传给 `ui.button()`。

**Frame**（`containers/frame.rs:156-445`）：

```rust
Frame::new()              // = Frame::NONE（无填充/无边框/无 margin）
Frame::NONE
Frame::group(&Style)
Frame::central_panel(&Style)
Frame::window(&Style)
Frame::side_top_panel(&Style)
Frame::canvas(&Style) / Frame::dark_canvas(&Style)
// 链式：
.inner_margin(impl Into<Margin>)
.outer_margin(impl Into<Margin>)
.fill(Color32)
.stroke(impl Into<Stroke>)
.corner_radius(impl Into<CornerRadius>)
.shadow(Shadow)
.multiply_with_opacity(f32)
.show(ui, |ui| { ... }) -> InnerResponse<R>      // 注意 .show 吃 &mut Ui
```

旧的 `Frame::none()` 与 `.rounding()` 在源码里已不存在（grep 无结果）；用 `Frame::NONE`/`Frame::new()` 与 `.corner_radius(...)`。
`Stroke::new(width: f32, color: impl Into<Color32>)`（`epaint/src/stroke.rs:26`）。

**Margin**（`epaint/src/margin.rs:15-143`）：字段是 `i8`：`pub left: i8, pub right: i8, pub top: i8, pub bottom: i8`。构造函数：`Margin::ZERO`、`Margin::same(margin: i8)`、`Margin::symmetric(x: i8, y: i8)`；`From<i8>`、`From<[i8; 2]>`、`From<f32>`、`From<Vec2>` 也可。即 `Margin::symmetric(12, 8)` 是整数，想传浮点写 `Margin::from(Vec2::new(12.0, 8.0))` 或 `[12.0, 8.0].into()`。

**CornerRadius**（`epaint/src/corner_radius.rs:13-45`）：字段是 `u8`：`pub nw: u8, pub ne: u8, pub sw: u8, pub se: u8`，`Default = ZERO`。`CornerRadius::ZERO`、`CornerRadius::same(radius: u8)`；`From<u8>`、`From<f32>`。所以 `.corner_radius(8)`（整数推断为 u8）或 `.corner_radius(8.0)` 都可以；`CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 }` 也行。

**颜色**：`Color32::from_rgb(r,g,b)`、`Color32::from_rgba_unmultiplied(r,g,b,a)`、`Color32::WHITE`/`BLACK`/`TRANSPARENT` 等（`ecolor` 重导出为 `egui::Color32`）。

**其他常用 `Ui` 方法**（`ui.rs`）：`ui.heading`, `ui.label`, `ui.monospace`, `ui.horizontal(|ui| ...) -> InnerResponse<R>`, `ui.horizontal_wrapped`, `ui.vertical`, `ui.group`, `ui.scope`, `ui.separator()`, `ui.add_space(f32)`, `ui.allocate_ui`, `ui.set_width/set_height/set_min_size`, `ui.available_width()/available_size()/available_height()`, `ui.take_available_space()`, `ui.columns(n, |cols| ...)`, `ui.ctx() -> &Context`, `ui.input(|i| ...)`, `ui.input_mut(|i| ...)`。

### 1.10 纹理与图像：ColorImage / load_texture / TextureHandle::set

来源：`epaint/src/image.rs:54-148`、`epaint/src/texture_handle.rs:57-110`、`egui/src/context.rs:2833-2870, 2896-2920`。

```rust
// ColorImage 字段是私有的，只能用构造器：
ColorImage::new(resolution: [usize; 2], pixels: Vec<Color32>)              // 长度不符会 panic
ColorImage::filled(resolution: [usize; 2], color: Color32)
ColorImage::from_rgba_unmultiplied(resolution: [usize; 2], rgba: &[u8])    // 长度必须 = w*h*4，否则 panic
ColorImage::from_rgba_premultiplied(resolution: [usize; 2], rgba: &[u8])
ColorImage::from_gray(resolution: [usize; 2], gray: &[u8])
// 访问：.width() .height() .size() .resolution() .pixels() .pixels_mut() .as_raw() .as_raw_mut()

// 上传 / 新建（Context 方法；返回的 handle 可 Clone、可长期保存在 App 状态里）
ctx.load_texture(
    name: impl Into<String>,
    image: impl Into<ImageData>,      // ColorImage 实现了 Into<ImageData>
    options: egui::TextureOptions,    // TextureOptions::{LINEAR, NEAREST, LINEAR_REPEAT, NEAREST_REPEAT, LINEAR_MIRRORED_REPEAT, NEAREST_MIRRORED_REPEAT}
) -> egui::TextureHandle;             // context.rs:2833

// 更新已有纹理（注意 &mut self；TextureHandle 内部是 Arc 共享，但 set 要可变借用）
impl TextureHandle {
    pub fn id(&self) -> TextureId;
    pub fn set(&mut self, image: impl Into<ImageData>, options: TextureOptions);
    pub fn set_partial(&mut self, pos: [usize; 2], image: impl Into<ImageData>, options: TextureOptions);
    pub fn resolution(&self) -> [usize; 2];        // 旧 size() 已 #[deprecated]
    pub fn resolution_vec2(&self) -> Vec2;         // 旧 size_vec2() 已 #[deprecated]
}
```

**xcap 截图 → egui 纹理**（推荐；`rgba_to_color_image` 已编译验证）：

```rust
fn rgba_to_color_image(img: &image::RgbaImage) -> egui::ColorImage {
    let (w, h) = img.dimensions();
    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw())
}

// 在捕获线程得到 RgbaImage 后（注意 xcap::Monitor 不能跨线程，见 3.5）：
let color = rgba_to_color_image(&rgba);
match tex {
    Some(t) => t.set(color, egui::TextureOptions::LINEAR),
    None => tex = Some(ctx.load_texture("remote-screen", color, egui::TextureOptions::LINEAR)),
}
```

展示：`ui.add(egui::Image::from_texture(&*tex).max_width(320.0))` 或 `ui.image((tex.id(), tex.resolution_vec2()))`（`(TextureId, Vec2)` 实现 `Into<ImageSource>`；`Image::from_texture(impl Into<SizedTexture>)` 也接受 `&TextureHandle`，已编译验证 `Image::from_texture(&*tex)`）。**每次 `tex.set(...)` 后如果没别的重绘触发，要 `ctx.request_repaint()`**（通常来自网络/捕获线程的唤醒本就需要它）。`ctx.load_texture_cached(name, id, image, options)`（`context.rs:2871`）适合每帧生成的图，自动按 id 缓存；对每帧变化的远程画面直接用 `TextureHandle::set` 更直观。

> 性能提示：`ColorImage::from_rgba_unmultiplied` 会逐像素转 `Color32`（一次分配）；远程画面 1080p 每帧约 8MB 级拷贝，5–15 fps 可接受。纹理尺寸必须 ≤ `i.max_texture_side`（`load_texture` 里有 debug_assert）。如分辨率超过 GPU 限制，先在 `image` 侧缩放。

### 1.11 ViewportCommand / 重绘 / 剪贴板 / 拖放

**ViewportCommand**（`egui/src/viewport.rs:1085-1195`，`egui::ViewportCommand`，路径也可是 `eframe::egui::ViewportCommand`）：

```rust
pub enum ViewportCommand {
    Close,
    CancelClose,
    Title(String),
    Transparent(bool),
    Visible(bool),
    StartDrag,
    OuterPosition(Pos2),
    InnerSize(Vec2),
    MinInnerSize(Vec2),
    MaxInnerSize(Vec2),
    Resizable(bool),
    Minimized(bool),
    Maximized(bool),
    Fullscreen(bool),
    Decorations(bool),
    WindowLevel(WindowLevel),          // 没有 AlwaysOnTop 变体！
    Icon(Option<Arc<IconData>>),
    Focus,                             // 置前并抢输入焦点（native；Wayland 无效；最小化/不可见时无效）
    RequestUserAttention(UserAttentionType),
    SetTheme(SystemTheme),
    CursorPosition(Pos2),
    CursorVisible(bool),
    MousePassthrough(bool),
    Screenshot(ScreenshotCallback),
    RequestCopy, RequestPaste, RequestCut,
    // ...
}
pub enum WindowLevel { #[default] Normal, AlwaysOnBottom, AlwaysOnTop }  // viewport.rs:969-980，egui::WindowLevel
```

发送（`context.rs:4585-4587`）：`ctx.send_viewport_cmd(cmd: ViewportCommand)`，无返回值；命令在下一帧由 eframe 应用，内部会 `request_repaint`。已编译验证：

```rust
ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
ctx.send_viewport_cmd(egui::ViewportCommand::Close);
ctx.send_viewport_cmd(egui::ViewportCommand::Title("LanLink - 已连接".to_owned()));
ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280.0, 800.0)));
// 动态置顶/取消置顶：
ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
    if always_on_top { egui::WindowLevel::AlwaysOnTop } else { egui::WindowLevel::Normal },
));
```

**重绘**（`context.rs:2147, 2198`）：`ctx.request_repaint()`、`ctx.request_repaint_after(std::time::Duration)`、`ctx.request_repaint_after_secs(f32)`；`Context` 是 `Send + Sync + Clone`（已编译断言验证），可从网络/捕获线程 clone 后调用唤醒 UI。`request_repaint` 是合并的（一帧只触发一次）。

**剪贴板**（`context.rs:2009-2025`）：`ctx.copy_text(text: String)`（无返回值，发 `OutputCommand::CopyText`）；`ctx.copy_image(image: ColorImage)`、`ctx.open_url(OpenUrl::same_tab(...))`。读取系统剪贴板文本由 TextEdit 自己消费 `Event::Paste(String)` 完成；若要自己监听，`i.events` 里匹配 `Event::Paste(text)` / `Event::Copy`。`eframe` 默认 `clipboard` feature 打开、`NativeOptions::clipboard_shortcuts: true` 默认（把 Ctrl/Cmd+C/V/X 转成 Event::Copy/Paste/Cut；若设 false 则作为普通 Key 事件到达）。已编译验证 `ctx.copy_text(m.clone())`。

**拖放文件**（`data/input/raw_input.rs:63-81`、`dropped_file.rs`、`hovered_file.rs`）——0.38 是 breaking 变更：`DroppedFile` 变成了 **trait**：

```rust
pub struct RawInput {
    pub hovered_files: Vec<HoveredFile>,          // HoveredFile { path: Option<PathBuf>, mime: String }
    pub dropped_files: Vec<DroppedFileHandle>,    // = Vec<Arc<dyn DroppedFile + Send + Sync>>
    // ...
}
pub trait DroppedFile: Debug {
    fn path(&self) -> &Path;                      // 原生平台是绝对路径
    fn bytes(&self) -> Result<Vec<u8>, String>;   // 非 wasm
    // wasm: fn bytes_async(&self) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, String>> + '_>>;
}
```

```rust
// 推荐：先 clone 出 Arc 列表，释放 input 锁后再读文件（bytes() 会做磁盘 IO）
let dropped: Vec<egui::DroppedFileHandle> = ctx.input(|i| i.raw.dropped_files.clone());
for file in dropped {
    let path = file.path().to_path_buf();          // PathBuf
    match file.bytes() {                           // Result<Vec<u8>, String>
        Ok(bytes) => { /* 例如 image::load_from_memory(&bytes) */ }
        Err(err) => { /* 读取失败 */ }
    }
}
// 悬停高亮（拖动经过窗口时）：
let hovering: bool = ctx.input(|i| !i.raw.hovered_files.is_empty());
```

已编译验证 `handle.path()`、`handle.bytes()`、`i.raw.dropped_files.clone()`、`i.raw.hovered_files.clone()`。`i.raw.dropped_files` 每帧只包含「本帧落下」的文件；`HoveredFile.path` 是 `Option<PathBuf>`（Windows 上有效；web 上可能 None/mime）。在 Windows 上若 `ViewportBuilder::with_drag_and_drop(false)`，`dropped_files` 永远为空；默认是开启的。旧版 `DroppedFile { path: Option<PathBuf>, .. }` 字段访问写法在 0.38 不能用了（trait 对象没有字段）。

### 1.12 eframe/egui 踩坑清单

1. `impl eframe::App` 写 `fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame)`，不是 `update`；从 `ui.ctx()` 取 `Context`。根 `Ui` 没有居中/边距/背景，`CentralPanel::default()` 补上。
2. 旧教程里的 `egui::SidePanel::left("x").show(ctx, ...)`、`TopBottomPanel::top("x").show(ctx, ...)`、`CentralPanel::default().show(ctx, ...)`、`App::update` 一律不适用 0.38；改成 `Panel::left("x").show(ui, ...)`、`CentralPanel::default().show(ui, ...)`。`Panel` 的 id 是必需的 `id_salt`。
3. 默认 feature 拉的是 `wgpu`（编译耗时/首次启动略重，但本机 1m31s `cargo check` 成功）；不要按老经验假定是 glow。用 glow 要 `default-features = false` 并补齐 `default_fonts`/`clipboard` 等，再设 `Renderer::Glow`。
4. `Margin` 是 `i8`、`CornerRadius` 是 `u8`；旧代码里的 `.rounding(8.0)` / `Frame::none()` / `Margin::same(8.0)` 需要改。`.corner_radius(8)` 在 `impl Into<CornerRadius>` 参数上可直接用整数/浮点字面量（`From<u8>`/`From<f32>`）。
5. `TextureHandle::size()`/`size_vec2()` 会触发 deprecation warning，改 `resolution()`/`resolution_vec2()`；`set` 要 `&mut TextureHandle`（所以 App 字段存 `Option<TextureHandle>` 并 `as_mut()`）。
6. 中文字体：`font_data` 值是 `Arc<FontData>`；`FontFamily::Proportional` 是 enum 变体不是字符串；`families` 用 `.get_mut(...).unwrap().insert(0, "cjk".to_owned())`。不装字体时依赖 `system_fonts` 自动回退，但别把 `system_font_fallback` 误设为 `false`。
7. Enter 发送/Shift+Enter 换行：改 `.return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter))`，并在 TextEdit **之前** `retain` 掉无 Shift 的 Enter；`key_pressed(Key::Enter)` 和 `consume_key(Modifiers::NONE, Key::Enter)` 都会把 Shift+Enter 算进去（`matches_logically` 忽略多余 Shift/Alt）。
8. `ViewportCommand` 没有 `AlwaysOnTop(bool)`；用 `ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop)`；`ViewportBuilder::with_always_on_top()` 也不带参数。
9. 拖放的 `DroppedFile` 是 trait；用 `handle.path()` 与 `handle.bytes()`，不要按旧字段访问。
10. `App::on_exit` 签名随 `glow` feature 二选一；默认 wgpu 下是无参版本。
11. `Window`/`Modal` 仍吃 `&Context`（`ui.ctx()`），`Panel`/`CentralPanel`/`ScrollArea`/`Frame` 吃 `&mut Ui`；不要混。
12. `egui::Context::run_ui(&self, new_input, |ui| ...)` 与 `eframe::run_ui_native` 是 0.38 的新入口（headless/轻量用），不是旧版 `run_simple_native`。

---

## 2. snow 0.10.3（Noise 协议，纯 Rust）

来源：`snow-0.10.3/Cargo.toml`、`src/{lib.rs,builder.rs,handshakestate.rs,transportstate.rs,error.rs,constants.rs}`、`examples/simple.rs`、`README.md`。
文档：<https://docs.rs/snow/0.10.3/snow/>。

### 2.1 feature 与「是否纯 Rust」

`Cargo.toml:48-126`：

```toml
[features]
default = ["default-resolver", "default-resolver-crypto", "std"]
default-resolver-crypto = [
    "use-aes-gcm", "use-chacha20poly1305", "use-blake2", "use-sha2",
    "use-curve25519", "use-getrandom",
]
ring-accelerated = ["ring-resolver", "default-resolver", "use-blake2", "use-curve25519"]
```

- **默认 feature 就够用**：`snow = "0.10.3"`，不需要开任何 feature，不需要 `ring`，也没有 C 编译器依赖。默认 crypto resolver 是 RustCrypto 系（`aes-gcm 0.11`、`chacha20poly1305 0.11`、`blake2 0.11`、`sha2 0.11`、`curve25519-dalek 5.1`、`getrandom 0.4`），`Cargo.toml` 里 `[lints.rust] unsafe_code = "forbid"`，README 明确写 "by default it chooses select, artisanal pure-Rust implementations"。**结论：纯 Rust**。
- `ring-accelerated`（opt-in）才引入 `ring 0.17`（C/汇编）；`ring-resolver` 只加 ring 模块。`default-resolver` 负责启用 `Builder::new` 的 RustCrypto 默认 resolver 实现（`builder.rs:77-95` 的 `cfg` 条件）。
- 其他可选 feature：`use-p256`、`use-blake3`、`xchachapoly`、`hfs`（PQ KEM）、`pqclean_kyber1024`、`risky-raw-split`、`serde` 等，LanLink 不需要。MSRV 1.87，edition 2024。

### 2.2 关键类型与签名（`builder.rs` / `handshakestate.rs` / `transportstate.rs`）

```rust
use snow::{Builder, HandshakeState, Keypair, TransportState, Error};
use snow::params::NoiseParams;

pub struct Keypair { pub private: Vec<u8>, pub public: Vec<u8> }   // builder.rs:25-30；X25519 各 32 字节

impl<'builder> Builder<'builder> {
    pub fn new(params: NoiseParams) -> Self;                         // 接受 owned NoiseParams，不是 &！
    pub fn psk(self, location: u8, key: &'builder [u8; 32]) -> Result<Self, Error>;
    pub fn local_private_key(self, key: &'builder [u8]) -> Result<Self, Error>;   // 借 key 的生命周期
    pub fn remote_public_key(self, pub_key: &'builder [u8]) -> Result<Self, Error>;
    pub fn prologue(self, key: &'builder [u8]) -> Result<Self, Error>;
    pub fn generate_keypair(&self) -> Result<Keypair, Error>;        // 注意是 &self；返回 owned Vec
    pub fn build_initiator(self) -> Result<HandshakeState, Error>;
    pub fn build_responder(self) -> Result<HandshakeState, Error>;
}

impl HandshakeState {
    pub fn write_message(&mut self, payload: &[u8], message: &mut [u8]) -> Result<usize, Error>;
    pub fn read_message(&mut self, message: &[u8], payload: &mut [u8]) -> Result<usize, Error>;
    pub fn get_remote_static(&self) -> Option<&[u8]>;
    pub fn get_handshake_hash(&self) -> &[u8];
    pub fn is_initiator(&self) -> bool;
    pub fn is_handshake_finished(&self) -> bool;
    pub fn is_my_turn(&self) -> bool;
    pub fn into_transport_mode(self) -> Result<TransportState, Error>;
}

impl TransportState {
    pub fn write_message(&mut self, payload: &[u8], message: &mut [u8]) -> Result<usize, Error>;
    pub fn read_message(&mut self, message: &[u8], payload: &mut [u8]) -> Result<usize, Error>;
    pub fn write_message_with_additional_data(&mut self, authtext: &[u8], plaintext: &[u8], message: &mut [u8]) -> Result<usize, Error>;
    pub fn read_message_with_additional_data(&mut self, authtext: &[u8], plaintext: &[u8], payload: &mut [u8]) -> Result<usize, Error>;
    pub fn get_remote_static(&self) -> Option<&[u8]>;
    pub fn is_initiator(&self) -> bool;
    // rekey_outgoing() / rekey_incoming() / set_receiving_nonce(u64) / receiving_nonce() / sending_nonce()
}
```

`NoiseParams` 的 `FromStr`：`"Noise_XX_25519_ChaChaPoly_BLAKE2s".parse::<NoiseParams>()?`（`snow::params::NoiseParams` 实现了 `FromStr`；`params.clone()` 可用，它实现了 `Clone`）。`Builder::new(params)` 接 owned 值，所以从 `LazyLock<NoiseParams>` 取时要 `.clone()`。
错误统一是 `snow::Error`（`#[non_exhaustive]`，`error.rs:18-48`）：`Error::Input` 表示缓冲区不够/消息超长等输入问题；`Error::State(StateProblem)` 表示状态机问题（还没轮到写/读、握手未完成、nonce 耗尽等）；`Error::Decrypt` 表示认证失败或 AD 不匹配；另有 `Error::Init(InitStage)`、`Error::Prereq(Prerequisite)` 等。

### 2.3 XX 握手：双方完整顺序（已编译验证 + 运行 probe）

`Noise_XX_25519_ChaChaPoly_BLAKE2s` 的 token 序列（`params/patterns.rs:351`）：`-> e`，`<- e, ee, s, es`，`-> s, se`。实测（空 payload）：msg1 = 32 B，msg2 = 96 B，msg3 = 64 B；带 payload 时 msg1 = 32 + p1，msg2 = 96 + p2，msg3 = 64 + p3（msg2/msg3 的 payload 加密并带 16B tag，msg1 的 payload 明文）。**XX 的双方都必须在 build 前调 `.local_private_key(...)`**（`params/patterns.rs:136-142`、`builder.rs:209-215`），并且**双方都不需要**预先知道对方公钥。

下面两段分别是 initiator 和 responder，按顺序执行即可（`send_msg`/`recv_msg` 代表你底层的收发；认证/加密都已由 snow 处理）：

```rust
use snow::{Builder, HandshakeState, TransportState};
use snow::params::NoiseParams;

const NOISE_XX: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";

fn params() -> NoiseParams {
    NOISE_XX.parse().expect("valid Noise params")   // 或 "...".parse::<NoiseParams>().unwrap()
}

/// 每台设备长期身份密钥。首次运行生成并持久化 private/public（32B/32B）。
fn generate_identity() -> snow::Keypair {
    Builder::new(params()).generate_keypair().expect("getrandom failed")
}

// ===== 发起方（例如主动连接的客户端） =====
async fn run_initiator(
    static_private: &[u8],                       // 自己的长期私钥，32 字节
    mut send_msg: impl FnMut(Vec<u8>) -> std::io::Result<()>,
    mut recv_msg: impl FnMut() -> std::io::Result<Vec<u8>>,
) -> Result<(TransportState, [u8; 32]), Box<dyn std::error::Error>> {
    let mut hs: HandshakeState = Builder::new(params())
        .local_private_key(static_private)?
        .build_initiator()?;

    let mut out = vec![0u8; 65535];
    let mut plain = vec![0u8; 65535];

    // -> e
    let n = hs.write_message(&[], &mut out)?;
    send_msg(out[..n].to_vec())?;

    // <- e, ee, s, es
    let msg = recv_msg()?;
    hs.read_message(&msg, &mut plain)?;

    // 此时对端静态公钥已知（用于 TOFU 指纹/配对确认）；msg2 里的 payload 在 plain[..m]
    let remote_static: [u8; 32] = hs
        .get_remote_static()
        .ok_or("no remote static key")?
        .try_into()?;

    // -> s, se
    let n = hs.write_message(&[], &mut out)?;
    send_msg(out[..n].to_vec())?;

    let transport = hs.into_transport_mode()?;
    Ok((transport, remote_static))
}

// ===== 响应方（例如监听端） =====
async fn run_responder(
    static_private: &[u8],                       // 自己的长期私钥，32 字节
    mut send_msg: impl FnMut(Vec<u8>) -> std::io::Result<()>,
    mut recv_msg: impl FnMut() -> std::io::Result<Vec<u8>>,
) -> Result<(TransportState, [u8; 32]), Box<dyn std::error::Error>> {
    let mut hs: HandshakeState = Builder::new(params())
        .local_private_key(static_private)?
        .build_responder()?;

    let mut out = vec![0u8; 65535];
    let mut plain = vec![0u8; 65535];

    // <- e
    let msg = recv_msg()?;
    hs.read_message(&msg, &mut plain)?;

    // -> e, ee, s, es
    let n = hs.write_message(&[], &mut out)?;
    send_msg(out[..n].to_vec())?;

    // <- s, se；此时才拿到发起方静态公钥；msg3 的 payload 在 plain[..m]
    let msg = recv_msg()?;
    let m = hs.read_message(&msg, &mut plain)?;
    let _ = m;
    let remote_static: [u8; 32] = hs
        .get_remote_static()
        .ok_or("no remote static key")?
        .try_into()?;

    let transport = hs.into_transport_mode()?;
    Ok((transport, remote_static))
}
```

上面是「分角色」的写法；若想先本地跑通再上网络，可用下面的**自包含双端 demo**（与校验工程里实际编译/运行的版本同构，`cargo run` 通过）：

```rust
fn noise_handshake_demo() -> Result<(), Box<dyn std::error::Error>> {
    let init_static = snow::Builder::new(params()).generate_keypair()?;
    let resp_static = snow::Builder::new(params()).generate_keypair()?;

    let mut initiator = snow::Builder::new(params())
        .local_private_key(&init_static.private)?
        .build_initiator()?;
    let mut responder = snow::Builder::new(params())
        .local_private_key(&resp_static.private)?
        .build_responder()?;

    let mut wire = vec![0u8; 65535];
    let mut plain = vec![0u8; 65535];

    // msg1: initiator -> responder (e)
    let n = initiator.write_message(&[], &mut wire)?;
    assert_eq!(n, 32);
    responder.read_message(&wire[..n], &mut plain)?;
    assert!(responder.get_remote_static().is_none()); // 还没拿到

    // msg2: responder -> initiator (e, ee, s, es)
    let n = responder.write_message(&[], &mut wire)?;
    assert_eq!(n, 96);
    initiator.read_message(&wire[..n], &mut plain)?;
    let rs = initiator.get_remote_static().expect("responder static").to_vec();
    assert_eq!(rs, resp_static.public);

    // msg3: initiator -> responder (s, se)
    let n = initiator.write_message(&[], &mut wire)?;
    assert_eq!(n, 64);
    responder.read_message(&wire[..n], &mut plain)?;
    let rs2 = responder.get_remote_static().expect("initiator static").to_vec();
    assert_eq!(rs2, init_static.public);

    // 握手完成 -> transport mode
    let mut it = initiator.into_transport_mode()?;
    let mut rt = responder.into_transport_mode()?;

    let n = it.write_message(b"hello", &mut wire)?;
    assert_eq!(n, 5 + 16);
    let m = rt.read_message(&wire[..n], &mut plain)?;
    assert_eq!(&plain[..m], b"hello");
    Ok(())
}
```

要点：
- `get_remote_static()`：**initiator 在读完 msg2 后**可用；**responder 在读完 msg3 后**可用（msg1 后为 `None`）。返回的是 32 字节 X25519 公钥切片；`TransportState` 上也能 `get_remote_static()`。可用它做 TOFU：首次连接保存 `remote_static`（或 `get_handshake_hash()` 的 32B BLAKE2s 摘要）作为设备指纹，之后比对；不匹配则拒绝。
- `read_message` 返回的是**解出的 payload 长度**，不是整个消息长度；握手 msg2/msg3 即使 payload 为空也会消耗 16B tag（上面 96/64 已验证）。`write_message` 返回写进 `out` 的密文/消息长度（含 tag）。
- 双方各自 `write_message`/`read_message` 必须严格交替（`my_turn` 状态机；顺序错会得到 `Error::State(StateProblem::NotTurnToWrite / NotTurnToRead / HandshakeAlreadyFinished)`）。
- 握手 payload：msg2/msg3 可携带加密的早期数据（例如设备名/能力列表），用 `write_message(payload, &mut out)` 发送、对应 `read_message(..., &mut plain)` 的返回值读取；msg1 的 payload 是明文，不建议放敏感内容（可放连接随机数）。
- 握手缓冲区统一开 `vec![0u8; 65535]` 最省心；输出超过 `MAXMSGLEN=65535` 或 `message.len()` 会返回 `Error::Input`（`handshakestate.rs:329-333`）。

**接入 TCP / tokio 时的分帧**（示意，未单独编译；逻辑很简单）：Noise 消息本身不带长度，TCP 是字节流，需要自己加长度前缀。snow 官方 example 用 u16 BE 长度（`examples/simple.rs:116-131`），正好覆盖最大 65535：

```rust
async fn write_frame(s: &mut tokio::net::TcpStream, data: &[u8]) -> std::io::Result<()> {
    use tokio::io::AsyncWriteExt;
    let len = u16::try_from(data.len()).map_err(|_| std::io::Error::new(
        std::io::ErrorKind::InvalidInput, "noise frame too large"))?;
    s.write_all(&len.to_be_bytes()).await?;
    s.write_all(data).await
}
async fn read_frame(s: &mut tokio::net::TcpStream) -> std::io::Result<Vec<u8>> {
    use tokio::io::AsyncReadExt;
    let mut len = [0u8; 2];
    s.read_exact(&mut len).await?;
    let mut buf = vec![0u8; u16::from_be_bytes(len) as usize];
    s.read_exact(&mut buf).await?;
    Ok(buf)
}
```

一次握手恰好 3 个帧：`initiator -> responder`（msg1）、`responder -> initiator`（msg2）、`initiator -> responder`（msg3）；之后双方各持 `TransportState`，每帧一个 Noise 消息。注意还有第 4 个可选的「确认帧」由应用层自定；Noise 本身没有显式 finish 消息（initiator 发完 msg3 即完成，responder 读完 msg3 即完成；responder 可以先发加密的 transport 消息，initiator 必须先用 `into_transport_mode()`）。**每条 TCP 连接只做一次握手**；`HandshakeState`/`TransportState` 不能 clone，且所有收发方法都要 `&mut self`（内部有 nonce 状态，没有内部同步）——放同一个任务里独占使用；实测 `TransportState: Send`，可以 move 给别的任务，但不要并发调用。

### 2.4 TransportState：消息长度限制（实测边界）

`transportstate.rs:55-138`、`constants.rs`：

- `TAGLEN = 16`，`MAXMSGLEN = 65535`。
- `write_message(payload, message)`：**payload 最大 65519 字节**（`65535 - 16`）；输出缓冲区 `message.len()` 必须 ≥ `payload.len() + 16` 且 ≤ 65535，否则 `Error::Input`。实测：65519 明文 → `Ok(65535)`；65520 → `Err(Input)`（probe 输出）。
- `read_message(message, payload)`：`message.len()` 必须 ≤ 65535（否则 `Error::Input`）；`message` 至少 16 字节 tag；`payload` 至少要能放下 `message.len() - 16`；返回明文长度 `m`，读 `&payload[..m]`。认证失败/被篡改/重放（nonce 不对）返回 `Error::Decrypt`。
- **每方向一个独立 nonce**；消息必须按顺序、不丢不重地到达。TCP 分帧可保证；若跑在 UDP 上必须自己做可靠有序传输（Noise 不重传）。发送方 nonce 溢出会得到 `Error::State(StateProblem::Exhausted)`（实际到不了）；有 `rekey_outgoing()`/`rekey_incoming()`/`set_receiving_nonce()`。
- **大文件/大帧**：应用层切片，每片 ≤ 65519 字节明文（推荐 32 KiB 或 60_000 B 留余量）。例：`let chunk = 60_000;` 每片密文 = 片长 + 16；接收端按分片序号重组。因为每条 Noise 消息必须按序解密，**不能并行乱序解密**；多路复用/高吞吐可开多条 TCP 连接各做一次 XX（或应用层自己按 channel id 复用一条连接，但解密保持串行）。
- AD 版：`write_message_with_additional_data(authtext, plaintext, message)` / `read_message_with_additional_data(authtext, plaintext, payload)` 参数顺序是 `authtext` 在前；两端 AD 必须一致，否则 `Error::Decrypt`（probe 已验证错 AD → `Err(Decrypt)`）。注意 `read_message_with_additional_data` 的第二个参数在源码里叫 `plaintext`，实际传收到的密文。一般用不带 AD 的版本即可。

### 2.5 snow 踩坑

1. `Builder::new(params)` 要 owned `NoiseParams`；`let p: NoiseParams = "...".parse()?;` 不能省类型标注。
2. `local_private_key(&[u8])` 的切片被 `Builder<'builder>` 借用；若从 `Vec<u8>` 取 `&key.private`，确保 key 活得比 builder 久（`generate_keypair()` 返回的 `Keypair` 绑定到局部变量）。
3. XX 双方都要 `.local_private_key(...)`；不用 `.remote_public_key(...)`（只有 NK/IK 等模式需要）。`Builder::new(...).build_initiator()` 会检查 prerequisite 并返回 `Error::Prereq(LocalPrivateKey)`（`builder.rs:208-215`）。
4. `Keypair.private` 是 `Vec<u8>`，不是 `[u8; 32]`；持久化时存 raw 32 字节即可，**不要**把私钥传给对端或写进日志。`generate_keypair()` 用系统 RNG，无需额外 feature。
5. `into_transport_mode()` 只能在握手完成后调用（太早调用返回 `Error::State(StateProblem::HandshakeNotFinished)`）；调用后原 `HandshakeState` 被消费。
6. 用默认 features 时是纯 Rust；如果哪天为了性能开 `ring-accelerated`，Windows 上需要能编译 ring（通常自带预编译/需要 perl/nasm 视版本），跨平台分发前要实测。
7. `get_remote_static()` 的时机：initiator 读完 msg2、responder 读完 msg3；太早调用是 `None`，不要当成错误。
8. 握手消息必须按序；不要把三条消息并行发。用 tokio 时把 `HandshakeState` 放在同一 task 里顺序 `await` 帧收发。

---

## 3. xcap 0.10.2（屏幕捕获）

来源：`xcap-0.10.2/Cargo.toml`、`src/{lib.rs,monitor.rs,error.rs,macos/capture.rs,macos/impl_monitor.rs,windows/impl_monitor.rs,windows/capture.rs}`、`README.md`、`examples/monitor_capture.rs`。  
文档：<https://docs.rs/xcap/0.10.2/xcap/>。已在本机 Windows（1920x1080，scale=1.0）实际运行捕获 probe。

### 3.1 Cargo features 与平台依赖

`Cargo.toml:36-48, 112-287`：

```toml
[features]
# 没有 default = [...]，默认就是空
image = ["image/default"]   # 打开后 xcap::image 支持全部图片格式（xcap 自身始终启用 image 的 png feature）
wgc   = ["windows/Graphics_Capture", ...]   # Windows 上改用 Windows Graphics Capture；默认是 GDI
```

- 直接 `xcap = "0.10.2"` 即可；`xcap::image` 重新导出了 `image` crate（`lib.rs:27`），且固定为 `image 0.25` + `png` feature。项目里另外写 `image = "0.25.10"` 时 Cargo 会统一成同一版本，`xcap::image::RgbaImage` 与 `image::RgbaImage` 是同一类型。需要 JPEG 编解码时在自己的 `image` 依赖里加 `jpeg` feature（xcap 只保证 png）。
- Windows：`windows 0.62`（GDI / Dxgi / Dwm / Display 等 Win32 feature）；默认截图走 **GDI**（`windows/capture.rs` 的 `capture_monitor` → `gdi::capture_monitor`），只有开 `wgc` feature 才走 WGC。`windows` 8.1+（README 表格）；WGC 本身需要 Windows 10 1903+（微软平台要求，不是 xcap 文档明示）；`wgc` 是可选项，默认 GDI 可用。
- macOS：`objc2 0.6` / `objc2-app-kit 0.3` / `objc2-core-graphics 0.3` / `objc2-core-media` / `objc2-screen-capture-kit 0.3` / `block2` / `dispatch2` 等（`Cargo.toml:165-263`）；`Monitor` 的 `all/from_point/x/y/width/height/capture_image` 走 CoreGraphics（`CGGetActiveDisplayList`、`CGDisplayBounds`、`CGWindowListCreateImage`，`macos/capture.rs:15-46`）。`objc2-screen-capture-kit` 仅用于 HDR/录屏路径。
- Linux 依赖（ashpd/pipewire/libwayshot/xcb…）与本项目无关，但要注意 `cargo` 解析所有 target 依赖；Windows 构建不会编译它们。

### 3.2 关键 API（注意每个 getter 都返回 `XCapResult`）

`monitor.rs:21-122`（**没有 `primary_monitor()`**，`Monitor::all()` + `is_primary()` 自己找）：

```rust
impl Monitor {
    pub fn all() -> XCapResult<Vec<Monitor>>;                 // 22 行
    pub fn from_point(x: i32, y: i32) -> XCapResult<Monitor>; // 31 行；按全局坐标找显示器

    pub fn id(&self) -> XCapResult<u32>;
    pub fn name(&self) -> XCapResult<String>;                 // Windows: "\\.\DISPLAY1"；macOS: "Display #<model>"
    pub fn friendly_name(&self) -> XCapResult<String>;        // 人类可读名（Windows 设备名；macOS 用 NSScreen）
    pub fn x(&self) -> XCapResult<i32>;                       // 全局坐标（虚拟桌面）；主屏通常 (0,0)
    pub fn y(&self) -> XCapResult<i32>;
    pub fn width(&self) -> XCapResult<u32>;                   // 物理像素
    pub fn height(&self) -> XCapResult<u32>;
    pub fn rotation(&self) -> XCapResult<f32>;                // 0/90/180/270
    pub fn scale_factor(&self) -> XCapResult<f32>;            // 1.0 / 1.25 / 2.0 ...
    pub fn frequency(&self) -> XCapResult<f32>;
    pub fn is_primary(&self) -> XCapResult<bool>;
    pub fn is_builtin(&self) -> XCapResult<bool>;

    pub fn capture_image(&self) -> XCapResult<image::RgbaImage>;                  // 92 行
    pub fn capture_region(&self, x: u32, y: u32, width: u32, height: u32)
        -> XCapResult<image::RgbaImage>;                                          // 96 行；x/y 相对该 monitor 左上角
    // #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub fn capture_image_hdr(&self) -> XCapResult<HdrImage>;                      // README: macOS 需 Apple Silicon + macOS 15+
    // 录屏：video_recorder() -> XCapResult<(VideoRecorder, FrameReceiver)>
}
```

返回类型是 **`image::RgbaImage`**（`ImageBuffer<Rgba<u8>, Vec<u8>>`；RGBA 顺序、每通道 8bit、行优先、未预乘 alpha，alpha 通常 255），**不是** `xcap::Image` 之类的自定义结构。`xcap::XCapError`（`error.rs:5-60`，thiserror）变体随平台：通用 `NotSupported / Error(String) / StdSyncPoisonError(String) / InvalidCaptureRegion(String)`；Windows 额外 `WindowsCoreError(windows::core::Error) / Utf16Error / StdSyncMpscRecvTimeoutError`；macOS 额外 `Objc2CoreGraphicsCGError(CGError)`。`pub type XCapResult<T> = Result<T, XCapError>`；`XCapError::new<S: ToString>(err: S)` 可自造字符串错误。它实现了 `std::error::Error`，可 `?` 进 `Box<dyn Error>` 或 `anyhow`。

**尺寸单位（跨平台必读）**：
- Windows：`width()/height()` 来自 `EnumDisplaySettingsW` 的 `dmPelsWidth/dmPelsHeight`，是**物理像素**；本机实测 1920×1080、scale 1.0，`capture_image()` 也是 1920×1080。
- macOS：`width()/height()` 来自 `CGDisplayBounds`（`macos/impl_monitor.rs:157-167`）；而 `scale_factor()` 的实现是 `CGDisplayMode::pixel_width / self.width()`（`macos/impl_monitor.rs:175-181`）。源码这样写说明 macOS 的 `width()` 在 Retina 上很可能是**逻辑点（points）**，`scale_factor()` 才会是 2.0；`capture_image()` 返回的 `RgbaImage` 则可能是 `width*scale × height*scale` 的物理像素（`CGWindowListCreateImage` 按 backing 分辨率出图）。**未在 M1 实机验证**。
- 因此：远程桌面协议里**不要用 `monitor.width()/height()` 来归一化截图坐标**，要以实际 `RgbaImage::dimensions()` 为准（例如发送端按 `frame.width()/frame.height()` 算 `(u, v)`，接收端保证两端屏幕宽高比一致时把 `(u, v)` 映射到 `enigo.main_display()`）。这样即使 macOS 上 `width()`、截图、`enigo.main_display()` 三者单位不一致，也不影响定位。

### 3.3 可直接抄的用法（已编译验证；Windows 实际运行通过）

```rust
use xcap::{Monitor, XCapError, XCapResult};

/// 列出所有显示器（在 UI 线程调用；Monitor 在 Windows 上 !Send，取完裸数据再发给别的线程）
pub fn list_monitors() -> XCapResult<Vec<(u32, String, i32, i32, u32, u32, bool)>> {
    let mut out = Vec::new();
    for m in Monitor::all()? {
        out.push((m.id()?, m.name()?, m.x()?, m.y()?, m.width()?, m.height()?, m.is_primary()?));
    }
    Ok(out)
}

/// xcap 0.10.2 没有 primary_monitor()，这样找主屏
pub fn primary_monitor() -> XCapResult<Monitor> {
    Monitor::all()?
        .into_iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .ok_or_else(|| XCapError::new("no primary monitor"))
}

/// 抓一帧主屏；返回 RgbaImage（与 image 0.25.10 的 RgbaImage 同类型）
pub fn grab_primary() -> Result<image::RgbaImage, XCapError> {
    let m = primary_monitor()?;
    let frame = m.capture_image()?;
    let _ = (m.friendly_name()?, m.scale_factor()?); // 可选信息
    Ok(frame)
}

/// 抓取主屏一块区域（x/y 相对主屏左上角，u32），越界返回 XCapError::InvalidCaptureRegion
pub fn grab_region(x: u32, y: u32, w: u32, h: u32) -> XCapResult<image::RgbaImage> {
    primary_monitor()?.capture_region(x, y, w, h)
}

// 例：存 PNG（xcap 的 image 依赖已启用 png；RgbaImage::save 推断格式）
fn save_probe(frame: &image::RgbaImage) -> Result<(), image::ImageError> {
    frame.save("capture.png")
}
```

本机 probe 实际输出（Windows Server/桌面会话，单一显示器 1920x1080，scale=1.0）：

```
Monitor::all -> 1 monitors in ~0.1ms
id=Ok(65537) name=Ok("\\\\.\\DISPLAY1") friendly=Ok("U24PF20") x=Ok(0) y=Ok(0) w=Ok(1920) h=Ok(1080) scale=Ok(1.0) primary=Ok(true)
默认 GDI:   capture #0 = 396ms（首次含初始化）, #1 = 269ms, #2 = 219ms
xcap/wgc:   capture #0 = 418ms（首次含初始化）, #1 = 100ms, #2 = 100ms
spawn_blocking result: Ok(Ok((1920, 1080)))
```

截图内容是真实桌面（非全黑；抽样平均亮度 181/255，276 种颜色）。**性能结论**：这台机器上默认 GDI 全屏 1080p 只有约 **3.5–4.5 fps**；开启 `wgc` feature 后约 **10 fps**，明显更快。远程桌面如果要流畅，建议：Windows 启用 `xcap = { version = "0.10.2", features = ["wgc"] }`（需 Win10 1903+，要实测目标机），或只 `capture_region` 抓变化区域/降分辨率，再做 JPEG 编码限流（5–15 fps 足够聊天场景的远程桌面）。macOS M1 的帧率未实测。

### 3.4 macOS 权限与版本

- **权限**：需要「屏幕录制」权限（System Settings → Privacy & Security → Screen Recording / 系统设置 → 隐私与安全性 → 屏幕录制），自 macOS 10.15 起对读取其他 App 窗口内容是强制的。未授权时 `capture_image()` 可能返回全黑/只有壁纸或报错（CoreGraphics 不一定返回明确错误；要检查/引导用户授权）。开发时权限通常记在启动它的终端/IDE（如 `cargo run` 的 Terminal/iTerm/VS Code）名下；打包成 `.app` 后记在 LanLink.app 名下；授权后需**重启应用**。列出显示器/获取尺寸通常不需要该权限（`Monitor::all` 只调 `CGGetActiveDisplayList`）。
- **最低版本**：xcap README/Cargo.toml **没有声明**最低 macOS 版本。普通 `capture_image` 用的 `CGWindowListCreateImage` 自 macOS 10.5 起可用，macOS 14 起被标记 deprecated（xcap 0.10.2 仍在使用）；`capture_image_hdr` 需要 Apple Silicon + macOS 15+（README:315，源码 `monitor.rs:100-105`）。M1 满足 Apple Silicon；普通截图不要求 macOS 15。若系统拒绝 deprecated API 或返回空图，再考虑升级方案。录制/视频采集路径使用 ScreenCaptureKit。
- macOS `friendly_name()` 内部 `NSScreen::screens(unsafe { MainThreadMarker::new_unchecked() })`（`macos/impl_monitor.rs:23-48`）——**必须在主线程调用**（或直接避免在 worker 里调用，用 `name()`/`id()`）。`Monitor::all()`、`x/y/width/height/scale_factor/is_primary/capture_image` 只用 CoreGraphics，不在 AppKit 主线程要求内。

### 3.5 线程安全 & 在 `tokio::spawn_blocking` 里反复调用

**实测结论（Windows，cargo check 编译期断言）**：

```text
error[E0277]: `*mut c_void` cannot be sent between threads safely
  --> xcap-0.10.2/src/monitor.rs:11:12  (Monitor 内含 ImplMonitor → HMONITOR(pub *mut c_void))
error[E0277]: `*mut c_void` cannot be shared between threads safely
```

`xcap::Monitor` 在 Windows 上 **不是 `Send`，也不是 `Sync`**（它只 derive 了 `Debug, Clone`；`windows 0.62.2` 的 `HMONITOR` 没有 Send/Sync impl）。因此：
- ❌ 不能先 `Monitor::all()` 再把 `Monitor` move 进 `spawn_blocking` 闭包；❌ 不能把 `Monitor` 放在 async fn 的 `.await` 两侧（future 不再是 Send）；❌ 不能把 `Monitor` 放进 `Arc<Mutex<...>>` 跨线程共享（Mutex<T> 只有 T: Send 才 Send）。
- ✅ **在 `spawn_blocking` 的闭包内部创建、使用、丢弃**（`Monitor::all()` 只要 ~0.1ms，不是瓶颈），只把 `RgbaImage`（Send）返回出来：

```rust
/// 已编译验证，并在本机 Windows 用 tokio 实际运行通过
async fn grab_frame() -> Result<image::RgbaImage, String> {
    tokio::task::spawn_blocking(|| -> Result<image::RgbaImage, String> {
        // Monitor 在这个阻塞线程里创建/使用/销毁：满足 !Send 约束
        let monitor = xcap::Monitor::all()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .ok_or_else(|| "no primary monitor".to_owned())?;
        monitor.capture_image().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())? // JoinError
}
```

- 若要在多个帧之间保持「同一个显示器」：把 `monitor.id()`（u32）作为普通数据保存；每次 `spawn_blocking` 里重新 `Monitor::all()` 后按 `m.id() == id` 取（`id()` 在 Windows 是持久 HMONITOR 值，macOS 是 CGDirectDisplayID）。不要试图跨线程持有 `Monitor`。
- 反复调用完全没问题：每次 `capture_image()` 分配一个新的 `RgbaImage`，没有全局锁；但**不要并发多线程同时抓同一个屏**（GDI/系统调用会竞争，收益也不大），用一个专门的捕获任务顺序抓帧更稳。
- macOS：`ImplMonitor` 只有 `cg_direct_display_id: u32`，从字段看 `Monitor` 自动满足 Send+Sync；但为了跨平台一套代码，**统一按「在阻塞闭包内部创建」写**即可，不必依赖 macOS 的 Send。`capture_image` 内部是同步 CoreGraphics 调用（`CGWindowListCreateImage`），阻塞线程里调用是合适的。
- 推荐捕获循环结构（示意）：`tokio::spawn` 一个任务 → 循环 `let frame = grab_frame().await?` → （可选）缩放到目标分辨率 + `JpegEncoder` 压成 JPEG → `tokio::sync::watch`/有界 `mpsc` 发给网络任务（最新帧覆盖旧帧，避免堆积）；用 `AtomicBool`/`CancellationToken` 控制停止；EGUI 侧只在收到新帧时 `ctx.request_repaint()`。别用无界 channel 堆 1080p 原始帧（每帧 8.3 MB）。

---

## 4. enigo 0.6.1（模拟键鼠输入）

来源：`enigo-0.6.1/{Cargo.toml,README.md}`、`src/{lib.rs,keycodes.rs,win/win_impl.rs,macos/macos_impl.rs}`；上游 issue：<https://github.com/enigo-rs/enigo/issues/357>（macOS 没有 `Key::A`）、<https://github.com/enigo-rs/enigo/issues/436>、PR <https://github.com/enigo-rs/enigo/pull/414>（macOS 主线程问题，截至 0.6.1 未合并）。
文档：<https://docs.rs/enigo/0.6.1/enigo/>。已在本机 Windows 编译全部调用片段并实际运行只读的 `Enigo::new` / `main_display` / `location`（没有真的移动鼠标/敲键盘）。

### 4.1 Cargo features / 平台依赖

`Cargo.toml:67-97, 203-243`：

```toml
[features]
default = ["x11rb"]        # 只影响 Linux：默认用 X11；Windows/macOS 不需要任何 feature
serde = ["dep:serde"]      # 可选：Direction/Key/Button/... 可序列化
platform_specific = []     # macOS 专属的 Mouse::smooth_scroll（像素级滚动）
wayland / libei_smol / libei_tokio / xdo / gtk...  # Linux-only
```

- **Windows 和 macOS 直接 `enigo = "0.6.1"` 默认 features 即可**，没有需要额外开的 feature。Windows 依赖 `windows 0.61`（Win32 KeyboardAndMouse / TextServices / HiDpi 等）；macOS 依赖 `core-graphics 0.25`、`objc2-app-kit 0.3`、`objc2-foundation 0.3` 等。MSRV 1.85，edition 2024。
- `enigo` 在 root 导出：`Enigo, Settings, Key, Keyboard, Mouse, Button, Direction, Coordinate, Axis, InputError, NewConError, InputResult, EVENT_MARKER, agent`（`lib.rs:68-231`）。Windows 额外导出 `EXT`（扩展键扫描码标志 `0xFF00`）与 `set_dpi_awareness()`（`lib.rs:76-80`）。macOS 没有 `set_dpi_awareness`，跨平台代码要 `#[cfg(target_os = "windows")]` 包住。

### 4.2 导入与 `Enigo::new`

```rust
use enigo::{
    Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings,
};

let mut enigo = Enigo::new(&Settings::default())?;   // Result<Enigo, NewConError>
// 必须 use Keyboard / Mouse trait，才能调用 key/text/move_mouse/... 方法
```

`Enigo::new(settings: &Settings) -> Result<Self, NewConError>`（Windows `win_impl.rs:380-399`，macOS `macos_impl.rs:504-553`）。`Settings` 字段与默认值（`lib.rs:455-515`）：

```rust
pub struct Settings {
    pub linux_delay: u32,                                  // 12 (Linux X11)
    pub x11_display: Option<String>,
    pub wayland_display: Option<String>,
    pub windows_dw_extra_info: Option<usize>,              // 默认 None → EVENT_MARKER=100；给 SendInput 的 dwExtraInfo 打标
    pub event_source_user_data: Option<i64>,               // macOS 默认 None → 100
    pub release_keys_when_dropped: bool,                   // 默认 true：Enigo drop 时把还按住的键松开（很好，防止卡键）
    pub open_prompt_to_get_permissions: bool,              // 默认 true（仅 macOS）：缺 Accessibility 权限时弹系统授权提示
    pub independent_of_keyboard_state: bool,               // 默认 true（仅 macOS）：用私有 event source，模拟输入不受物理键盘 Shift/Caps 影响
    pub windows_subject_to_mouse_speed_and_acceleration_level: bool, // 默认 false：相对移动换算成绝对移动，避免鼠标加速
}
```

`NewConError`：`EstablishCon(&'static str)` / `NoPermission` / `Reply` / `NoEmptyKeycodes`；`InputResult<T> = Result<T, InputError>`；`InputError`：`Mapping(String)` / `Unmapping(String)` / `NoEmptyKeycodes` / `Simulate(&'static str)` / `InvalidInput(&'static str)`。

### 4.3 trait 方法签名（`lib.rs:231-410`）

```rust
pub enum Direction { Press, Release, #[default] Click }        // 默认 Click
pub enum Button {
    #[default] Left, Middle, Right, Back, Forward,
    ScrollUp, ScrollDown, ScrollLeft, ScrollRight,
}
pub enum Coordinate { #[default] Abs, Rel }
pub enum Axis { Horizontal, #[default] Vertical }

pub trait Keyboard {
    fn text(&mut self, text: &str) -> InputResult<()>;                    // 推荐输入整段文字（支持中文/emoji）
    fn key(&mut self, key: Key, direction: Direction) -> InputResult<()>; // 单键按下/松开/点击
    fn raw(&mut self, keycode: u16, direction: Direction) -> InputResult<()>; // 原始扫描码/键码
    // fn fast_text(&mut self, text: &str) -> InputResult<Option<()>>;   // 内部用，别直接调
}

pub trait Mouse {
    fn button(&mut self, button: Button, direction: Direction) -> InputResult<()>;
    fn move_mouse(&mut self, x: i32, y: i32, coordinate: Coordinate) -> InputResult<()>;
    fn scroll(&mut self, length: i32, axis: Axis) -> InputResult<()>;
    fn main_display(&self) -> InputResult<(i32, i32)>;     // 主屏 (宽, 高)
    fn location(&self) -> InputResult<(i32, i32)>;         // 当前鼠标全局坐标，左上原点
    // #[cfg(all(feature = "platform_specific", any(target_os = "macos", doc)))]
    // fn smooth_scroll(&mut self, length: i32, axis: Axis) -> InputResult<()>;
}
```

语义：
- `button(Button::Left, Direction::Press)` 按住 → `move_mouse(..., Rel)` 拖动 → `button(Button::Left, Direction::Release)` 松开（拖拽/框选）。`Click` = Press+Release。
- `scroll(length: i32, axis)`（`lib.rs:336-359`）：单位是鼠标滚轮「15° 刻度/click」，**不是像素**；`Axis::Vertical` 正数向下滚、负数向上；`Axis::Horizontal` 正数向右、负数向左。量取决于系统设置。实测传给 Windows：`MOUSEEVENTF_WHEEL` 的 data = `-length * WHEEL_DELTA`（`win_impl.rs:218-238`），与文档一致。
- `text(text: &str)`：`lib.rs:257-292` 先尝试 `fast_text`，不可用则逐字符 `key(Key::Unicode(c), Click)`。
  - Windows：`fast_text` 返回 `None`，实际走逐字符 `queue_char` 发 Unicode `SendInput`（`win_impl.rs:269-298`）；`\n`→`Key::Return`、`\t`→`Key::Tab`，`\0` 返回 `InputError::InvalidInput`；`\r` 被忽略。**适合中文/CJK 文本输入**（不依赖键盘布局）。
  - macOS：`fast_text` 走 `CGEventKeyboardSetUnicodeString`（每 20 字符分块、`set_string`）（`macos_impl.rs:264-330`），同样不依赖 TIS 键盘布局，=> **在非主线程用 `text()` 输入中文相对安全**（纯 CGEvent 路径）；首字符为 `\n`/`\t`/`\r` 时有额外 workaround。
- `key(Key::Unicode(c), ...)`：单字符按「当前键盘布局」映射（Windows 用 `VkKeyScanExW`；macOS 用 `TISCopyCurrentKeyboardInputSource` + `UCKeyTranslate`，`macos_impl.rs:1005, 1034-1130`）。用于快捷键（Ctrl+C 等）和单键；不要用它输入整段中文（用 `text()`）。

### 4.4 `Key` 枚举：平台差异是最大的坑（`keycodes.rs:16-600`，共约 300 个变体）

**变体带 `#[cfg(target_os = ...)]`，在错误的平台上写变体名会直接编译失败**：

- **仅 Windows 有**：`A`..`Z`、`Num0`..`Num9`、`OEM1..OEM8`、`OEMComma/OEMPeriod/OEMMinus/OEMPlus`、`LButton`/`RButton`/`MButton`/`XButton1`/`XButton2`、`LWin`/`RWin`/`RMenu`、`Apps`、`Browser*`、`Launch*`、`Gamepad*`、`Sleep`、`Snapshot`、`Separator`、`Play`、`Zoom`、`Final`、`None`、各种 `DBE*`/`IME*`/`Kana`/`Convert`…（大量日文/IME 专用变体）。
- **仅 macOS 有**：`RCommand`、`ROption`、`Function`、`BrightnessUp/Down`、`ContrastUp/Down`、`IlluminationUp/Down/Toggle`、`Launchpad`、`LaunchPanel`、`MissionControl`、`MediaFast`、`MediaRewind`、`Power`、`VidMirror`、`Eject`。
- **Windows + Linux，但 macOS 没有**：`Insert`、`Print`、`PrintScr`、`Pause`、`Numlock`、`Cancel`、`Clear`、`Execute`、`Select`、`ModeChange`、`MediaStop`、`F21..F24`、`LMenu`、`Hangul`、`Hanja`、`Kanji` 等（`keycodes.rs` 里是 `#[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]`）。**远程桌面映射时注意：在 macOS 上不能写 `Key::Insert` / `Key::PrintScr` / `Key::Pause`，要 `#[cfg]` 或忽略**。
- **仅 Linux**：`F25..F35`、`Begin`、`Break`、`Find`、`Linefeed`、`Redo`、`Undo`、`ScrollLock`、`ScriptSwitch`、`ShiftLock`、`SysReq`、`MicMute` 等。

**跨平台通用（无 cfg）的常用变体**（均可用）：

```
Unicode(char), Other(u32),
Add, Subtract, Multiply, Divide, Decimal,
Alt, Option, Control, LControl, RControl, Shift, LShift, RShift,
Meta, Super, Windows, Command,   // Command 已 #[deprecated(note = "now renamed to Meta")]；用 Meta 表示 Win/Cmd
Return, Escape, Tab, Space, Backspace, Delete, CapsLock,
LeftArrow, RightArrow, UpArrow, DownArrow, Home, End, PageUp, PageDown, Help,
F1, F2, ..., F20,
Numpad0..Numpad9,
VolumeUp, VolumeDown, VolumeMute, MediaNextTrack, MediaPrevTrack, MediaPlayPause
```

完整清单与平台 cfg 直接看 `enigo-0.6.1/src/keycodes.rs`（函数 `try_from(Key)` 在各平台做映射）。**跨平台代码规则**：
- 字母/数字/标点：用 `Key::Unicode('a')`、`Key::Unicode('1')`、`Key::Unicode('/')` 等；不要写 `Key::A`（macOS 编不过；上游 issue #357 明确回复 "On MacOS, Key::A does not exist; use Key::Unicode('a')"）。
- 功能键：`Key::Return / Escape / Tab / Backspace / Delete / Space / UpArrow / DownArrow / LeftArrow / RightArrow / Home / End / PageUp / PageDown / F1..F20 / Numpad0..9` 在两端都有。
- 修饰键：`Key::Control`（Ctrl）、`Key::Shift`、`Key::Alt`（macOS 上是 Option）、`Key::Meta`（macOS 上是 ⌘ Command，Windows 上是 Win 键）。`Command` 是过时别名（映射到 Meta 语义）；`Option` 同 Alt。
- 平台特化键用 `#[cfg(target_os = "...")]`，或远端传 `Key::Other(code)`（Windows 是 virtual-key code，macOS 是 CGKeyCode，Linux 是 keysym——**同一数值跨平台含义不同**，不能直接互传；建议协议里传逻辑键名，两端各自映射）。

### 4.5 坐标语义（Windows / macOS 不同，务必看源码）

`Mouse` trait 文档说「所有 OS 同一坐标系：左上角原点、向下向右为正、单位像素」（`lib.rs:359-400`），但实现细节：

**Windows（`win/win_impl.rs:162-265`）**
- `main_display()` = `GetSystemMetrics(SM_CXSCREEN)` × `GetSystemMetrics(SM_CYSCREEN)`：**主显示器**的尺寸（不是虚拟桌面）。
- `move_mouse(x, y, Coordinate::Abs)`：
  ```rust
  let (w, h) = self.main_display()?;
  let x = (x * 65535 + (w - 1) / 2 * x.signum()) / (w - 1);
  let y = (y * 65535 + (h - 1) / 2 * y.signum()) / (h - 1);
  // SendInput: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE, dx=x, dy=y
  ```
  即把 `[0, w-1] × [0, h-1]` 线性映射到 `0..65535`，**没有 `MOUSEEVENTF_VIRTUALDESK`**（源码 `win_impl.rs:164-176` 的 TODO 也写着 "Check if we should use MOUSEEVENTF_VIRTUALDESK too"）。所以：**`Coordinate::Abs` 只能寻址主屏**；主屏之外的副屏（尤其是主屏左边/上边，坐标为负）不可达；副屏若在主屏右侧，x 超出主屏宽度会被 clamp 到主屏最右。多屏远程桌面需要自己扩展/换方案（例如直接调 Win32 `SendInput` 带 `MOUSEEVENTF_VIRTUALDESK`，或者按 `xcap` 的 monitor 全局坐标 + 自写绝对归一化），不要指望 enigo 0.6.1 的 `Abs`。
- `move_mouse(..., Rel)`：若 `windows_subject_to_mouse_speed_and_acceleration_level == false`（默认），先 `location()` 取当前坐标再递归调用 `Abs`——所以**相对移动同样受主屏范围限制**，不会跨到副屏；开成 true 才用 `MOUSEEVENTF_MOVE` 原始相对量（受系统鼠标加速影响）。
- `location()` = `GetCursorPos`，虚拟桌面全局坐标（i32，可为负）。
- DPI：`GetSystemMetrics`/`SendInput` 的坐标是**进程 DPI 感知上下文**下的像素。winit/eframe 通常会设置 per-monitor DPI awareness（Win32 下由 winit 设置），此时就是物理像素；纯控制台程序若未设置，可能被 DPI 虚拟化。enigo 提供 `enigo::set_dpi_awareness()`（`PROCESS_PER_MONITOR_DPI_AWARE`，仅 Windows，`win_impl.rs:542-564`），但文档提醒「最好通过 manifest 设置，且要在任何 UI/API 前调用；库本身不会替你调」。LanLink 用 eframe，进程已经被 winit 设为 DPI aware，**不要**在 App 里再调 `set_dpi_awareness()`（可能返回 Err 或影响已有窗口缩放）。实测本机 `main_display=Ok((1920,1080))`，与 xcap 主屏 `1920x1080, scale=1.0` 一致。

**macOS（`macos/macos_impl.rs:185-260, 504-553`）**
- `main_display()` = `CGDisplay::main().pixels_wide()` × `pixels_high()`；Apple 文档（`CGDisplayPixelsWide/High`）写的是 "display width/height in **pixel units**"。
- `move_mouse(x, y, Abs)`：直接 `CGEvent::new_mouse_event(..., CGPoint::new(x as f64, y as f64), ...)` 然后 `event.post(CGEventTapLocation::HID)`；`Rel` 则用 `location()` 算绝对目标再同样发事件。**enigo 内部没有做任何 Retina / scale factor 转换**。
- `location()`：`NSEvent::mouseLocation()`（AppKit 屏幕坐标：**点 points**、原点在左下）→ `(pt.x as i32, display.pixels_high() as i32 - pt.y as i32)`。这里把 AppKit 的 point 坐标与 `CGDisplay` 的像素高度混用；在缩放（Retina，scale=2）显示器上两者数值不一致（例如 14" MBP 默认「looks like 1512×982」而物理 3024×1964），所以 **enigo 0.6.1 在 Retina 屏上的 `location()` / 往返精度不能假定为单位一致**；`main_display()` 是物理像素还是逻辑像素取决于 `CGDisplayPixelsWide` 对缩放模式返回的值（Apple 称 pixel units，但不保证等于 capture 的像素尺寸）。上游多屏 issue #40 至今 open，没有任何 Retina 适配代码/测试。
- **实践建议**：远端不要把绝对像素从 Windows 直接搬去 macOS。统一在协议里传**归一化坐标** `(u, v) ∈ [0,1]`（相对被捕获显示器的画面宽高），接收端用 `main_display()` 得到 `(w,h)` 后算 `x = (u * (w - 1) as f32).round() as i32`、`y = (v * (h - 1) as f32).round() as i32`，再 `move_mouse(x, y, Abs)`。在 M1 实机上先跑一次「画一个四角 + 中心点击」的校准测试，确认 Retina 下捕获图坐标 → enigo 坐标是否 1:1；若偏移是固定比例，按 `capture_width / main_display.0` 缩放。多显示器同样先只支持主屏。
- macOS 权限：`Enigo::new` 会调 `has_permission` → `AXIsProcessTrustedWithOptions(kAXTrustedCheckOptionPrompt)`（`macos_impl.rs:1132-1158`）；`Settings::open_prompt_to_get_permissions` 默认 true，缺权限时**自动弹系统「辅助功能」授权提示**；未授权返回 `Err(NewConError::NoPermission)`。需要在 System Settings → Privacy & Security → **Accessibility（辅助功能）** 里勾选 LanLink（开发时是 Terminal/IDE），然后**重启应用**。注意：这是辅助功能权限，不是屏幕录制权限；接收远程控制要的是它。没有公开的 `has_permission()` 预检函数（`macos/mod.rs` 只导出 `Enigo`），直接以 `Enigo::new` 的返回值判断即可。

### 4.6 线程要求（尤其 macOS）

- Windows：`Enigo` 的字段都是 `Vec/bool/usize`，自动 `Send + Sync`（本机编译断言确认）；可以在专用线程里长期持有，通过 channel 收命令。
- macOS：源码只有 `unsafe impl Send for Enigo {}`（`macos_impl.rs:99-100`），**没有 Sync**；不能用 `Arc<Mutex<Enigo>>` 共享给多线程并发调用。更重要的是，上游明确存在「非主线程调用 AppKit/TIS」问题：
  - `Enigo::new` 调 `NSEvent::doubleClickInterval`；`button()` 调 `NSEvent::pressedMouseButtons`；`location()` 调 `NSEvent::mouseLocation`；`key(Key::Unicode(..))` 调 `TISCopyCurrentKeyboardInputSource` / `UCKeyTranslate` 等（`macos_impl.rs:1034-1130`）。issue #436 报告在 Tauri 子线程里 TIS 系列失败/崩溃，维护者解释了「哪些函数必须主线程」的问题；PR #414「Always run TIS.. and NS.. functions on main thread」**截至 0.6.1 仍是 closed 未合并**。所以 **0.6.1 不能认为在任意 tokio worker 线程里安全**。
  - `Keyboard::text()` 在 macOS 走 `fast_text`（纯 `CGEventKeyboardSetUnicodeString`），不碰 TIS；`key(Key::Unicode)` 才碰 TIS。
  - **LanLink 建议**：在 macOS 上把 Enigo 的创建与所有调用放到**主线程**（例如 `App::new` 里创建，`App::ui`/`App::logic` 每帧从 `std::sync::mpsc::Receiver<InputCommand>` 里 `try_recv` 取远程输入命令并执行；命令很少，UI 线程开销可忽略），或者至少先做 M1 实机验证再决定是否放独立线程。Windows 可以用独立 worker 线程（`Enigo` 是 Send）；两端接口用同一套 `enum InputCommand`，只是执行线程不同。若在 macOS 上只用 `text()` 且不调用 `Key::Unicode`，风险小很多，但 `Enigo::new`/`button`/`move_mouse` 里的 NSEvent 调用仍在。
  - 无论哪个平台，`Enigo` 不要跨线程同时调用；`Enigo` 是 `&mut self` 接口，天然要求串行化；一条输入命令队列 + 单消费者即可。

### 4.7 可直接抄的控制封装（Windows 已编译验证；macOS 同源码接口一致）

```rust
use enigo::{
    Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings,
};

pub struct InputController {
    enigo: Enigo,
}

impl InputController {
    pub fn new() -> Result<Self, enigo::NewConError> {
        Ok(Self { enigo: Enigo::new(&Settings::default())? })
    }

    pub fn mouse_abs(&mut self, x: i32, y: i32) -> Result<(), enigo::InputError> {
        self.enigo.move_mouse(x, y, Coordinate::Abs)
    }
    pub fn mouse_rel(&mut self, dx: i32, dy: i32) -> Result<(), enigo::InputError> {
        self.enigo.move_mouse(dx, dy, Coordinate::Rel)
    }
    pub fn button(&mut self, button: Button, down: bool) -> Result<(), enigo::InputError> {
        self.enigo.button(button, if down { Direction::Press } else { Direction::Release })
    }
    /// 拖动：按下 → 若干 mouse_abs(Raw) → 松开
    pub fn click(&mut self, button: Button) -> Result<(), enigo::InputError> {
        self.enigo.button(button, Direction::Click)
    }
    /// dy > 0 向下滚动；单位是滚轮格（15°）
    pub fn scroll_vertical(&mut self, dy: i32) -> Result<(), enigo::InputError> {
        self.enigo.scroll(dy, Axis::Vertical)
    }
    /// 模拟按键（按下/抬起由 down 决定）。跨平台请用 Key::Unicode('a') 或通用功能键。
    pub fn key(&mut self, key: Key, down: bool) -> Result<(), enigo::InputError> {
        self.enigo.key(key, if down { Direction::Press } else { Direction::Release })
    }
    /// Ctrl+C 例子：先按修饰键、点字符键、再反序松开
    pub fn ctrl_click_char(&mut self, c: char) -> Result<(), enigo::InputError> {
        self.enigo.key(Key::Control, Direction::Press)?;
        self.enigo.key(Key::Unicode(c), Direction::Click)?;
        self.enigo.key(Key::Control, Direction::Release)
    }
    /// 整段文字（支持中文/emoji；不要用它发快捷键）
    pub fn type_text(&mut self, text: &str) -> Result<(), enigo::InputError> {
        self.enigo.text(text)
    }
    pub fn display_size(&self) -> Result<(i32, i32), enigo::InputError> {
        self.enigo.main_display()
    }
}

/// 归一化坐标 [0,1] → 主屏绝对像素（两端都适用；多屏/Retina 见 4.5 的说明）
pub fn denormalize(u: f32, v: f32, w: i32, h: i32) -> (i32, i32) {
    let x = (u.clamp(0.0, 1.0) * (w - 1).max(1) as f32).round() as i32;
    let y = (v.clamp(0.0, 1.0) * (h - 1).max(1) as f32).round() as i32;
    (x, y)
}
```

远程键盘建议：egui 侧把 `Event::Text(s)` → 协议 `Text(s)` → 接收端 `enigo.text(&s)`；把 `Event::Key{key, pressed, modifiers,..}` 里非文本键（Enter/Escape/Tab/Backspace/Delete/方向键/Home/End/PageUp/PageDown/F1.. 以及纯修饰键按下/抬起）映射成 `KeyCommand{ key: Key, down: bool }`；Ctrl/Alt/Meta 组合键用「修饰键 Press → 字符/功能键 Click → 修饰键 Release」；注意不要对同一次按键既发 Text 又发 Key（会重复输入）。`egui::Key` 与 `enigo::Key` 是两套枚举，需要写一个显式映射函数（egui 的 `Key::A` 在 macOS 上存在，enigo 的 `Key::A` 不存在；映射表里 `egui::Key::A => enigo::Key::Unicode('a')`）。`egui::Modifiers::command` 是跨平台 Cmd/Ctrl，映射到 enigo 的 `Key::Meta`（macOS ⌘ / Windows Win）还是 `Key::Control`（Ctrl）要看你制定的快捷键语义：远程控制一般把远端的 Cmd 映射到 `Key::Meta`、Ctrl 映射到 `Key::Control`。

---

## 5. rfd 0.18.0（原生文件对话框）

来源：`rfd-0.18.0/{Cargo.toml,src/lib.rs,src/file_dialog.rs,src/file_handle/native.rs}`。文档：<https://docs.rs/rfd/0.18.0/rfd/>。同步 API 已编译验证。

### 5.1 features 与平台

`Cargo.toml:38-56`：`default = ["xdg-portal", "wayland"]`（**只影响 Linux/BSD**）。**Windows 与 macOS 不需要额外 feature**，也没有 GTK 等系统依赖；直接 `rfd = "0.18.0"` 即可。`common-controls-v6` 只影响 Windows 的 MessageDialog 按钮样式（文件对话框不需要）。MSRV 1.92，edition 2021（注意比 eframe 的 edition 低，但可共存）。

### 5.2 同步 `FileDialog` 签名（`file_dialog.rs:20-202`）

```rust
use rfd::FileDialog;
use std::path::PathBuf;

let picked: Option<PathBuf> = FileDialog::new()
    .add_filter("图片", &["png", "jpg", "jpeg"])   // add_filter(name: impl Into<String>, extensions: &[impl ToString])
    .set_title("选择图片")
    .set_directory(".")                            // impl AsRef<Path>
    .set_file_name("capture.jpg")                  // impl Into<String>（保存对话框的默认文件名）
    .set_parent(&window)                           // 可选：W: HasWindowHandle + HasDisplayHandle（winit Window / &**win）
    .set_show_hidden_files(false)                  // 可选
    .pick_file();                                  // -> Option<PathBuf>

let files: Option<Vec<PathBuf>> = FileDialog::new().pick_files();
let folder: Option<PathBuf> = FileDialog::new().set_directory(".").pick_folder();
let folders: Option<Vec<PathBuf>> = FileDialog::new().pick_folders();

let save_path: Option<PathBuf> = FileDialog::new()
    .add_filter("JPEG 图片", &["jpg", "jpeg"])
    .add_filter("PNG 图片", &["png"])
    .set_title("保存截图")
    .set_file_name("lanlink-capture.jpg")
    .set_directory(".")
    .save_file();                                  // -> Option<PathBuf>
```

- 全部 builder 方法都是 `mut self -> Self`；`pick_file/pick_files/pick_folder/pick_folders/save_file` 都是 `self -> Option<PathBuf>` / `Option<Vec<PathBuf>>`；用户取消返回 `None`（不是 Err）。没有 `Result`。
- `pick_file_or_folder()` / `pick_files_or_folders()` 仅 macOS 有（`#[cfg(target_os = "macos")]`）。`set_can_create_directories(bool)`（macOS 有效）、`set_format_label`（macOS 保存对话框 accessory view）。
- 返回的 `PathBuf` 是绝对路径（原生对话框）。
- **feature/行为注意**：macOS 保存对话框若只设一个 filter，其他类型会被置灰；不填扩展名会追加当前 filter 的第一个扩展名（`file_dialog.rs:182-198`）。Windows 保存对话框未选扩展名时自动补当前 filter 的扩展名。`add_filter` 的扩展名不带点、不带 `*`（`&["png", "jpg"]`）。

### 5.3 异步版 `AsyncFileDialog`（`file_dialog.rs:214-383`、`file_handle/native.rs`）

```rust
let handle: Option<rfd::FileHandle> = rfd::AsyncFileDialog::new()
    .add_filter("图片", &["png", "jpg"])
    .pick_file()
    .await;
if let Some(file) = handle {
    let path: &std::path::Path = file.path();
    let bytes: Vec<u8> = file.read().await;          // 原生：async fn read(&self) -> Vec<u8>
    // save: file.write(&bytes).await -> std::io::Result<()>
}
// AsyncFileDialog::new().save_file().await -> Option<FileHandle>；.pick_folder().await ...
```

`FileHandle` 方法：`file_name() -> String`、`path() -> &Path`、`read().await -> Vec<u8>`、`write(&[u8]).await -> std::io::Result<()>`、`inner() -> &Path`（native）。
macOS 线程注意（`lib.rs:78-88`）：macOS 的 async 对话框需要 `NSApplication` 实例且最好在主线程弹出；「RFD can run dialogs from any thread but … it is recommended to spawn on main thread and await in other thread」。在 eframe 里：
- 最简单：在按钮点击的 UI 回调里直接同步调 `FileDialog::pick_file()`。对话框是原生模态，会阻塞 UI 线程直到关闭（此时不重绘，属预期；弹出的对话框本身由系统绘制，不受影响）。
- 若不想阻塞 UI（尤其异步 command 里）：用 `AsyncFileDialog::new()...pick_file().await`，或把同步版丢进 `spawn_blocking`（Windows 可以；macOS 可能要求主线程，推荐直接 UI 线程同步版或 `AsyncFileDialog`）。不要在一个持有 `egui::Context` 锁的回调里做长时间阻塞（正常按钮回调没有锁）。
- `set_parent`：在 `App::ui` 里可用 `frame.winit_window()` 拿到 `Option<&Arc<winit::Window>>`；`rfd` 的 `set_parent` 需要 `HasWindowHandle + HasDisplayHandle`。`winit::Window` 实现了这两个 trait；`&Arc<Window>` 是否直接实现取决于 raw-window-handle 的 blanket impl（raw-window-handle 0.6 给 `&T`/`Box<T>`/`Arc<T>` 等有转发 impl），可写 `.set_parent(&**win)` 或省掉（不设 parent 也能弹，只是不是模态挂靠窗口）。**未在本工程编译验证 `set_parent` 的 `Arc` 用法**；不用它最省心。`rfd::FileDialog` 本身是 `Send + Sync`（`file_dialog.rs:34-35` 显式 unsafe impl）。

---

## 6. directories 6.0.0（标准目录）

来源：`directories-6.0.0/src/lib.rs`。文档：<https://docs.rs/directories/6.0.0/directories/>。已编译验证。

```rust
use directories::{BaseDirs, ProjectDirs, UserDirs};

if let Some(base) = BaseDirs::new() {       // Option<BaseDirs>（拿不到 home 时 None）
    let _: &std::path::Path = base.home_dir();
    let _ = base.cache_dir();               // &Path
    let _ = base.config_dir();              // &Path
    let _ = base.config_local_dir();
    let _ = base.data_dir();
    let _ = base.data_local_dir();
    let _ = base.preference_dir();
    let _: Option<&std::path::Path> = base.executable_dir();  // Linux only，Windows/macOS None
    let _: Option<&std::path::Path> = base.runtime_dir();     // Linux only
    let _: Option<&std::path::Path> = base.state_dir();       // Linux only
}

if let Some(user) = UserDirs::new() {       // Option<UserDirs>
    let _ = user.home_dir();                // &Path（一定存在）
    // 以下均 Option<&Path>：
    let _ = user.audio_dir();
    let _ = user.desktop_dir();
    let _ = user.document_dir();
    let _ = user.download_dir();
    let _ = user.font_dir();
    let _ = user.picture_dir();
    let _ = user.public_dir();
    let _ = user.template_dir();
    let _ = user.video_dir();
}

if let Some(proj) = ProjectDirs::from("com", "LanLink", "LanLink") {
    let _ = proj.config_dir();              // &Path
    let _ = proj.config_local_dir();
    let _ = proj.data_dir();
    let _ = proj.data_local_dir();
    let _ = proj.cache_dir();
    let _ = proj.preference_dir();
    let _: Option<&std::path::Path> = proj.runtime_dir(); // Windows/macOS None
    let _: Option<&std::path::Path> = proj.state_dir();   // Windows/macOS None
    let _ = proj.project_path();            // &Path，平台相关的项目路径片段
}
```

6.0.0 的接口特点：`new()/from()` 都返回 `Option<Self>`（没有 5.x 的 `BaseDirs::new().unwrap()` 之外的差异，也没有 `home_dir()` 返回 Option 的变化——**`home_dir()` 是 `&Path`**，`BaseDirs::new()` 才是 Option）。所有 getter 返回 `&Path`（不是 `PathBuf`），保存时 `.to_path_buf()`。`ProjectDirs::from(qualifier, organization, application)` 的三个参数都 `&str`；`qualifier` 形如 `"com"`。实际路径（`lib.rs:430-524` 文档表）：

| 目录 | Windows | macOS |
|---|---|---|
| `config_dir` | `C:\Users\Alice\AppData\Roaming\LanLink\LanLink\config` | `~/Library/Application Support/com.LanLink.LanLink` |
| `data_dir` | `C:\Users\Alice\AppData\Roaming\LanLink\LanLink\data` | `~/Library/Application Support/com.LanLink.LanLink` |
| `data_local_dir` | `C:\Users\Alice\AppData\Local\LanLink\LanLink\data` | `~/Library/Application Support/com.LanLink.LanLink` |
| `cache_dir` | `C:\Users\Alice\AppData\Local\LanLink\LanLink\cache` | `~/Library/Caches/com.LanLink.LanLink` |
| `config_local_dir` | `C:\Users\Alice\AppData\Local\LanLink\LanLink\config` | `~/Library/Application Support/com.LanLink.LanLink` |

（organization 里带空格则原样出现在 Windows 路径里。以上是库文档表格给出的规则，实际 `ProjectDirs::from("com","LanLink","LanLink")` 的目录片段请以运行时输出为准；无论 Windows 还是 macOS，`ProjectDirs::from(...)` 都是推荐入口。）建议 LanLink 把配置/IP 历史/身份私钥放 `config_dir`（或 `data_local_dir`），缓存/缩略图放 `cache_dir`；目录不会自动创建，需要 `std::fs::create_dir_all(proj.config_dir())?`。

---

## 7. image 0.25.10（JPEG 编解码）

来源：`image-0.25.10/src/lib.rs:125-171`、`src/codecs/jpeg/encoder.rs:372-540`、`src/images/dynimage.rs:1632-1700`。文档：<https://docs.rs/image/0.25.10/image/>。全部片段已编译验证。

```toml
image = { version = "0.25.10", default-features = false, features = ["jpeg", "png"] }
```

`default` 会启用 `rayon` + 几乎所有格式（avif/exr/gif/tiff/webp…），编译重；LanLink 只需要 `jpeg`（远程画面/图片传输）和 `png`（截图保存/头像等）就够，`default-features = false, features = ["jpeg", "png"]` 已验证可用（`xcap` 本身强制 image 的 `png`）。

```rust
/// RgbaImage（来自 xcap::Monitor::capture_image）→ JPEG 字节流
pub fn encode_jpeg_rgba(img: &image::RgbaImage, quality: u8) -> image::ImageResult<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    // encode_image 直接吃实现 GenericImageView 的类型；RgbaImage 可用（内部忽略 alpha / 按 3 通道编码）
    encoder.encode_image(img)?;
    Ok(out)
}

/// 或者显式转 RGB8 后用底层 encode（更可控；JPEG 不支持 alpha）
pub fn encode_jpeg_rgb(img: &image::DynamicImage, quality: u8) -> image::ImageResult<Vec<u8>> {
    let mut out: Vec<u8> = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality);
    let rgb = img.to_rgb8();
    encoder.encode(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(out)
}

/// JPEG/PNG 字节流 → DynamicImage → RgbaImage（xcap/egui 都能用的格式）
pub fn decode_to_rgba(bytes: &[u8]) -> image::ImageResult<image::RgbaImage> {
    let dynimg: image::DynamicImage = image::load_from_memory(bytes)?; // 按魔数猜格式；需要开启对应 feature
    let _ = (dynimg.width(), dynimg.height());
    Ok(dynimg.to_rgba8())
}

/// 已知格式 / 文件来源（不依赖猜格式）
pub fn decode_with_reader(bytes: &[u8]) -> image::ImageResult<image::DynamicImage> {
    use std::io::Cursor;
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?           // 读魔数，返回 ImageResult<ImageReader<Cursor<&[u8]>>>
        .decode()?;                       // -> ImageResult<DynamicImage>
    Ok(reader)
}

/// 从文件读取（自动识别格式）
pub fn load_file(path: &std::path::Path) -> image::ImageResult<image::DynamicImage> {
    image::open(path)
}
```

签名细节：
- `JpegEncoder::new(w: W)`、`JpegEncoder::new_with_quality(w: W, quality: u8)`（quality 1–100，越高越大越慢；`new` 用默认 75）。`W: std::io::Write`；`&mut Vec<u8>` 实现了 `Write`，所以直接 `new_with_quality(&mut out, 80)`。`encode_image<I: GenericImageView>(&mut self, image: &I) -> ImageResult<()> where I::Pixel: PixelWithColorType`（`encoder.rs:533`）。`encode(&mut self, image: &[u8], width: u32, height: u32, color_type: ExtendedColorType) -> ImageResult<()>`（`encoder.rs:479`）；JPEG 仅支持 `L8` 与 `Rgb8`，传 `Rgba8` 返回 `Unsupported`；`encode` 对字节长度有 `assert_eq!`（长度必须严格 = w*h*bytes_per_pixel）。JPEG 编码尺寸上限 u16（宽/高超过 65535 会 `EncoderError::InvalidSize`）。
- 解码：`image::load_from_memory(buffer: &[u8]) -> ImageResult<DynamicImage>`（注意参数就是 `&[u8]`，不是 `impl AsRef`；`dynimage.rs:1676`）；`image::load_from_memory_with_format(buf, ImageFormat::Png)`；`image::load_from_memory` 依赖 `jpeg`/`png` 等 feature 是否开启，未开启该格式会返回 `Unsupported`。`DynamicImage::to_rgba8(&self) -> RgbaImage`、`.to_rgb8()`、`.width()/.height()`、`.save(path)`（需要 png/jpeg feature）。`image::open(path)` 是 `ImageReader::open(path)?.decode()`。
- 错误类型 `image::ImageError` / `image::ImageResult<T>`；`DynamicImage` 是枚举（ImageRgba8/ImageRgb8/…），`RgbaImage = ImageBuffer<Rgba<u8>, Vec<u8>>`。`RgbaImage::from_raw(w, h, vec)` 返回 `Option`；`RgbaImage::new(w,h)` 全透明；`.as_raw() -> &Vec<u8>`、`.into_raw() -> Vec<u8>`。
- 远程桌面链路建议：xcap `RgbaImage` →（如需缩放）`image::imageops::resize(&rgba, w, h, FilterType::Triangle)` → `encode_jpeg_rgba(&rgba, 70~80)`（1080p 大约几十 KB~200 KB，视内容）→ Noise 分片（每片 ≤ 65519）→ 对端 `decode_to_rgba` → `ColorImage::from_rgba_unmultiplied`（或先转 `to_rgb8` 再 `ColorImage::from_rgb` 少一次 alpha 转换，`ColorImage::from_rgb([w,h], rgb.as_raw())` 存在，`epaint/src/image.rs:200`）→ `tex.set(...)`。注意 `encode_image(&RgbaImage)` 与 `to_rgba8` 都保留 alpha=255，JPEG 编码端会忽略 alpha；解码回来是 RGBA（alpha=255）。对不可信网络数据解码时建议限制尺寸/使用 `image::Limits`（`ImageReader::limits`），不要直接对任意大字节调 `load_from_memory`。
- 实测参考：本机 1920x1080 的 xcap RGBA 帧（8.3 MB）在默认 GDI 下 220–270ms/帧；JPEG 编码耗时未单独测（通常 10–25ms 级 for quality 75~80），瓶颈主要是抓屏。降低抓屏帧率/分辨率是最有效的优化。

---

## 8. tokio 1.54.2

无特别 API 变化。与本文相关的只有：`tokio::task::spawn_blocking` 要求闭包与返回值 `Send + 'static`（`xcap::Monitor` 不是 Send，必须在闭包内创建，见 3.5）；`tokio::sync::{mpsc, watch, oneshot}` 可用于把捕获线程/输入命令接到 UI 与网络任务；`egui::Context` 是 `Send + Sync + Clone`（已编译断言），可在 tokio 任务里 `ctx.request_repaint()` 唤醒界面。

---

## 9. 校验方式与可复现性

- 校验工程：**`docs/research/api-verify/`**（原临时工程 `%TEMP%\ll-verify` 的完整副本，独立 `[workspace]`，不参与根 workspace 构建；用法见其 `README.md`）。`Cargo.toml` 依赖与本文版本完全一致；`cargo check` 通过（`rustc 1.100.1` / `cargo 1.100.1`，Windows；仅 dead_code 警告）。`src/main.rs` 覆盖了 eframe/egui/snow/xcap/enigo/rfd/directories/image 的全部主片段（`cargo check` 通过）；`src/bin/xcap_probe.rs` 与 `src/bin/snow_probe.rs` 是运行时 probe（输出已引用在 2.3、3.3）。注意：`api-verify` 的 `assets/dummy.ttf` 是 4 字节占位文件，`src/main.rs` 只能 `cargo check`，不要运行。
- 编译期断言结论：`egui::Context: Send + Sync + Clone` ✅；`enigo::Enigo: Send + Sync`（Windows）✅；`snow::{HandshakeState, TransportState}: Send` ✅；`image::RgbaImage: Send` ✅；`rfd::FileDialog: Send` ✅；`xcap::Monitor: Clone` ✅，但 **`!Send + !Sync`（Windows）** ❌。
- 未验证项（如实说明）：macOS 实机行为全部来自源码（已在各节标注）；`enigo` 的 `set_parent`（rfd）`Arc<Window>` 用法未单独编译；tokio TCP 分帧辅助函数为示意代码；Mac 端 xcap 的权限弹窗/最低版本/xcap HDR 未实测；未 `cargo build` 完整可执行（只 `cargo check` + 两个 probe `cargo run`）。
- 上游版本核验：全部 `.crate` 均从 crates.io 下载成功：`eframe-0.38.1`, `egui-0.38.1`, `epaint-0.38.1`, `emath-0.38.1`, `ecolor-0.38.1`, `egui-winit-0.38.1`, `snow-0.10.3`, `xcap-0.10.2`, `enigo-0.6.1`, `rfd-0.18.0`, `directories-6.0.0`, `image-0.25.10`（2026-12-20）。

