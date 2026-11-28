//! Whole-file Classic conversion. The plan and each job are shared with the CLI.

use std::path::{Path, PathBuf};
use std::sync::mpsc;

use eframe::egui;
use uocf::classic::mul_convert::{ConversionJob, ConversionPlan, Direction, MultiLayout};

pub(crate) struct ConvertPanel {
    source: Option<PathBuf>,
    output: Option<PathBuf>,
    template: Option<PathBuf>,
    direction: Direction,
    multi_layout: Option<MultiLayout>,
    initialized: bool,
    jobs: Vec<ConversionJob>,
    status: Vec<JobStatus>,
    error: Option<String>,
    worker: Option<mpsc::Receiver<JobUpdate>>,
    pending: Option<PendingConversion>,
}

impl Default for ConvertPanel {
    fn default() -> Self {
        Self {
            source: None,
            output: None,
            template: None,
            direction: Direction::Extract,
            multi_layout: None,
            initialized: false,
            jobs: Vec::new(),
            status: Vec::new(),
            error: None,
            worker: None,
            pending: None,
        }
    }
}

#[derive(Clone)]
enum JobStatus {
    Ready,
    Queued,
    Running,
    Done,
    Failed(String),
}

enum JobUpdate {
    Started(usize),
    Finished(usize, Result<(), String>),
}

struct PendingConversion {
    indices: Vec<usize>,
    existing: Vec<PathBuf>,
}

impl ConvertPanel {
    pub(crate) fn poll(&mut self) {
        let Some(worker) = &self.worker else { return };
        loop {
            match worker.try_recv() {
                Ok(JobUpdate::Started(index)) => self.status[index] = JobStatus::Running,
                Ok(JobUpdate::Finished(index, result)) => {
                    self.status[index] = match result {
                        Ok(()) => JobStatus::Done,
                        Err(error) => JobStatus::Failed(error),
                    };
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    for status in &mut self.status {
                        if matches!(status, JobStatus::Queued | JobStatus::Running) {
                            *status = JobStatus::Failed("The conversion stopped before reporting a result.".into());
                        }
                    }
                    break;
                }
            }
        }
    }

