use super::*;

pub(super) const SCENES: [(&str, &str); 4] = [
    ("Frostfall", prompt::DEFAULT_SCRIPT),
    ("Village", prompt::VILLAGE_SCRIPT),
    ("Riverside", prompt::RIVERSIDE_SCRIPT),
    ("Чистый лист", ""),
];

impl TesseraApp {
    pub(super) fn reset_view(&mut self) {
        self.camera = PreviewCamera {
            show_grid: self.camera.show_grid,
            show_edges: self.camera.show_edges,
            use_textures: self.camera.use_textures,
            ..Default::default()
        };
    }

    fn switch_scene(&mut self, index: usize) {
        if index == self.scene {
            return;
        }
        self.drafts[self.scene] = Some(std::mem::take(&mut self.code));
        self.scene = index;
        self.code = self.drafts[index]
            .take()
            .unwrap_or_else(|| SCENES[index].1.into());
        self.code_revision = self.code_revision.wrapping_add(1);
        self.built_revision = None;
        self.validation_errors.clear();
        self.grid = None;
        self.mesh = PreviewMesh::empty();
        self.last_build_summary.clear();
        self.log.clear();
        self.is_error = false;
        self.reset_view();
        self.status = "Введите код и нажмите Ctrl+Enter".into();
        if !self.code.trim().is_empty() {
            self.start_compile();
        }
    }

