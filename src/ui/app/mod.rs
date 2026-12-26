mod controls;

use crate::core::schem::{SchemFormat, export_schem};
use crate::core::voxel::VoxelGrid;
use crate::script::{dsl, prompt};
use crate::ui::atlas::TextureAtlas;
use crate::ui::highlight::highlight_starlark;
use crate::ui::preview::{GpuPreview, PreviewCamera, PreviewMesh, draw_preview};
use eframe::egui::{
    self, Align, Button, Color32, CornerRadius, CursorIcon, FontId, Layout, Margin, RichText,
    Sense, Stroke, TextStyle,
};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

fn config_path() -> PathBuf {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_default();
    let root = if dir.ends_with("target/release") || dir.ends_with("target/debug") {
        dir.parent().and_then(|p| p.parent()).unwrap_or(&dir)
    } else {
        &dir
    };
    root.join("config/tessera.cfg")
}
const CODE_FONT_SIZE: f32 = 13.0;

// Restrained warm-graphite / stone palette: clean, readable, zero neon.
const ACCENT_PRIMARY: Color32 = Color32::from_rgb(46, 105, 153);

const DOT_OK: Color32 = Color32::from_rgb(96, 178, 128);
const DOT_WARN: Color32 = Color32::from_rgb(206, 164, 90);
const DOT_ERR: Color32 = Color32::from_rgb(204, 104, 104);

const PANEL_BG: Color32 = Color32::from_rgb(24, 26, 31);
const GUTTER_BG: Color32 = Color32::from_rgb(20, 22, 26);
const SURFACE_BG: Color32 = Color32::from_rgb(31, 34, 41);
const SUBHEADER_BG: Color32 = Color32::from_rgb(27, 30, 36);
const BORDER_COL: Color32 = Color32::from_rgb(46, 51, 61);
const PRIMARY_TEXT: Color32 = Color32::from_rgb(220, 225, 234);
const MUTED_TEXT: Color32 = Color32::from_rgb(142, 149, 162);

enum CompileMsg {
    Ok {
        revision: u64,
        grid: VoxelGrid,
        mesh: PreviewMesh,
        elapsed: Duration,
        logs: Vec<String>,
        validation_errors: Vec<String>,
    },
    Err {
        revision: u64,
        message: String,
    },
}

pub struct TesseraApp {
    logo: egui::TextureHandle,
    code: String,
    code_revision: u64,
    built_revision: Option<u64>,
    grid: Option<VoxelGrid>,
    atlas: TextureAtlas,
    mesh: PreviewMesh,
    gpu: Option<GpuPreview>,
    camera: PreviewCamera,
    split_ratio: f32,
    scene: usize,
    drafts: [Option<String>; 4],
    settings_tab: usize,
    show_settings: bool,
    show_log: bool,
    log: Vec<String>,
    font_size: f32,
    layout: usize,
    status: String,
    validation_errors: Vec<String>,
    last_build_summary: String,
    is_error: bool,

    compile_rx: Option<Receiver<CompileMsg>>,
    progress_rx: Option<Receiver<f32>>,
    compile_progress: f32,
    fade_start: Option<Instant>,
    data_version: i32,
    format: SchemFormat,
    schem_name: String,
    export_dir: Option<PathBuf>,
    texture_source: Option<PathBuf>,
}

