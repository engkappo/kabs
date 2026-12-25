use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui;
use kabs_core::{BenchRow, Error, Job, Overwrite, Report};

use crate::browser::{self, Browser};
use crate::compress::{self, Form};
use crate::task::{Done, Task};
use crate::util::{folder_for, reveal, size};

/// How the program was launched.
pub enum Start {
    Home,
    Open(PathBuf),
    Compress(Vec<PathBuf>),
    ExtractHere(PathBuf),
    SelfExtract(PathBuf),
}

enum Screen {
    Home,
    Compress,
    Browse(Box<Browser>),
    Unpack { archive: PathBuf, dest: String },
    Bench(Vec<BenchRow>),
}

/// A question for the password, and what to retry with it.
struct Ask {
    password: String,
    retry: Retry,
}

enum Retry {
    Open(PathBuf),
    Job(Box<Job>),
}

pub struct App {
    screen: Screen,
    form: Form,
    task: Option<Task>,
    ask: Option<Ask>,
    /// Outcome of the last job, shown until dismissed.
    result: Option<Result<Report, String>>,
    /// Program to build once the current compression finishes.
    pending_sfx: Option<PathBuf>,
    /// A job to start on the next frame.
    queued: Option<Job>,
}

fn extract_job(archive: PathBuf, dest: PathBuf, selection: Vec<String>, pw: Option<String>) -> Job {
    Job::Extract {
        archive,
        dest,
        selection,
        password: pw,
        overwrite: Overwrite::Rename,
    }
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, start: Start) -> Self {
        cc.egui_ctx.set_zoom_factor(1.1);
        let mut app = Self {
            screen: Screen::Home,
            form: Form::default(),
            task: None,
            ask: None,
            result: None,
            pending_sfx: None,
            queued: None,
        };
        let ctx = &cc.egui_ctx;
        match start {
            Start::Home => {}
            Start::Open(path) => app.open(ctx, path),
            Start::Compress(paths) => app.compress(paths),
            Start::ExtractHere(archive) => {
                let job = extract_job(archive.clone(), folder_for(&archive), Vec::new(), None);
                app.task = Some(Task::job(ctx, "Extracting", job));
            }
            Start::SelfExtract(exe) => {
                let dest = folder_for(&exe).to_string_lossy().into_owned();
                app.screen = Screen::Unpack { archive: exe, dest };
            }
        }
        app
    }

    fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.result = None;
        self.task = Some(Task::list(ctx, path, None));
    }

    fn compress(&mut self, paths: Vec<PathBuf>) {
        if !matches!(self.screen, Screen::Compress) {
            self.form = Form::default();
        }
        self.form.add(paths);
        self.result = None;
        self.screen = Screen::Compress;
    }

    fn start(&mut self, ctx: &egui::Context, title: &str, job: Job) {
        self.result = None;
        self.task = Some(Task::job(ctx, title, job));
    }

    fn finished(&mut self, ctx: &egui::Context, done: Done) {
        match done {
            Done::Listed {
                path,
                password,
                result,
            } => match result {
                Ok(listing) => {
                    self.screen = Screen::Browse(Box::new(Browser::new(path, password, listing)));
                }
                Err(Error::PasswordRequired) => {
                    self.ask = Some(Ask {
                        password: String::new(),
                        retry: Retry::Open(path),
                    });
                }
                Err(Error::WrongPassword) => {
                    self.result = Some(Err(Error::WrongPassword.to_string()));
                    self.ask = Some(Ask {
                        password: String::new(),
                        retry: Retry::Open(path),
                    });
                }
                Err(e) => {
                    // A damaged archive can still be repaired from here.
                    self.result = Some(Err(e.to_string()));
                    self.offer_repair(&path);
                }
            },
            Done::Job(job, result) => match result {
                Ok(report) => {
                    if let (Some(exe), Some(archive)) = (self.pending_sfx.take(), &report.output) {
                        self.wrap_as_program(ctx, archive.clone(), exe);
                    } else {
                        self.result = Some(Ok(report));
                    }
                }
                Err(Error::PasswordRequired) => {
                    self.ask = Some(Ask {
                        password: String::new(),
                        retry: Retry::Job(job),
                    });
                }
                Err(e) => {
                    self.pending_sfx = None;
                    self.result = Some(Err(e.to_string()));
                }
            },
            Done::Bench(result) => match result {
                Ok(rows) => self.screen = Screen::Bench(rows),
                Err(e) => self.result = Some(Err(e.to_string())),
            },
        }
    }

    fn offer_repair(&mut self, path: &Path) {
        let is_kabs = path.to_string_lossy().contains(".kabs");
        if !is_kabs {
            return;
        }
        let answer = rfd::MessageDialog::new()
            .set_title("Kabs")
            .set_description("This archive looks damaged. Try to repair it?")
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if answer == rfd::MessageDialogResult::Yes {
            self.pick_repair(path);
        }
    }

    fn pick_repair(&mut self, archive: &Path) {
        let name = format!("repaired-{}.kabs", crate::util::archive_stem(archive));
        let output = rfd::FileDialog::new()
            .set_directory(archive.parent().unwrap_or(Path::new(".")))
            .set_file_name(name)
            .save_file();
        if let Some(output) = output {
            // Started on the next frame, when a context is at hand.
            self.ask = None;
            self.screen = Screen::Home;
            self.result = None;
            let job = Job::Repair {
                archive: archive.to_path_buf(),
                output,
            };
            self.queued = Some(job);
        }
    }

    fn wrap_as_program(&mut self, ctx: &egui::Context, archive: PathBuf, output: PathBuf) {
        match std::env::current_exe() {
            Ok(stub) => {
                let job = Job::Sfx {
                    archive,
                    stub,
                    output,
                };
                self.start(ctx, "Creating program", job);
            }
            Err(e) => self.result = Some(Err(e.to_string())),
        }
    }
}

