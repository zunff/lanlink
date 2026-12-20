// Compile-only verification of API snippets for docs/research/api-notes.md.
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use eframe::egui;
use egui::{
    Color32, ColorImage, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, RichText,
    TextureHandle, TextureOptions, ViewportBuilder, ViewportCommand, WindowLevel,
};

// ---------------------------------------------------------------------------
// eframe / egui
// ---------------------------------------------------------------------------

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

fn install_cjk_font(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "cjk".to_owned(),
        Arc::new(FontData::from_static(include_bytes!("../assets/dummy.ttf"))),
    );
    fonts
        .families
        .get_mut(&FontFamily::Proportional)
        .unwrap()
        .insert(0, "cjk".to_owned());
    fonts
        .families
        .get_mut(&FontFamily::Monospace)
        .unwrap()
        .push("cjk".to_owned());
    ctx.set_fonts(fonts);
}

struct LanLinkApp {
    draft: String,
    messages: Vec<String>,
    texture: Option<TextureHandle>,
    always_on_top: bool,
}

impl LanLinkApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_cjk_font(&cc.egui_ctx);
        Self {
            draft: String::new(),
            messages: Vec::new(),
            texture: None,
            always_on_top: false,
        }
    }

    fn send_draft(&mut self) {
        let text = self.draft.trim().to_owned();
        if !text.is_empty() {
            self.messages.push(text);
            self.draft.clear();
            self.texture = None;
        }
    }
}

impl eframe::App for LanLinkApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.heading(RichText::new("LanLink").size(22.0).strong());
                if ui.button("设置").clicked() {
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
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

        let mut send_now = false;
        egui::CentralPanel::default().show(ui, |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(30, 32, 38))
                .inner_margin(Margin::symmetric(12, 8))
                .corner_radius(CornerRadius::same(10))
                .show(ui, |ui| {
                    ui.label(RichText::new("你好，LanLink").color(Color32::WHITE));
                });

            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    for m in &self.messages {
                        let resp = ui.label(m);
                        if resp.clicked() {
                            ctx.copy_text(m.clone());
                        }
                    }
                    ui.label("底部");
                });

            ui.separator();

            // Consume plain Enter *before* showing the TextEdit so it does not
            // insert a newline; Shift+Enter is left for TextEdit (return_key).
            send_now = ui.input_mut(|i| {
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

            ui.horizontal(|ui| {
                let edit = egui::TextEdit::multiline(&mut self.draft)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .lock_focus(false)
                    .return_key(egui::KeyboardShortcut::new(
                        egui::Modifiers::SHIFT,
                        egui::Key::Enter,
                    ))
                    .hint_text("输入消息，Enter 发送，Shift+Enter 换行");
                let resp = ui.add(edit);
                if resp.has_focus() {
                    ctx.request_repaint_after(Duration::from_millis(250));
                }
                if ui.button(RichText::new("发送").strong()).clicked() {
                    send_now = true;
                }
            });

            // Other ways of reading keyboard events.
            ui.input(|i| {
                for ev in &i.events {
                    match ev {
                        egui::Event::Key {
                            key: egui::Key::F1,
                            pressed: true,
                            modifiers,
                            ..
                        } if modifiers.ctrl => {}
                        egui::Event::Text(t) => {
                            let _ = t;
                        }
                        _ => {}
                    }
                }
                if i.key_pressed(egui::Key::Escape) {
                    ctx.request_repaint();
                }
                let dropped: Vec<std::path::PathBuf> =
                    i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect();
                let _ = dropped;
            });

            // Texture upload / update.
            if self.texture.is_none() {
                let img = ColorImage::from_rgba_unmultiplied([2, 2], &[255; 16]);
                self.texture = Some(ctx.load_texture("preview", img, TextureOptions::LINEAR));
            }
            if let Some(tex) = &mut self.texture {
                let img = ColorImage::filled([2, 2], Color32::RED);
                tex.set(img, TextureOptions::LINEAR);
                ui.add(egui::Image::from_texture(&*tex).max_width(320.0));
                let _ = (tex.id(), tex.resolution_vec2(), tex.resolution());
            }

            let mut settings_open = false;
            egui::Window::new("设置")
                .open(&mut settings_open)
                .resizable(false)
                .show(&ctx, |ui| {
                    ui.label("窗口设置");
                });

            let bottom = ui.label("滚动到底部");
            bottom.scroll_to_me(Some(egui::Align::Center));

            if ui.button("置顶").clicked() {
                self.always_on_top = !self.always_on_top;
                let level = if self.always_on_top {
                    WindowLevel::AlwaysOnTop
                } else {
                    WindowLevel::Normal
                };
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(level));
            }
            if ui.button("关闭").clicked() {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        });

        if send_now {
            self.send_draft();
        }
    }
}