impl TesseraApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_theme(&cc.egui_ctx);
        let icon = crate::icon();
        let logo = cc.egui_ctx.load_texture(
            "tessera-logo",
            egui::ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            ),
            egui::TextureOptions::LINEAR,
        );
        let mut app = Self {
            logo,
            code: prompt::DEFAULT_SCRIPT.to_string(),
            code_revision: 0,
            built_revision: None,
            grid: None,
            atlas: TextureAtlas::fallback(&cc.egui_ctx),
            mesh: PreviewMesh::empty(),
            gpu: cc.gl.as_ref().and_then(GpuPreview::new),
            camera: PreviewCamera::default(),
            split_ratio: 0.46,
            show_settings: false,
            scene: 0,
            drafts: Default::default(),
            settings_tab: 0,
            show_log: false,
            log: Vec::new(),
            font_size: 14.,
            layout: 1,
            status: "Ready".to_string(),
            validation_errors: Vec::new(),
            last_build_summary: String::new(),
            is_error: false,

            compile_rx: None,
            progress_rx: None,
            compile_progress: 0.0,
            fade_start: None,
            data_version: crate::core::registry::DATA_VERSION,
            format: SchemFormat::SpongeV3,
            schem_name: "build".to_string(),
            export_dir: None,
            texture_source: None,
        };
        app.load_config(&cc.egui_ctx);
        app.start_compile();
        app
    }

    fn load_config(&mut self, ctx: &egui::Context) {
        let Ok(text) = fs::read_to_string(config_path())
            .or_else(|_| fs::read_to_string(config_path().with_file_name("schemforge.cfg")))
            .or_else(|_| fs::read_to_string("tessera.cfg"))
            .or_else(|_| fs::read_to_string("schemforge.cfg"))
        else {
            return;
        };
        for line in text.lines() {
            if let Some((k, v)) = line.split_once('=') {
                let val = v.trim();
                match k.trim() {
                    "grid" => self.camera.show_grid = val == "true",
                    "edges" => self.camera.show_edges = val == "true",
                    "textures" => self.camera.use_textures = val == "true",
                    "font_size" => {
                        self.font_size = val.parse::<f32>().unwrap_or(14.).clamp(11., 22.)
                    }
                    "data_version" => {
                        if let Ok(dv) = val.parse::<i32>() {
                            self.data_version = dv;
                        }
                    }
                    "split_ratio" => {
                        if let Ok(r) = val.parse::<f32>() {
                            self.split_ratio = r.clamp(0.20, 0.80);
                        }
                    }
                    "format" => {
                        self.format = if val == "v2" {
                            SchemFormat::SpongeV2
                        } else {
                            SchemFormat::SpongeV3
                        };
                    }
                    "schem_name" if !val.is_empty() => self.schem_name = val.to_string(),
                    "export_dir" => {
                        let p = PathBuf::from(val);
                        if p.is_dir() {
                            self.export_dir = Some(p);
                        }
                    }
                    "texture_source" if !val.is_empty() => {
                        let p = PathBuf::from(val);
                        if p.exists() {
                            self.try_load_textures(ctx, p);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn save_config(&self) {
        let fmt = match self.format {
            SchemFormat::SpongeV3 => "v3",
            SchemFormat::SpongeV2 => "v2",
        };
        let dir = self
            .export_dir
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let tex = self
            .texture_source
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let content = format!(
            "data_version={}\nsplit_ratio={:.3}\nformat={}\nschem_name={}\nexport_dir={}\ntexture_source={}\n",
            self.data_version, self.split_ratio, fmt, self.schem_name, dir, tex
        );
        let content = format!(
            "{content}grid={}\nedges={}\ntextures={}\nfont_size={}\n",
            self.camera.show_grid, self.camera.show_edges, self.camera.use_textures, self.font_size
        );
        let path = config_path();
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(path, content);
    }

    fn try_load_textures(&mut self, ctx: &egui::Context, path: PathBuf) {
        let res = if path.is_dir() {
            TextureAtlas::load_from_dir(ctx, &path)
        } else {
            TextureAtlas::load_from_jar(ctx, &path)
        };
        match res {
            Ok(atlas) => {
                let count = atlas.lookup.count;
                self.atlas = atlas;
                self.texture_source = Some(path);
                self.camera.use_textures = true;
                self.rebuild_mesh();
                self.status = format!("Loaded {count} Minecraft textures");
                self.is_error = false;
            }
            Err(e) => {
                self.status = format!("Could not load textures: {e}");
                self.is_error = true;
            }
        }
    }

    fn rebuild_mesh(&mut self) {
        if let Some(grid) = &self.grid {
            self.mesh = PreviewMesh::from_grid(grid, &self.atlas.lookup, self.camera.use_textures);
            self.fade_start = Some(Instant::now());
        }
    }

    fn start_compile(&mut self) {
        if self.compile_rx.is_some() {
            return;
        }
        let cleaned = strip_markdown_fences(&self.code);
        if cleaned != self.code {
            self.code = cleaned;
        }
        self.built_revision = None;
        let code = self.code.clone();
        let revision = self.code_revision;
        let lookup = self.atlas.lookup.clone();
        let use_tex = self.camera.use_textures;
        let (tx, rx) = mpsc::channel();
        let (progress_tx, progress_rx) = mpsc::channel();
        self.compile_rx = Some(rx);
        self.progress_rx = Some(progress_rx);
        self.compile_progress = 0.0;

        thread::spawn(move || {
            let t0 = Instant::now();
            let msg = match dsl::eval_script(&code, Some(&progress_tx)) {
                Ok(out) => {
                    let mesh = PreviewMesh::from_grid(&out.grid, &lookup, use_tex);
                    CompileMsg::Ok {
                        revision,
                        grid: out.grid,
                        mesh,
                        elapsed: t0.elapsed(),
                        logs: out.logs,
                        validation_errors: out.validation_errors,
                    }
                }
                Err(message) => CompileMsg::Err { revision, message },
            };
            let _ = tx.send(msg);
        });
    }

    fn poll_compile(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.progress_rx {
            while let Ok(p) = rx.try_recv() {
                self.compile_progress = p;
            }
        }

        let Some(rx) = &self.compile_rx else { return };
        match rx.try_recv() {
            Ok(CompileMsg::Ok {
                revision,
                grid,
                mesh,
                elapsed,
                logs,
                validation_errors,
            }) => {
                if revision != self.code_revision {
                    self.compile_rx = None;
                    self.progress_rx = None;
                    self.compile_progress = 0.0;
                    self.status =
                        "Script changed during the build. Press Ctrl+Enter to rebuild.".to_string();
                    self.is_error = false;
                    ctx.request_repaint();
                    return;
                }
                let blocks = grid.cells.len();
                let dims = grid
                    .bounds()
                    .map(|b| format!("{}x{}x{}", b.width(), b.height(), b.depth()))
                    .unwrap_or_else(|| "0x0x0".to_string());
                self.mesh = mesh;
                self.grid = Some(grid);
                self.built_revision = Some(revision);
                self.compile_rx = None;
                self.progress_rx = None;
                self.compile_progress = 1.0;
                self.fade_start = Some(Instant::now());
                self.last_build_summary = format!("{dims}   ·   {blocks} blocks");

                self.log = logs;
                self.validation_errors = validation_errors;
                self.status = format!("Built in {:.0} ms", elapsed.as_secs_f64() * 1000.);
                self.is_error = false;
                ctx.request_repaint();
            }
            Ok(CompileMsg::Err { revision, message }) => {
                if revision != self.code_revision {
                    self.status =
                        "Script changed during the build. Press Ctrl+Enter to rebuild.".to_string();
                    self.is_error = false;
                } else {
                    self.status = message;
                    self.validation_errors.clear();
                    self.is_error = true;
                }
                self.compile_rx = None;
                self.progress_rx = None;
                self.compile_progress = 0.0;
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint(),
            Err(mpsc::TryRecvError::Disconnected) => {
                self.status =
                    "Build worker stopped unexpectedly. Check script inputs and retry.".into();
                self.is_error = true;
                self.compile_progress = 0.0;
                self.compile_rx = None;
                self.progress_rx = None;
            }
        }
    }

    fn export(&mut self) {
        if self.built_revision != Some(self.code_revision) {
            self.status = "Build the current script first (Ctrl+Enter)".into();
            self.is_error = true;
            return;
        }
        let Some(grid) = &self.grid else {
            self.status = "Compile a build first".to_string();
            self.is_error = true;
            return;
        };
        let safe_name: String = self
            .schem_name
            .trim()
            .trim_end_matches(".schem")
            .chars()
            .filter(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        let safe_name = if safe_name.is_empty() {
            "build"
        } else {
            safe_name.as_str()
        };
        let target_path = if let Some(dir) = &self.export_dir {
            Some(dir.join(format!("{safe_name}.schem")))
        } else {
            rfd::FileDialog::new()
                .set_file_name(format!("{safe_name}.schem"))
                .add_filter("WorldEdit Schematic", &["schem"])
                .save_file()
        };
        let Some(path) = target_path else { return };
        match export_schem(grid, &path, self.data_version, self.format) {
            Ok(stats) => {
                self.status = format!(
                    "Saved {} · {}×{}×{} · {} blocks ({} block states)",
                    path.display(),
                    stats.width,
                    stats.height,
                    stats.length,
                    stats.non_air_blocks,
                    stats.unique_block_states
                );
                self.is_error = false;
            }
            Err(e) => {
                self.status = format!("Export failed: {e}");
                self.is_error = true;
            }
        }
    }

    fn draw_editor_pane(&mut self, ui: &mut egui::Ui, width: f32, height: f32) {
        let line_count = self.code.bytes().filter(|&b| b == b'\n').count() + 1;
        ui.allocate_ui_with_layout(
            egui::vec2(width, height),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_min_size(egui::vec2(width, height));
                ui.set_max_size(egui::vec2(width, height));
                egui::Frame::NONE
                    .fill(SUBHEADER_BG)
                    .inner_margin(Margin::symmetric(12, 6))
                    .stroke(Stroke::new(1.0_f32, BORDER_COL))
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 9.;
                                ui.strong("Starlark");
                                ui.colored_label(MUTED_TEXT, if line_count == 1 { "1 line".to_owned() } else {format!("{line_count} lines")});
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .small_button("Copy prompt")
                                        .on_hover_text(
                                            "Copy instructions for generating Starlark scripts for Minecraft Java 26.4",
                                        )
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(prompt::SYSTEM_PROMPT.to_owned());
                                        self.status = "Prompt copied to clipboard".into();
                                    }
                                });
                            },
                        );
                    });
                let avail_h = ui.available_height().max(40.0);
                egui::Frame::NONE.fill(PANEL_BG).show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(("code_vscroll", self.scene))
                        .max_height(avail_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.horizontal_top(|ui| {
                                ui.spacing_mut().item_spacing.x = 0.0;
                                let digits = line_count.to_string().len().max(2);
                                let gutter_w = (digits as f32 * 8.0 + 18.0).max(36.0);
                                let mut nums = String::with_capacity(line_count * (digits + 1));
                                for n in 1..=line_count {
                                    if n > 1 {
                                        nums.push('\n');
                                    }
                                    nums.push_str(&format!("{n:>digits$}"));
                                }
                                egui::Frame::NONE
                                    .fill(GUTTER_BG)
                                    .inner_margin(Margin {
                                        left: 8,
                                        right: 10,
                                        top: 10,
                                        bottom: 10,
                                    })
                                    .show(ui, |ui| {
                                        ui.set_min_width(gutter_w);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(nums)
                                                    .font(FontId::monospace(self.font_size))
                                                    .color(Color32::from_rgb(113, 123, 139)),
                                            )
                                            .selectable(false),
                                        );
                                    });
                                let mut layouter = |ui: &egui::Ui, text: &str, _wrap_width: f32| {
                                    let mut job = highlight_starlark(text, self.font_size);
                                    job.wrap.max_width = f32::INFINITY;
                                    ui.fonts(|f| f.layout_job(job))
                                };
                                egui::ScrollArea::horizontal()
                                    .id_salt(("code_hscroll", self.scene))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        let min_code_w = (width - gutter_w - 22.0).max(160.0);
                                        let response = ui.add_sized(
                                            egui::vec2(min_code_w, avail_h),
                                            egui::TextEdit::multiline(&mut self.code)
                                                .id_salt(("code", self.scene))
                                                .code_editor()
                                                .frame(false)
                                                .margin(Margin::same(10))
                                                .lock_focus(true)
                                                .layouter(&mut layouter),
                                        );
                                        if response.changed() {
                                            self.code_revision = self.code_revision.wrapping_add(1);
                                        }
                                    });
                            });
                        });
                });
            },
        );
    }

    fn draw_preview_pane(
        &mut self,
        ctx: &egui::Context,
        ui: &mut egui::Ui,
        width: f32,
        height: f32,
    ) {
        let fade_alpha = match self.fade_start {
            Some(t0) => {
                let dt = t0.elapsed().as_secs_f32();
                if dt < 0.16 {
                    ctx.request_repaint();
                    (0.25 + (dt / 0.16) * 0.75).min(1.0)
                } else {
                    self.fade_start = None;
                    1.0
                }
            }
            None => 1.0,
        };
        let is_compiling = self.compile_rx.is_some();
        let progress = self.compile_progress;
        ui.allocate_ui_with_layout(
            egui::vec2(width, height),
            Layout::top_down(Align::LEFT),
            |ui| {
                ui.set_min_size(egui::vec2(width, height));
                ui.set_max_size(egui::vec2(width, height));
                egui::Frame::NONE
                    .fill(SUBHEADER_BG)
                    .inner_margin(Margin::symmetric(12, 6))
                    .stroke(Stroke::new(1.0_f32, BORDER_COL))
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 22.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 10.;
                                ui.strong("3D");
                                if width > 385. {
                                    ui.colored_label(MUTED_TEXT, &self.last_build_summary);
                                }
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("Reset view").clicked() {
                                        self.reset_view();
                                    }
                                    if width > 520.
                                        && ui.checkbox(&mut self.camera.show_grid, "Grid").changed()
                                    {
                                        self.save_config();
                                    }
                                });
                            },
                        );
                    });
                draw_preview(
                    ui,
                    &self.mesh,
                    self.gpu.as_ref(),
                    &self.atlas,
                    &mut self.camera,
                    fade_alpha,
                    is_compiling,
                    progress,
                );
            },
        );
    }
}