impl App {
    fn home(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(50.0);
            ui.label(egui::RichText::new("Kabs").size(46.0).strong());
            ui.weak("Compress, extract, protect and repair");
            ui.add_space(30.0);
            let big = |text: &str| {
                egui::Button::new(egui::RichText::new(text).size(17.0))
                    .min_size(egui::vec2(280.0, 40.0))
            };
            if ui.add(big("Open an archive")).clicked() {
                let filter = [
                    "kabs", "001", "zip", "7z", "rar", "tar", "gz", "tgz", "xz", "txz", "zst",
                    "bz2", "exe",
                ];
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Archives", &filter)
                    .pick_file()
                {
                    let ctx = ui.ctx().clone();
                    self.open(&ctx, path);
                }
            }
            if ui.add(big("Compress files")).clicked() {
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    self.compress(files);
                }
            }
            if ui.add(big("Compress a folder")).clicked() {
                if let Some(folders) = rfd::FileDialog::new().pick_folders() {
                    self.compress(folders);
                }
            }
            if ui.add(big("Compare compression methods")).clicked() {
                if let Some(file) = rfd::FileDialog::new().pick_file() {
                    self.task = Some(Task::bench(ui.ctx(), file));
                }
            }
            ui.add_space(24.0);
            ui.weak("Drop an archive here to open it, or files to compress them.");
        });
    }

    fn unpack(&mut self, ui: &mut egui::Ui) {
        let Screen::Unpack { archive, dest } = &mut self.screen else {
            return;
        };
        ui.add_space(20.0);
        ui.heading("Self-extracting archive");
        ui.label(archive.file_name().unwrap_or_default().to_string_lossy());
        ui.add_space(14.0);
        ui.label("Extract to");
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(dest).desired_width(440.0));
            if ui.button("Browse").clicked() {
                if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                    *dest = folder.to_string_lossy().into_owned();
                }
            }
        });
        ui.add_space(14.0);
        let button = egui::Button::new(egui::RichText::new("Extract").size(18.0));
        if ui.add_enabled(!dest.trim().is_empty(), button).clicked() {
            let job = extract_job(
                archive.clone(),
                PathBuf::from(dest.trim()),
                Vec::new(),
                None,
            );
            self.queued = Some(job);
        }
    }

    fn bench(&mut self, ui: &mut egui::Ui) {
        let Screen::Bench(rows) = &self.screen else {
            return;
        };
        let mut back = false;
        ui.horizontal(|ui| {
            back = ui.button("< Back").clicked();
            ui.heading("Compression methods on your file");
        });
        ui.separator();
        egui::Grid::new("bench")
            .striped(true)
            .spacing([28.0, 8.0])
            .show(ui, |ui| {
                for title in ["Method", "Level", "Result size", "Ratio", "Pack", "Unpack"] {
                    ui.strong(title);
                }
                ui.end_row();
                for r in rows {
                    ui.label(r.codec);
                    ui.label(r.level.to_string());
                    ui.label(size(r.compressed));
                    ui.label(format!("{:.1}%", r.ratio));
                    ui.label(format!("{:.0} MB/s", r.compress_mb_s));
                    ui.label(format!("{:.0} MB/s", r.decompress_mb_s));
                    ui.end_row();
                }
            });
        if back {
            self.screen = Screen::Home;
        }
    }

    fn browse(&mut self, ui: &mut egui::Ui) {
        let Screen::Browse(view) = &mut self.screen else {
            return;
        };
        let action = view.show(ui);
        let (archive, password) = (view.path.clone(), view.password.clone());
        let ctx = ui.ctx().clone();
        match action {
            browser::Action::None => {}
            browser::Action::Back => self.screen = Screen::Home,
            browser::Action::Extract(selection, dest) => {
                let job = extract_job(archive, dest, selection, password);
                self.start(&ctx, "Extracting", job);
            }
            browser::Action::Test => {
                self.start(&ctx, "Testing", Job::Test { archive, password });
            }
            browser::Action::Protect => {
                let job = Job::Protect {
                    archive,
                    percent: 5,
                };
                self.start(&ctx, "Adding a 5% recovery record", job);
            }
            browser::Action::Repair => self.pick_repair(&archive),
            browser::Action::Sfx => {
                let output = archive.with_extension("exe");
                self.wrap_as_program(&ctx, archive, output);
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if let Some(task) = &self.task {
            egui::Modal::new(egui::Id::unique("task")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.heading(&task.title);
                ui.add(egui::ProgressBar::new(task.progress.fraction()).show_percentage());
                ui.add(egui::Label::new(task.progress.current()).truncate());
                if task.progress.is_cancelled() {
                    ui.weak("Cancelling...");
                } else if ui.button("Cancel").clicked() {
                    task.progress.cancel();
                }
            });
            return;
        }

        if let Some(ask) = &mut self.ask {
            let mut submit = false;
            let mut close = false;
            let wrong = matches!(&self.result, Some(Err(_)));
            egui::Modal::new(egui::Id::unique("password")).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.heading("Password needed");
                if wrong {
                    ui.colored_label(ui.visuals().error_fg_color, "That password did not work.");
                }
                let field = ui.add(egui::TextEdit::singleline(&mut ask.password).password(true));
                submit = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if !submit {
                    field.request_focus();
                }
                ui.horizontal(|ui| {
                    submit |= ui.button("OK").clicked();
                    close = ui.button("Cancel").clicked();
                });
            });
            if submit {
                if let Some(ask) = self.ask.take() {
                    self.result = None;
                    let password = Some(ask.password);
                    match ask.retry {
                        Retry::Open(path) => {
                            self.task = Some(Task::list(ctx, path, password));
                        }
                        Retry::Job(mut job) => {
                            match job.as_mut() {
                                Job::Extract { password: p, .. }
                                | Job::Test { password: p, .. } => {
                                    *p = password;
                                }
                                _ => {}
                            }
                            self.task = Some(Task::job(ctx, "Working", *job));
                        }
                    }
                }
            } else if close {
                self.ask = None;
                self.result = None;
            }
            return;
        }

        if let Some(result) = &self.result {
            let mut close = false;
            egui::Modal::new(egui::Id::unique("result")).show(ctx, |ui| {
                ui.set_width(420.0);
                match result {
                    Ok(report) => {
                        ui.heading("Done");
                        ui.label(&report.message);
                        if report.bytes_in > 0 && report.bytes_out > 0 {
                            ui.weak(format!(
                                "{} -> {}",
                                size(report.bytes_in),
                                size(report.bytes_out)
                            ));
                        }
                        egui::ScrollArea::vertical()
                            .max_height(120.0)
                            .show(ui, |ui| {
                                for warning in &report.warnings {
                                    ui.colored_label(ui.visuals().warn_fg_color, warning);
                                }
                            });
                    }
                    Err(message) => {
                        ui.heading("Something went wrong");
                        ui.colored_label(ui.visuals().error_fg_color, message);
                    }
                }
                ui.horizontal(|ui| {
                    close = ui.button("OK").clicked();
                    if let Ok(Report {
                        output: Some(path), ..
                    }) = result
                    {
                        if ui.button("Open folder").clicked() {
                            reveal(path);
                        }
                    }
                });
            });
            if close {
                self.result = None;
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if let Some(done) = self.task.as_ref().and_then(Task::poll) {
            self.task = None;
            self.finished(&ctx, done);
        }
        if let Some(job) = self.queued.take() {
            let title = match job {
                Job::Repair { .. } => "Repairing",
                _ => "Extracting",
            };
            self.start(&ctx, title, job);
        }
        if self.task.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if !dropped.is_empty() && self.task.is_none() && self.ask.is_none() {
            match &self.screen {
                Screen::Compress => self.form.add(dropped),
                Screen::Unpack { .. } => {}
                _ if dropped.len() == 1 && crate::is_archive(&dropped[0]) => {
                    self.open(&ctx, dropped[0].clone());
                }
                _ => self.compress(dropped),
            }
        }

        egui::CentralPanel::default().show(ui, |ui| match &self.screen {
            Screen::Home => self.home(ui),
            Screen::Browse(_) => self.browse(ui),
            Screen::Unpack { .. } => self.unpack(ui),
            Screen::Bench(_) => self.bench(ui),
            Screen::Compress => match self.form.show(ui) {
                compress::Action::None => {}
                compress::Action::Back => self.screen = Screen::Home,
                compress::Action::Start(job, sfx) => {
                    self.pending_sfx = sfx;
                    let ctx = ui.ctx().clone();
                    self.start(&ctx, "Compressing", *job);
                }
            },
        });
        self.dialogs(&ctx);
    }
}