// ---------------------------------------------------------------------------
// snow
// ---------------------------------------------------------------------------

fn noise_handshake_demo() -> Result<(), Box<dyn std::error::Error>> {
    let params: snow::params::NoiseParams = "Noise_XX_25519_ChaChaPoly_BLAKE2s".parse()?;
    let builder = snow::Builder::new(params);
    let keypair = builder.generate_keypair()?;
    let static_private: Vec<u8> = keypair.private;
    let static_public: Vec<u8> = keypair.public;

    let mut initiator = snow::Builder::new("Noise_XX_25519_ChaChaPoly_BLAKE2s".parse()?)
        .local_private_key(&static_private)?
        .build_initiator()?;
    let mut responder = snow::Builder::new("Noise_XX_25519_ChaChaPoly_BLAKE2s".parse()?)
        .local_private_key(&static_private)?
        .build_responder()?;

    let mut buf = vec![0u8; 65535];
    let mut payload = vec![0u8; 65535];

    // -> e
    let n = initiator.write_message(&[], &mut buf)?;
    responder.read_message(&buf[..n], &mut payload)?;

    // <- e, ee, s, es
    let n = responder.write_message(&[], &mut buf)?;
    initiator.read_message(&buf[..n], &mut payload)?;
    let remote = initiator.get_remote_static().map(|s| s.to_vec());

    // -> s, se
    let n = initiator.write_message(&[], &mut buf)?;
    responder.read_message(&buf[..n], &mut payload)?;
    let remote2 = responder.get_remote_static().map(|s| s.to_vec());
    let _ = (remote, remote2, static_public);

    let mut t1 = initiator.into_transport_mode()?;
    let mut t2 = responder.into_transport_mode()?;

    let n = t1.write_message(b"hello", &mut buf)?;
    let m = t2.read_message(&buf[..n], &mut payload)?;
    assert_eq!(&payload[..m], b"hello");

    // AEAD additional data API
    let n = t1.write_message_with_additional_data(b"ad", b"hello", &mut buf)?;
    let m = t2.read_message_with_additional_data(b"ad", &buf[..n], &mut payload)?;
    let _ = m;
    Ok(())
}

// ---------------------------------------------------------------------------
// xcap
// ---------------------------------------------------------------------------

fn capture_primary() -> Result<(), Box<dyn std::error::Error>> {
    let monitor = xcap::Monitor::all()?
        .into_iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .ok_or("no primary monitor")?;
    let _name: String = monitor.name()?;
    let _friendly: String = monitor.friendly_name()?;
    let (x, y): (i32, i32) = (monitor.x()?, monitor.y()?);
    let (w, h): (u32, u32) = (monitor.width()?, monitor.height()?);
    let _scale: f32 = monitor.scale_factor()?;
    let _ = (x, y, w, h);
    let image: image::RgbaImage = monitor.capture_image()?;
    let _ = image.dimensions();
    let region = monitor.capture_region(0, 0, 100, 100)?;
    let _ = region;
    Ok(())
}

use xcap::{Monitor, XCapError, XCapResult};

pub fn list_monitors() -> XCapResult<Vec<(u32, String, i32, i32, u32, u32, bool)>> {
    let mut out = Vec::new();
    for m in Monitor::all()? {
        out.push((m.id()?, m.name()?, m.x()?, m.y()?, m.width()?, m.height()?, m.is_primary()?));
    }
    Ok(out)
}