impl eframe::App for TesseraApp {
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let (Some(gpu), Some(gl)) = (self.gpu.take(), gl) {
            gpu.destroy(gl);
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_compile(ctx);
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::Enter)) {
            self.start_compile();
        }
        if ctx.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::S)) {
            self.export();
        }

        self.toolbar(ctx);
        self.status_bar(ctx);
        self.settings(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(PANEL_BG))
            .show(ctx, |ui| {
                let total = ui.available_size();
                if self.layout == 0 {
                    self.draw_editor_pane(ui, total.x, total.y);
                    return;
                }
                if self.layout == 2 {
                    self.draw_preview_pane(ctx, ui, total.x, total.y);
                    return;
                }
                let sep_w = 6.0_f32;
                let usable_w = (total.x - sep_w).max(520.0);
                let left_w =
                    (usable_w * self.split_ratio).clamp(260.0, (usable_w - 260.0).max(260.0));
                let right_w = (usable_w - left_w).max(240.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    self.draw_editor_pane(ui, left_w, total.y);
                    let (sep_rect, sep_resp) =
                        ui.allocate_exact_size(egui::vec2(sep_w, total.y), Sense::drag());
                    let active = sep_resp.hovered() || sep_resp.dragged();
                    if active {
                        ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
                    }
                    if sep_resp.dragged() {
                        let new_left = left_w + sep_resp.drag_delta().x;
                        self.split_ratio = (new_left / usable_w).clamp(0.20, 0.80);
                    }
                    if sep_resp.drag_stopped() {
                        self.save_config();
                    }
                    let sep_col = if active { ACCENT_PRIMARY } else { BORDER_COL };
                    ui.painter().rect_filled(sep_rect, 0.0, PANEL_BG);
                    let cx = sep_rect.center().x;
                    ui.painter().line_segment(
                        [
                            egui::pos2(cx, sep_rect.top()),
                            egui::pos2(cx, sep_rect.bottom()),
                        ],
                        Stroke::new(if active { 2.0_f32 } else { 1.0_f32 }, sep_col),
                    );
                    self.draw_preview_pane(ctx, ui, right_w, total.y);
                });
            });
    }
}