    pub(crate) fn show(&mut self, ui: &mut egui::Ui, configured_source: Option<&Path>) {
        if !self.initialized {
            self.source = configured_source.map(Path::to_path_buf);
            self.initialized = true;
            self.refresh();
        }
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Convert Classic files");
            let busy = self.worker.is_some();
            let changed = ui.add_enabled_ui(!busy, |ui| self.options(ui, configured_source)).inner;
            if changed {
                self.refresh();
            }
            ui.separator();

            let ready: Vec<_> = self.jobs.iter().enumerate()
                .filter_map(|(index, job)| job.blocked.is_none().then_some(index)).collect();
            let can_run = !busy && self.output.is_some();
            let mut selection = None;
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(can_run && !ready.is_empty(), egui::Button::new("Convert All")).clicked() {
                    selection = Some(ready);
                }
                if busy {
                    ui.spinner();
                    ui.label("Converting…");
                } else if self.output.is_none() {
                    ui.label("Choose an output folder.");
                }
            });
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if self.jobs.is_empty() && self.error.is_none() {
                if self.source.is_some() {
                    ui.label("No convertible files found for this direction.");
                } else {
                    ui.label("Choose a Classic source folder.");
                }
            }
            if let Some(index) = self.rows(ui, can_run) {
                selection = Some(vec![index]);
            }
            if let Some(indices) = selection {
                self.request_conversion(indices, ui.ctx());
            }
            self.confirm_replacement(ui.ctx());
        });
    }

    fn options(&mut self, ui: &mut egui::Ui, configured_source: Option<&Path>) -> bool {
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            changed |= ui.selectable_value(&mut self.direction, Direction::Extract, "UOP to MUL").changed();
            changed |= ui.selectable_value(&mut self.direction, Direction::Pack, "MUL to UOP").changed();
            changed |= ui.button("Refresh files").clicked();
        });
        let field_width = (ui.available_width() * 0.55).clamp(120.0, 580.0);
        egui::Grid::new("classic_conversion_paths").show(ui, |ui| {
            ui.label("Source folder");
            changed |= path_picker(ui, "conversion_source", &mut self.source, field_width);
            if let Some(source) = configured_source {
                if ui.button("Use Classic path").clicked() {
                    self.source = Some(source.to_path_buf());
                    changed = true;
                }
            }
            ui.end_row();
            ui.label("Output folder");
            changed |= path_picker(ui, "conversion_output", &mut self.output, field_width);
            ui.end_row();
            if self.direction == Direction::Pack {
                ui.label("UOP template folder").on_hover_text("Optional. Use the original packages to preserve map layout, gump names, and multi metadata.");
                changed |= path_picker(ui, "conversion_template", &mut self.template, field_width);
                ui.end_row();
                ui.label("Multi MUL layout");
                egui::ComboBox::from_id_salt("conversion_multi_layout")
                    .selected_text(match self.multi_layout {
                        None => "Auto-detect",
                        Some(MultiLayout::Legacy) => "Legacy (12-byte parts)",
                        Some(MultiLayout::HighSeas) => "High Seas (16-byte parts)",
                    })
                    .show_ui(ui, |ui| {
                        changed |= ui.selectable_value(&mut self.multi_layout, None, "Auto-detect").changed();
                        changed |= ui.selectable_value(&mut self.multi_layout, Some(MultiLayout::Legacy), "Legacy").changed();
                        changed |= ui.selectable_value(&mut self.multi_layout, Some(MultiLayout::HighSeas), "High Seas").changed();
                    });
                ui.end_row();
            }
        });
        changed
    }

    fn refresh(&mut self) {
        self.error = None;
        self.jobs.clear();
        self.status.clear();
        if let Some(source) = &self.source {
            // A destination is required to run. Use the source for file-name previews until one is selected.
            let output = self.output.as_deref().unwrap_or(source);
            let template = self.template.as_deref().filter(|_| self.direction == Direction::Pack);
            match ConversionPlan::detect(source, output, self.direction, template, self.multi_layout) {
                Ok(plan) => {
                    self.status = vec![JobStatus::Ready; plan.jobs.len()];
                    self.jobs = plan.jobs;
                }
                Err(error) => self.error = Some(format!("{error:#}")),
            }
        }
    }

    fn rows(&self, ui: &mut egui::Ui, can_run: bool) -> Option<usize> {
        if self.jobs.is_empty() {
            return None;
        }
        let mut selected = None;
        let status_width = (ui.available_width() * 0.24).clamp(155.0, 320.0);
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("classic_conversion_jobs").striped(true).spacing([16.0, 6.0]).show(ui, |ui| {
                for heading in ["Asset", "Input files", "Output files", "Status", ""] {
                    ui.strong(heading);
                }
                ui.end_row();
                for (index, job) in self.jobs.iter().enumerate() {
                    ui.label(&job.label);
                    file_names(ui, &job.inputs, |_| false);
                    file_names(ui, &job.outputs, |path| job.is_optional_output(path));
                    ui.vertical(|ui| {
                        ui.set_max_width(status_width);
                        if let Some(reason) = &job.blocked {
                            ui.colored_label(ui.visuals().warn_fg_color, reason);
                        } else {
                            match &self.status[index] {
                                JobStatus::Ready => ui.label("Ready"),
                                JobStatus::Queued => ui.label("Queued"),
                                JobStatus::Running => ui.label("Converting…"),
                                JobStatus::Done => ui.label("Converted"),
                                JobStatus::Failed(error) => ui.colored_label(ui.visuals().error_fg_color, error),
                            };
                        }
                    });
                    if ui.add_enabled(can_run && job.blocked.is_none(), egui::Button::new("Convert")).clicked() {
                        selected = Some(index);
                    }
                    ui.end_row();
                }
            });
        });
        selected
    }

    fn request_conversion(&mut self, indices: Vec<usize>, ctx: &egui::Context) {
        let existing: Vec<_> = indices.iter().flat_map(|&index| &self.jobs[index].outputs)
            .filter(|path| path.symlink_metadata().is_ok()).cloned().collect();
        if existing.is_empty() {
            self.start(indices, ctx);
        } else {
            self.pending = Some(PendingConversion { indices, existing });
        }
    }

    fn confirm_replacement(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending else { return };
        let response = egui::Modal::new(egui::Id::new("confirm_conversion_overwrite")).show(ctx, |ui| {
            ui.heading("Replace existing output files?");
            egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                for path in &pending.existing {
                    ui.label(path.display().to_string());
                }
            });
            ui.horizontal(|ui| {
                (ui.button("Replace and convert").clicked(), ui.button("Cancel").clicked())
            }).inner
        });
        let (confirmed, cancelled) = response.inner;
        if confirmed {
            let pending = self.pending.take().expect("confirmation has pending jobs");
            self.start(pending.indices, ctx);
        } else if cancelled || response.should_close() {
            self.pending = None;
        }
    }

    fn start(&mut self, indices: Vec<usize>, ctx: &egui::Context) {
        let jobs: Vec<_> = indices.iter().map(|&index| (index, self.jobs[index].clone())).collect();
        let (sender, receiver) = mpsc::channel();
        let ctx = ctx.clone();
        let spawn = std::thread::Builder::new().name("classic-file-conversion".into()).spawn(move || {
            for (index, job) in jobs {
                if sender.send(JobUpdate::Started(index)).is_err() {
                    break;
                }
                ctx.request_repaint();
                let result = job.run().map_err(|error| format!("{error:#}"));
                if sender.send(JobUpdate::Finished(index, result)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
            drop(sender);
            ctx.request_repaint();
        });
        match spawn {
            Ok(_) => {
                self.error = None;
                self.worker = Some(receiver);
                for index in indices {
                    self.status[index] = JobStatus::Queued;
                }
            }
            Err(error) => self.error = Some(format!("Could not start conversion: {error}")),
        }
    }
}

fn path_picker(ui: &mut egui::Ui, id: &str, path: &mut Option<PathBuf>, width: f32) -> bool {
    ui.horizontal(|ui| {
        let mut text = path.as_deref().map_or_else(String::new, |path| path.to_string_lossy().into_owned());
        let mut changed = ui.add(egui::TextEdit::singleline(&mut text).id_salt(id).desired_width(width)).changed();
        if changed {
            *path = (!text.is_empty()).then(|| PathBuf::from(text));
        }
        if ui.button("Browse…").clicked() {
            let mut dialog = crate::dialog::file_dialog();
            if let Some(dir) = path.as_deref().filter(|dir| dir.is_dir()) {
                dialog = dialog.set_directory(dir);
            }
            if let Some(dir) = dialog.pick_folder() {
                *path = Some(dir);
                changed = true;
            }
        }
        changed
    }).inner
}

fn file_names(ui: &mut egui::Ui, paths: &[PathBuf], optional: impl Fn(&Path) -> bool) {
    ui.vertical(|ui| {
        for path in paths {
            let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
            let text = if optional(path) { format!("{name} (if present)") } else { name.into_owned() };
            ui.add(egui::Label::new(text).wrap_mode(egui::TextWrapMode::Extend))
                .on_hover_text(path.display().to_string());
        }
    });
}