pub fn primary_monitor() -> XCapResult<Monitor> {
    Monitor::all()?
        .into_iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .ok_or_else(|| XCapError::new("no primary monitor"))
}

pub fn grab_primary() -> Result<image::RgbaImage, XCapError> {
    let m = primary_monitor()?;
    let frame = m.capture_image()?;
    let _ = (m.friendly_name()?, m.scale_factor()?);
    Ok(frame)
}

pub fn grab_region(x: u32, y: u32, w: u32, h: u32) -> XCapResult<image::RgbaImage> {
    primary_monitor()?.capture_region(x, y, w, h)
}

fn save_probe(frame: &image::RgbaImage) -> Result<(), image::ImageError> {
    frame.save("capture.png")
}

async fn spawn_blocking_capture() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let handle = tokio::task::spawn_blocking(|| -> Result<image::RgbaImage, String> {
        let m = xcap::Monitor::all()
            .map_err(|e| e.to_string())?
            .into_iter()
            .find(|m| m.is_primary().unwrap_or(false))
            .ok_or_else(|| "no primary monitor".to_owned())?;
        m.capture_image().map_err(|e| e.to_string())
    });
    let image = handle.await.map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
    let _ = image;
    Ok(())
}

// ---------------------------------------------------------------------------
// enigo
// ---------------------------------------------------------------------------

fn enigo_demo() -> Result<(), Box<dyn std::error::Error>> {
    use enigo::{
        Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings,
    };
    let mut enigo = Enigo::new(&Settings::default())?;
    enigo.move_mouse(500, 200, Coordinate::Abs)?;
    enigo.button(Button::Left, Direction::Click)?;
    enigo.button(Button::Right, Direction::Press)?;
    enigo.button(Button::Right, Direction::Release)?;
    enigo.move_mouse(10, -5, Coordinate::Rel)?;
    enigo.scroll(3, Axis::Vertical)?;
    enigo.scroll(-2, Axis::Horizontal)?;
    enigo.key(Key::Control, Direction::Press)?;
    enigo.key(Key::Unicode('c'), Direction::Click)?;
    enigo.key(Key::Control, Direction::Release)?;
    enigo.text("你好，world\n")?;
    let (w, h) = enigo.main_display()?;
    let (mx, my) = enigo.location()?;
    let _ = (w, h, mx, my);
    Ok(())
}

// ---------------------------------------------------------------------------
// rfd
// ---------------------------------------------------------------------------

fn rfd_demo() {
    use rfd::FileDialog;
    let picked = FileDialog::new()
        .add_filter("图片", &["png", "jpg", "jpeg"])
        .set_title("选择图片")
        .pick_file();
    let folder = FileDialog::new().set_directory(".").pick_folder();
    let save = FileDialog::new()
        .add_filter("JPEG", &["jpg", "jpeg"])
        .set_file_name("capture.jpg")
        .save_file();
    let _ = (picked, folder, save);
}

// ---------------------------------------------------------------------------
// directories
// ---------------------------------------------------------------------------

fn dirs_demo() {
    use directories::{BaseDirs, ProjectDirs, UserDirs};
    if let Some(base) = BaseDirs::new() {
        let _: &std::path::Path = base.home_dir();
        let _ = base.config_dir();
        let _ = base.data_dir();
        let _ = base.cache_dir();
        let _ = base.data_local_dir();
    }
    if let Some(user) = UserDirs::new() {
        let _ = user.home_dir();
        let _ = user.download_dir();
        let _ = user.document_dir();
        let _ = user.picture_dir();
        let _ = user.desktop_dir();
    }
    if let Some(proj) = ProjectDirs::from("com", "LanLink", "LanLink") {
        let _ = proj.config_dir();
        let _ = proj.data_dir();
        let _ = proj.cache_dir();
        let _ = proj.data_local_dir();
    }
}

// ---------------------------------------------------------------------------
// image
// ---------------------------------------------------------------------------

fn encode_jpeg(rgb: &image::RgbaImage) -> image::ImageResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
    enc.encode_image(rgb)?;
    Ok(out)
}