    pub(super) fn toolbar(&mut self, ctx: &egui::Context) {
        let busy = self.compile_rx.is_some();
        egui::TopBottomPanel::top("toolbar")
            .frame(
                egui::Frame::NONE
                    .fill(SURFACE_BG)
                    .inner_margin(Margin::symmetric(14, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.image((self.logo.id(), egui::vec2(28., 28.)));
                    ui.label(RichText::new("Tessera").size(17.).strong());
                    ui.separator();
                    let mut scene = self.scene;
                    ui.add_enabled_ui(!busy, |ui| {
                        egui::ComboBox::from_id_salt("examples")
                            .width(134.)
                            .selected_text(SCENES[scene].0)
                            .show_ui(ui, |ui| {
                                ui.weak("Схематики");
                                for (i, (title, _)) in SCENES.iter().enumerate() {
                                    ui.selectable_value(&mut scene, i, *title);
                                }
                            })
                            .response
                            .on_hover_text("Черновики сохраняются до закрытия приложения");
                    });
                    self.switch_scene(scene);
                    if ui.available_width() > 660. {
                        ui.separator();
                        for (n, title) in ["Код", "Вместе", "3D"].iter().enumerate() {
                            ui.selectable_value(&mut self.layout, n, *title);
                        }
                    } else {
                        ui.menu_button("Вид", |ui| {
                            for (n, title) in ["Код", "Вместе", "3D"].iter().enumerate() {
                                ui.selectable_value(&mut self.layout, n, *title);
                            }
                        });
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Настройки").clicked() {
                            self.show_settings = !self.show_settings;
                        }
                        if ui
                            .add_enabled(
                                self.built_revision == Some(self.code_revision),
                                Button::new("Экспорт .schem"),
                            )
                            .on_hover_text("Ctrl+S")
                            .on_disabled_hover_text("Сначала соберите код")
                            .clicked()
                        {
                            self.export();
                        }
                        let title = if busy {
                            "Сборка…"
                        } else {
                            "Собрать"
                        };
                        if ui
                            .add_enabled(
                                !busy,
                                Button::new(RichText::new(title).color(Color32::WHITE).strong())
                                    .fill(ACCENT_PRIMARY),
                            )
                            .on_hover_text("Ctrl+Enter")
                            .clicked()
                        {
                            self.start_compile();
                        }
                    });
                });
            });
    }

    pub(super) fn settings(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let mut open = true;
        egui::Window::new("Настройки").open(&mut open).collapsible(false).resizable(false)
            .default_size([480.,320.]).anchor(egui::Align2::CENTER_CENTER,[0.,0.]).show(ctx,|ui|{
                ui.set_width(470.);
                ui.spacing_mut().item_spacing.y=9.;
                ui.horizontal(|ui|{
                    for (i,t) in ["Экспорт","Предпросмотр","Редактор"].iter().enumerate(){
                        ui.selectable_value(&mut self.settings_tab,i,*t);
                    }
                });
                ui.separator();
                let mut changed=false;
                match self.settings_tab {
                    0=>{
                        ui.label("Имя файла");
                        ui.horizontal(|ui|{
                            changed|=ui.text_edit_singleline(&mut self.schem_name).changed();
                            ui.weak(".schem");
                        });
                        ui.add_space(6.);
                        ui.label("Папка WorldEdit");
                        ui.weak(self.export_dir.as_ref().map(|p|p.display().to_string()).unwrap_or_else(||"Выбирать при каждом экспорте".into()));
                        ui.horizontal(|ui|{
                            if ui.button("Выбрать папку…").clicked(){
                                if let Some(dir)=rfd::FileDialog::new().pick_folder(){self.export_dir=Some(dir);changed=true;}
                            }
                            if self.export_dir.is_some() && ui.button("Сбросить").clicked(){self.export_dir=None;changed=true;}
                        });
                        ui.separator();
                        ui.horizontal(|ui|{
                            ui.label("Формат");
                            changed|=ui.radio_value(&mut self.format,SchemFormat::SpongeV3,"Sponge v3").changed();
                            changed|=ui.radio_value(&mut self.format,SchemFormat::SpongeV2,"Sponge v2").changed();
                        });
                        ui.horizontal(|ui|{
                            ui.label("DataVersion");
                            changed|=ui.add(egui::DragValue::new(&mut self.data_version).range(1500..=99999)).changed();
                            if ui.button("Java 26.4").clicked(){self.data_version=crate::core::registry::DATA_VERSION;changed=true;}
                        });
                    }
                    1=>{
                        changed|=ui.checkbox(&mut self.camera.show_grid,"Сетка").changed();
                        changed|=ui.checkbox(&mut self.camera.show_edges,"Контуры граней").changed();
                        ui.separator();
                        ui.label(format!("Текстуры и модели   ·   {} текстур",self.atlas.lookup.count));
                        if let Some(path)=&self.texture_source{ui.weak(path.display().to_string());}
                        ui.add_enabled_ui(self.compile_rx.is_none(),|ui|{
                            if ui.add_enabled(self.atlas.lookup.count>0,egui::Checkbox::new(&mut self.camera.use_textures,"Показывать текстуры")).changed(){
                                self.rebuild_mesh();changed=true;
                            }
                            ui.horizontal(|ui|{
                                if ui.button("Клиент или ресурспак…").clicked(){
                                    if let Some(p)=rfd::FileDialog::new().add_filter("Minecraft",&["jar","zip"]).pick_file(){self.try_load_textures(ctx,p);changed=true;}
                                }
                                if ui.button("Папка PNG…").clicked(){
                                    if let Some(p)=rfd::FileDialog::new().pick_folder(){self.try_load_textures(ctx,p);changed=true;}
                                }
                            });
                        });
                        ui.weak("Для точной формы декора выберите JAR клиента. Папка PNG содержит только текстуры.");
                    }
                    _=>{
                        changed|=ui.add(egui::Slider::new(&mut self.font_size,11.0..=22.0).text("Размер шрифта").step_by(1.)).changed();
                        changed|=ui.add(egui::Slider::new(&mut self.split_ratio,0.2..=0.8).text("Доля редактора")).changed();
                        ui.separator();
                        ui.label("Ctrl+Enter     Собрать схему");
                        ui.label("Ctrl+S             Экспортировать .schem");
                        ui.weak("Переключение схем сохраняет правки в памяти до выхода из программы.");
                    }
                }
                if changed{self.save_config();}
                ui.separator();
                ui.horizontal(|ui|{ui.with_layout(Layout::right_to_left(Align::Center),|ui|{if ui.button("Готово").clicked(){self.show_settings=false;}});});
            });
        self.show_settings &= open && !ctx.input(|i| i.key_pressed(egui::Key::Escape));
    }

    pub(super) fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status")
            .frame(
                egui::Frame::NONE
                    .fill(SURFACE_BG)
                    .inner_margin(Margin::symmetric(12, 5)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let busy = self.compile_rx.is_some();
                    let stale = self.built_revision != Some(self.code_revision);
                    draw_status_dot(
                        ui,
                        if self.is_error {
                            DOT_ERR
                        } else if stale || !self.validation_errors.is_empty() {
                            DOT_WARN
                        } else {
                            DOT_OK
                        },
                    );
                    let label = if busy {
                        format!("Сборка {:.0}%", 100. * self.compile_progress)
                    } else if self.is_error {
                        "Ошибка сборки или экспорта".into()
                    } else if stale && self.grid.is_some() {
                        "Код изменён. Обновите сборку".into()
                    } else {
                        self.status.clone()
                    };
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width() * 0.55, 22.),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add(egui::Label::new(label).truncate());
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .selectable_label(
                                self.show_log,
                                if self.validation_errors.is_empty() {
                                    "Журнал".into()
                                } else {
                                    format!("Замечания  ·  {}", self.validation_errors.len())
                                },
                            )
                            .clicked()
                        {
                            self.show_log = !self.show_log;
                        }
                        ui.add(
                            egui::Label::new(RichText::new(self.format_name()).color(MUTED_TEXT))
                                .truncate(),
                        );
                    });
                });
                if self.show_log || self.is_error {
                    ui.separator();
                    if ui.small_button("Копировать отчёт").clicked() {
                        ctx.copy_text(format!(
                            "{}\n{}\n{}",
                            self.status,
                            self.validation_errors.join("\n"),
                            self.log.join("\n")
                        ));
                    }
                    egui::ScrollArea::vertical()
                        .max_height(155.)
                        .show(ui, |ui| {
                            if self.is_error {
                                ui.colored_label(DOT_ERR, &self.status);
                            }
                            for msg in &self.validation_errors {
                                ui.colored_label(DOT_WARN, msg);
                            }
                            for line in &self.log {
                                ui.monospace(line);
                            }
                        });
                }
            });
    }
    fn format_name(&self) -> String {
        let v = if self.format == SchemFormat::SpongeV3 {
            3
        } else {
            2
        };
        format!("{} · Sponge v{v}", self.schem_name)
    }
}
