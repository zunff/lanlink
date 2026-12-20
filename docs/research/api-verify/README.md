# api-verify（仅用于编译校验，不是产品代码）

本目录是 `docs/research/api-notes.md` 里 API 片段的**编译校验工程**，用来证明笔记中的类型/方法签名/借用方式在下面这些 crates.io 版本上确实成立：

`eframe 0.38.1`、`egui 0.38.1`、`image 0.25.10`（仅 jpeg+png）、`xcap 0.10.2`、`enigo 0.6.1`、`snow 0.10.3`、`rfd 0.18.0`、`directories 6.0.0`、`tokio 1.54.2`。

## 怎么用

```powershell
$env:Path="$env:USERPROFILE\.cargo\bin;$env:Path"
cd docs/research/api-verify

cargo check                      # 校验 src/main.rs：所有 API 片段（Windows 实测，rustc 1.100.1；约 1.5 分钟首次编译）
cargo run --bin snow_probe       # 运行 snow XX 握手/长度边界探针（只做内存运算，无副作用）
cargo run --bin xcap_probe       # 运行 xcap 截屏 + enigo 只读查询探针（会抓取主屏存到 %TEMP%\ll-xcap-probe.png，不移动鼠标/不敲键盘）
cargo run --features xcap/wgc --bin xcap_probe   # 同一探针，对比 Windows Graphics Capture 速度
```

- `src/main.rs` **只用于 `cargo check`，不要运行**：`assets/dummy.ttf` 是 4 字节占位文件，仅为让 `FontData::from_static(include_bytes!(...))` 通过类型检查；运行时字体解析会 panic。真实项目请换成可用的 CJK 字体。
- `xcap_probe.rs` 里有 `Monitor: Send` 的编译断言被注释掉了（Windows 上它是 `!Send + !Sync`，见笔记 3.5）；取消注释即可复现 `*mut c_void cannot be sent between threads safely`。
- macOS 相关 cfg 分支没有在本机（Windows）编译过；Mac 行为结论来自源码阅读，详见笔记各节标注。

## 校验结果（2026-12-20，Windows，rustc 1.100.1）

- `cargo check`：通过（只有 dead_code/unused 警告，无错误）。
- `snow_probe`：XX 空 payload 消息长度 32 / 96 / 64；`get_remote_static` 在 initiator 读完 msg2、responder 读完 msg3 后为 32B 且与对端公钥相等；transport 明文上限 65519（65520 返回 `Err(Input)`）；错 AD 返回 `Err(Decrypt)`。
- `xcap_probe`：1 台 1920×1080 主屏；`Monitor::all()` 约 0.1 ms；默认 GDI 抓帧约 220–270 ms/帧，开 `xcap/wgc` 后约 100 ms/帧；tokio `spawn_blocking` 内创建并使用 `Monitor` 正常返回 `RgbaImage`；`enigo::Enigo::new` + `main_display()` + `location()` 正常。
- 编译期 auto-trait 断言：`egui::Context: Send + Sync + Clone`；`enigo::Enigo: Send + Sync`（Windows）；`snow::{HandshakeState, TransportState}: Send`；`image::RgbaImage: Send`；`rfd::FileDialog: Send`；`xcap::Monitor: Clone` 但 `!Send + !Sync`（Windows）。