fn encode_jpeg_dynamic(img: &image::DynamicImage) -> image::ImageResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 75);
    let rgb = img.to_rgb8();
    enc.encode(rgb.as_raw(), rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)?;
    Ok(out)
}

fn decode_image(bytes: &[u8]) -> image::ImageResult<image::RgbaImage> {
    let dynimg = image::load_from_memory(bytes)?;
    let _ = dynimg.width();
    let _ = dynimg.height();
    let _ = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)?;
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .decode()?;
    let _ = reader;
    Ok(dynimg.to_rgba8())
}

fn rgba_to_color_image(img: &image::RgbaImage) -> egui::ColorImage {
    let (w, h) = img.dimensions();
    egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], img.as_raw())
}

fn dropped_file_bytes_demo(ctx: &egui::Context) {
    let handles: Vec<egui::DroppedFileHandle> = ctx.input(|i| i.raw.dropped_files.clone());
    for handle in handles {
        let path = handle.path().to_path_buf();
        match handle.bytes() {
            Ok(bytes) => {
                let _ = (path, bytes.len());
            }
            Err(err) => {
                let _ = (path, err);
            }
        }
    }
    let hovered: Vec<egui::HoveredFile> = ctx.input(|i| i.raw.hovered_files.clone());
    for f in hovered {
        let _ = (f.path, f.mime);
    }
}

use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};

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
    pub fn click(&mut self, button: Button) -> Result<(), enigo::InputError> {
        self.enigo.button(button, Direction::Click)
    }
    pub fn scroll_vertical(&mut self, dy: i32) -> Result<(), enigo::InputError> {
        self.enigo.scroll(dy, Axis::Vertical)
    }
    pub fn key(&mut self, key: Key, down: bool) -> Result<(), enigo::InputError> {
        self.enigo.key(key, if down { Direction::Press } else { Direction::Release })
    }
    pub fn ctrl_click_char(&mut self, c: char) -> Result<(), enigo::InputError> {
        self.enigo.key(Key::Control, Direction::Press)?;
        self.enigo.key(Key::Unicode(c), Direction::Click)?;
        self.enigo.key(Key::Control, Direction::Release)
    }
    pub fn type_text(&mut self, text: &str) -> Result<(), enigo::InputError> {
        self.enigo.text(text)
    }
    pub fn display_size(&self) -> Result<(i32, i32), enigo::InputError> {
        self.enigo.main_display()
    }
}

pub fn denormalize(u: f32, v: f32, w: i32, h: i32) -> (i32, i32) {
    let x = (u.clamp(0.0, 1.0) * (w - 1).max(1) as f32).round() as i32;
    let y = (v.clamp(0.0, 1.0) * (h - 1).max(1) as f32).round() as i32;
    (x, y)
}

fn assert_send<T: Send>() {}
fn assert_sync<T: Sync>() {}
fn assert_clone<T: Clone>() {}

fn auto_trait_checks() {
    // xcap::Monitor is !Send + !Sync on Windows (windows 0.62 HMONITOR contains *mut c_void).
    // assert_send::<xcap::Monitor>();
    // assert_sync::<xcap::Monitor>();
    assert_clone::<xcap::Monitor>();
    assert_send::<enigo::Enigo>();
    assert_sync::<enigo::Enigo>();
    assert_send::<snow::TransportState>();
    assert_send::<snow::HandshakeState>();
    assert_send::<egui::Context>();
    assert_sync::<egui::Context>();
    assert_clone::<egui::Context>();
    assert_send::<image::RgbaImage>();
    assert_send::<rfd::FileDialog>();
}

// Keep otherwise-unused functions referenced.
fn _unused() {
    let _ = (auto_trait_checks, rgba_to_color_image, dropped_file_bytes_demo);
    let _ = noise_handshake_demo;
    let _ = capture_primary;
    let _ = spawn_blocking_capture;
    let _ = enigo_demo;
    let _ = rfd_demo;
    let _ = dirs_demo;
    let _ = encode_jpeg(&image::RgbaImage::new(1, 1));
    let _ = encode_jpeg_dynamic(&image::DynamicImage::new_rgb8(1, 1));
    let _ = decode_image(&[]);
}