fn draw_status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = PANEL_BG;
    visuals.window_fill = SURFACE_BG;
    visuals.window_corner_radius = CornerRadius::same(6);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, PRIMARY_TEXT);
    visuals.extreme_bg_color = GUTTER_BG;
    visuals.faint_bg_color = SURFACE_BG;
    visuals.widgets.noninteractive.bg_fill = SURFACE_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_COL);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, PRIMARY_TEXT);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(38, 42, 50);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(38, 42, 50);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_COL);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(3);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(48, 53, 63);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(48, 53, 63);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(3);
    visuals.widgets.active.bg_fill = Color32::from_rgb(56, 62, 74);
    visuals.widgets.active.corner_radius = CornerRadius::same(3);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(78, 126, 178, 90);
    ctx.set_visuals(visuals);
    let mut style = (*ctx.style()).clone();
    style
        .text_styles
        .insert(TextStyle::Body, FontId::proportional(13.5));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::proportional(13.0));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::monospace(CODE_FONT_SIZE));
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.interact_size.y = 26.0;
    ctx.set_style(style);
}

fn strip_markdown_fences(input: &str) -> String {
    let trimmed = input.trim();
    if let Some(after_open) = trimmed.strip_prefix("```") {
        let body_start = after_open.find('\n').map_or(0, |n| n + 1);
        let body = &after_open[body_start..];
        if let Some(end_idx) = body.rfind("```") {
            return body[..end_idx].trim().to_string();
        }
    }
    input.to_string()
}
