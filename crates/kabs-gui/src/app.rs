use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

use eframe::egui;
use egui_phosphor::regular as icons;
use kabs_core::names::{archive_stem, folder_for, is_archive, new_archive_path};
use kabs_core::{BenchRow, CompressOptions, Error, Format, Job, Overwrite, Report};

use crate::browser::{self, Browser};
use crate::compress::{self, Form};
use crate::lang::{colored, heading, shaped, sized, weak, Lang};
use crate::task::{Done, Task};
use crate::theme::{self, palette};
use crate::util::{reveal, size};
use crate::widgets::{action, card, header, input, preferences, tile, Kind};

/// How the program was launched.
pub enum Start {
    Home,
    Open(PathBuf),
    Compress(Vec<PathBuf>),
    /// Make an archive of these straight away, beside them.
    Add(Vec<PathBuf>, Format),
    /// Ask where to, then extract.
    Extract(Vec<PathBuf>),
    /// Extract into the folder each archive is in.
    ExtractHere(Vec<PathBuf>),
    /// Extract each into a folder named after it.
    ExtractEach(Vec<PathBuf>),
    SelfExtract(PathBuf),
}

impl Start {
    /// Whether there is nothing to ask before starting.
    pub fn runs_at_once(&self) -> bool {
        matches!(
            self,
            Start::Add(..) | Start::ExtractHere(_) | Start::ExtractEach(_)
        )
    }
}

enum Screen {
    Home,
    Compress,
    Browse(Box<Browser>),
    Unpack {
        archives: Vec<PathBuf>,
        dest: String,
    },
    Bench(Vec<BenchRow>),
    /// Behind a job from the right-click menu.
    Blank,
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
    /// Jobs to run one after another, starting on the next frame.
    queue: VecDeque<Job>,
    /// Files and warnings of the jobs of a queue that have finished.
    so_far: (u64, u64, Vec<String>),
    /// Started from the right-click menu: close once the work is done.
    errand: bool,
    lang: Lang,
    /// Folder to return to when an edited archive is read again.
    return_to: Option<String>,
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
        theme::install(&cc.egui_ctx);
        let mut app = Self {
            screen: Screen::Home,
            form: Form::default(),
            task: None,
            ask: None,
            result: None,
            pending_sfx: None,
            queue: VecDeque::new(),
            so_far: Default::default(),
            errand: false,
            lang: Lang::load(),
            return_to: None,
        };
        let ctx = &cc.egui_ctx;
        match start {
            Start::Home => {}
            Start::Open(path) => app.open(ctx, path),
            Start::Compress(paths) => app.compress(paths),
            Start::Add(inputs, format) => {
                let output = new_archive_path(&inputs, format.extension());
                let options = CompressOptions {
                    format,
                    ..Default::default()
                };
                app.run_errand([Job::Compress {
                    inputs,
                    output,
                    options,
                }]);
            }
            Start::ExtractHere(archives) => app.run_errand(archives.into_iter().map(|archive| {
                let dest = archive.parent().unwrap_or(Path::new(".")).to_path_buf();
                extract_job(archive, dest, Vec::new(), None)
            })),
            Start::ExtractEach(archives) => app.run_errand(archives.into_iter().map(|archive| {
                let dest = folder_for(&archive);
                extract_job(archive, dest, Vec::new(), None)
            })),
            Start::Extract(archives) => {
                // One archive gets its own folder; several share theirs.
                let dest = match archives.as_slice() {
                    [only] => folder_for(only),
                    _ => archives
                        .first()
                        .and_then(|a| a.parent())
                        .unwrap_or(Path::new("."))
                        .to_path_buf(),
                };
                app.errand = true;
                app.screen = Screen::Unpack {
                    archives,
                    dest: dest.to_string_lossy().into_owned(),
                };
            }
            Start::SelfExtract(exe) => {
                let dest = folder_for(&exe).to_string_lossy().into_owned();
                app.screen = Screen::Unpack {
                    archives: vec![exe],
                    dest,
                };
            }
        }
        app
    }

    /// Jobs chosen from the right-click menu.
    fn run_errand(&mut self, jobs: impl IntoIterator<Item = Job>) {
        self.errand = true;
        self.screen = Screen::Blank;
        self.queue.extend(jobs);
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
                    let mut view = Browser::new(path, password, listing);
                    if let Some(folder) = self.return_to.take() {
                        view.enter(folder);
                    }
                    self.screen = Screen::Browse(Box::new(view));
                }
                Err(Error::PasswordRequired) => {
                    self.ask = Some(Ask {
                        password: String::new(),
                        retry: Retry::Open(path),
                    });
                }
                Err(Error::WrongPassword) => {
                    self.result = Some(Err(self.describe(&Error::WrongPassword)));
                    self.ask = Some(Ask {
                        password: String::new(),
                        retry: Retry::Open(path),
                    });
                }
                Err(e) => {
                    // A damaged archive can still be repaired from here.
                    self.result = Some(Err(self.describe(&e)));
                    self.offer_repair(&path);
                }
            },
            Done::Job(job, result) => match result {
                Ok(mut report) => {
                    if let (Some(exe), Some(archive)) = (self.pending_sfx.take(), &report.output) {
                        self.wrap_as_program(ctx, archive.clone(), exe);
                        return;
                    }
                    let summary = self.summary_of(&job, &report);
                    let (jobs, files, warnings) = &mut self.so_far;
                    if !self.queue.is_empty() {
                        *jobs += 1;
                        *files += report.files;
                        warnings.append(&mut report.warnings);
                        return;
                    }
                    report.message = summary;
                    if *jobs > 0 {
                        report.files += std::mem::take(files);
                        report.warnings.splice(0..0, warnings.drain(..));
                        let archives = std::mem::take(jobs) + 1;
                        report.message = match self.lang {
                            Lang::En => {
                                format!("Extracted {} files from {archives} archives", report.files)
                            }
                            Lang::Ar => {
                                format!("تم فك {} ملف من {archives} أرشيف", report.files)
                            }
                        };
                        report.bytes_in = 0;
                    }
                    // Like other archivers: nothing to read, so just close.
                    if self.errand && report.warnings.is_empty() {
                        return;
                    }
                    // "30 B -> 2.9 MB" would only puzzle after adding one file.
                    if matches!(*job, Job::Update { .. }) {
                        report.bytes_in = 0;
                    }
                    self.result = Some(Ok(report));
                    match *job {
                        // Read an edited archive again to show what is in it now.
                        Job::Update {
                            archive, password, ..
                        } => self.task = Some(Task::list(ctx, archive, password)),
                        // Carry on with the repaired copy.
                        Job::Repair { output, .. } => {
                            self.task = Some(Task::list(ctx, output, None));
                        }
                        _ => {}
                    }
                }
                Err(Error::PasswordRequired) => {
                    self.ask = Some(Ask {
                        password: String::new(),
                        retry: Retry::Job(job),
                    });
                }
                // Ask again rather than give up on a mistyped password.
                Err(Error::WrongPassword)
                    if matches!(*job, Job::Update { .. } | Job::Extract { .. }) =>
                {
                    self.result = Some(Err(self.describe(&Error::WrongPassword)));
                    self.ask = Some(Ask {
                        password: String::new(),
                        retry: Retry::Job(job),
                    });
                }
                Err(e) => {
                    self.pending_sfx = None;
                    self.return_to = None;
                    let mut message = self.describe(&e);
                    // Say which of several archives it was.
                    if !self.queue.is_empty() || self.so_far.0 > 0 {
                        if let Job::Extract { archive, .. } = job.as_ref() {
                            let name = archive.file_name().unwrap_or_default();
                            message = format!("{}: {message}", name.to_string_lossy());
                        }
                    }
                    self.queue.clear();
                    self.so_far = Default::default();
                    // Cancelling an errand needs no message.
                    if !(self.errand && matches!(e, Error::Cancelled)) {
                        self.result = Some(Err(message));
                    }
                }
            },
            Done::Bench(result) => match result {
                Ok(rows) => self.screen = Screen::Bench(rows),
                Err(e) => self.result = Some(Err(self.describe(&e))),
            },
        }
    }

    /// An error in the chosen language.
    fn describe(&self, error: &Error) -> String {
        let ar = match error {
            Error::PasswordRequired => "هذا الأرشيف مشفر ويحتاج إلى كلمة المرور".to_string(),
            Error::WrongPassword => "كلمة المرور خاطئة أو الأرشيف تالف".to_string(),
            Error::Corrupt(detail) => format!("الأرشيف تالف: {detail}"),
            Error::Cancelled => "تم الإلغاء".to_string(),
            Error::Io(detail) => format!("خطأ في قراءة أو كتابة الملف: {detail}"),
            Error::Other(detail) => format!("تعذر إتمام العملية: {detail}"),
        };
        // The core words its advice for the command line; here it is a button.
        match self.lang {
            Lang::En => error
                .to_string()
                .replace("try `repair`", "use More > Repair archive"),
            Lang::Ar => ar.replace("try `repair`", "المزيد ثم إصلاح الأرشيف"),
        }
    }

    /// What a finished job did, in the chosen language.
    fn summary_of(&self, job: &Job, report: &Report) -> String {
        if self.lang == Lang::En {
            return report.message.clone();
        }
        let name = report
            .output
            .as_deref()
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy();
        match job {
            Job::Compress { .. } => format!("تم إنشاء {name} ({} ملف)", report.files),
            Job::Extract { .. } => format!("تم فك {} ملف إلى {name}", report.files),
            Job::Test { .. } => format!("لا توجد أخطاء ({} ملف)", report.files),
            Job::Update { .. } => format!("تم تحديث {name}"),
            Job::Protect { .. } => "تمت إضافة سجل الاسترداد".to_string(),
            Job::Repair { .. } => format!("تم إصلاح الأرشيف وحفظه باسم {name}"),
            Job::Sfx { .. } => format!("تم إنشاء الملف التنفيذي {name}"),
        }
    }

    fn offer_repair(&mut self, path: &Path) {
        let is_kabs = path.to_string_lossy().contains(".kabs");
        if !is_kabs {
            return;
        }
        let answer = rfd::MessageDialog::new()
            .set_title("Kabs")
            .set_description(self.lang.t(
                "This archive looks damaged. Try to repair it?",
                "يبدو أن هذا الأرشيف تالف. هل تريد محاولة إصلاحه؟",
            ))
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if answer == rfd::MessageDialogResult::Yes {
            self.pick_repair(path);
        }
    }

    fn pick_repair(&mut self, archive: &Path) {
        let name = format!("repaired-{}.kabs", archive_stem(archive));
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
            self.queue.push_back(job);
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
                let title = self.lang.t("Creating program", "جارٍ إنشاء الملف التنفيذي");
                self.start(ctx, title, job);
            }
            Err(e) => self.result = Some(Err(e.to_string())),
        }
    }

    /// Add files to the archive on screen, or delete entries from it.
    fn edit(&mut self, ctx: &egui::Context, add: Vec<PathBuf>, remove: Vec<String>) {
        let Screen::Browse(view) = &self.screen else {
            return;
        };
        let question = if add.is_empty() {
            format!(
                "{} ({})",
                self.lang.t(
                    "Delete the selected items from the archive?",
                    "حذف العناصر المحددة من الأرشيف؟"
                ),
                remove.len()
            )
        } else {
            format!(
                "{} ({})",
                self.lang.t(
                    "Add to this archive? Files with the same name are replaced.",
                    "إضافة إلى هذا الأرشيف؟ سيتم استبدال الملفات التي لها نفس الاسم."
                ),
                add.len()
            )
        };
        let answer = rfd::MessageDialog::new()
            .set_title("Kabs")
            .set_description(question)
            .set_buttons(rfd::MessageButtons::YesNo)
            .show();
        if answer != rfd::MessageDialogResult::Yes {
            return;
        }
        let job = Job::Update {
            archive: view.path.clone(),
            add,
            into: view.folder().to_string(),
            remove,
            password: view.password.clone(),
            level: 3,
        };
        self.return_to = Some(view.folder().to_string());
        let title = self.lang.t("Updating the archive", "جارٍ تحديث الأرشيف");
        self.start(ctx, title, job);
    }
}

impl App {
    fn home(&mut self, ui: &mut egui::Ui) {
        // Theme and language sit in the far corner.
        let far = if self.lang.rtl() {
            egui::Layout::left_to_right(egui::Align::Center)
        } else {
            egui::Layout::right_to_left(egui::Align::Center)
        };
        let corner = egui::vec2(ui.available_width(), 36.0);
        let mut lang = self.lang;
        ui.allocate_ui_with_layout(corner, far, |ui| preferences(ui, &mut lang, true));
        self.lang = lang;

        const TILE: egui::Vec2 = egui::vec2(300.0, 88.0);
        let width = TILE.x * 2.0 + 12.0;
        ui.vertical_centered(|ui| {
            ui.add_space(18.0);
            let mark = egui::RichText::new(icons::PACKAGE)
                .size(56.0)
                .color(palette(ui).accent);
            ui.label(mark);
            ui.label(sized(ui, lang.t("Kabs", "كبس"), 34.0));
            let tagline = lang.t(
                "Compress, extract, protect and repair",
                "ضغط وفك وحماية وإصلاح",
            );
            ui.label(weak(ui, tagline));
            ui.add_space(22.0);
        });

        let margin = ((ui.available_width() - width) / 2.0).max(0.0);
        let mut chosen = None;
        for pair in [0, 2] {
            let line = egui::vec2(ui.available_width(), TILE.y);
            ui.allocate_ui_with_layout(line, lang.flow(), |ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.add_space(margin);
                for number in pair..pair + 2 {
                    let (icon, title, hint, kind) = match number {
                        0 => (
                            icons::FOLDER_OPEN,
                            lang.t("Open an archive", "فتح أرشيف"),
                            lang.t("Look inside and extract", "عرض المحتويات وفك الضغط"),
                            Kind::Primary,
                        ),
                        1 => (
                            icons::FILES,
                            lang.t("Compress files", "ضغط ملفات"),
                            lang.t("Pick one or more files", "اختر ملفاً أو أكثر"),
                            Kind::Normal,
                        ),
                        2 => (
                            icons::FOLDER_PLUS,
                            lang.t("Compress a folder", "ضغط مجلد"),
                            lang.t("A folder and everything in it", "المجلد وكل ما بداخله"),
                            Kind::Normal,
                        ),
                        _ => (
                            icons::CHART_BAR,
                            lang.t("Compare methods", "مقارنة طرق الضغط"),
                            lang.t("Try them on your own file", "جرّبها على ملف من ملفاتك"),
                            Kind::Normal,
                        ),
                    };
                    if tile(ui, lang, TILE, icon, title, hint, kind).clicked() {
                        chosen = Some(number);
                    }
                }
            });
        }
        ui.vertical_centered(|ui| {
            ui.add_space(20.0);
            let hint = lang.t(
                "Or drop files anywhere on this window.",
                "أو اسحب الملفات إلى أي مكان في هذه النافذة.",
            );
            ui.label(weak(ui, hint));
            ui.add_space(14.0);
            let publisher = concat!("Kabs ", env!("CARGO_PKG_VERSION"), "  ·  TechSense");
            ui.label(weak(ui, publisher));
        });

        match chosen {
            Some(0) => {
                let filter = [
                    "kabs", "001", "zip", "7z", "rar", "tar", "gz", "tgz", "xz", "txz", "zst",
                    "bz2", "exe",
                ];
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter(lang.t("Archives", "ملفات الأرشيف"), &filter)
                    .pick_file()
                {
                    let ctx = ui.ctx().clone();
                    self.open(&ctx, path);
                }
            }
            Some(1) => {
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    self.compress(files);
                }
            }
            Some(2) => {
                if let Some(folders) = rfd::FileDialog::new().pick_folders() {
                    self.compress(folders);
                }
            }
            Some(_) => {
                if let Some(file) = rfd::FileDialog::new().pick_file() {
                    let title = lang.t("Comparing", "جارٍ المقارنة");
                    self.task = Some(Task::bench(ui.ctx(), title, file));
                }
            }
            None => {}
        }
    }

    fn unpack(&mut self, ui: &mut egui::Ui) {
        let mut lang = self.lang;
        let errand = self.errand;
        let Screen::Unpack { archives, dest } = &mut self.screen else {
            return;
        };
        let name = match archives.as_slice() {
            [only] => only
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            many => format!("{} {}", many.len(), lang.t("archives", "أرشيف")),
        };
        let far = if lang.rtl() {
            egui::Layout::left_to_right(egui::Align::Center)
        } else {
            egui::Layout::right_to_left(egui::Align::Center)
        };
        let corner = egui::vec2(ui.available_width(), 36.0);
        ui.allocate_ui_with_layout(corner, far, |ui| preferences(ui, &mut lang, true));
        ui.add_space(30.0);
        let mut start = false;
        card(ui, lang, |ui| {
            let title = if errand {
                lang.t("Extract files", "فك الملفات")
            } else {
                lang.t("Self-extracting archive", "أرشيف ذاتي الفك")
            };
            ui.label(heading(ui, title));
            ui.label(weak(ui, &name));
            ui.add_space(8.0);
            ui.label(shaped(ui, lang.t("Extract to", "فك الضغط إلى")));
            lang.row(ui, |ui| {
                input(ui, egui::TextEdit::singleline(dest).desired_width(520.0));
                let browse = lang.t("Browse", "استعراض");
                if action(ui, icons::FOLDER_OPEN, browse, true, Kind::Normal).clicked() {
                    if let Some(folder) = rfd::FileDialog::new().pick_folder() {
                        *dest = folder.to_string_lossy().into_owned();
                    }
                }
            });
            ui.add_space(8.0);
            let label = lang.t("Extract", "فك الضغط");
            let ready = !dest.trim().is_empty();
            start = action(ui, icons::EXPORT, label, ready, Kind::Primary).clicked();
        });
        if start {
            let dest = PathBuf::from(dest.trim());
            let jobs = archives
                .iter()
                .map(|a| extract_job(a.clone(), dest.clone(), Vec::new(), None));
            self.queue.extend(jobs);
            if errand {
                self.screen = Screen::Blank;
            }
        }
        self.lang = lang;
    }

    fn bench(&mut self, ui: &mut egui::Ui) {
        let mut lang = self.lang;
        let title = lang.t("Compression methods on your file", "طرق الضغط على ملفك");
        let back = header(ui, &mut lang, title, "");
        self.lang = lang;
        let Screen::Bench(rows) = &self.screen else {
            return;
        };
        // Columns are listed in reading order and mirrored for Arabic.
        let cells = |ui: &mut egui::Ui, mut cells: [String; 6]| {
            if lang.rtl() {
                cells.reverse();
            }
            for cell in cells {
                ui.label(shaped(ui, &cell));
            }
            ui.end_row();
        };
        card(ui, lang, |ui| {
            egui::Grid::new("bench")
                .striped(true)
                .spacing([34.0, 10.0])
                .show(ui, |ui| {
                    let titles = [
                        lang.t("Method", "الطريقة"),
                        lang.t("Level", "المستوى"),
                        lang.t("Result size", "الحجم الناتج"),
                        lang.t("Ratio", "النسبة"),
                        lang.t("Pack", "سرعة الضغط"),
                        lang.t("Unpack", "سرعة الفك"),
                    ];
                    cells(ui, titles.map(str::to_string));
                    for r in rows {
                        cells(
                            ui,
                            [
                                r.codec.to_string(),
                                r.level.to_string(),
                                size(r.compressed),
                                format!("{:.1}%", r.ratio),
                                format!("{:.0} MB/s", r.compress_mb_s),
                                format!("{:.0} MB/s", r.decompress_mb_s),
                            ],
                        );
                    }
                });
        });
        if back {
            self.screen = Screen::Home;
        }
    }

    fn browse(&mut self, ui: &mut egui::Ui) {
        let Screen::Browse(view) = &mut self.screen else {
            return;
        };
        let action = view.show(ui, &mut self.lang);
        let (archive, password) = (view.path.clone(), view.password.clone());
        let ctx = ui.ctx().clone();
        match action {
            browser::Action::None => {}
            browser::Action::Back => self.screen = Screen::Home,
            browser::Action::Extract(selection, dest) => {
                let job = extract_job(archive, dest, selection, password);
                self.start(&ctx, self.lang.t("Extracting", "جارٍ فك الضغط"), job);
            }
            browser::Action::Test => {
                let title = self.lang.t("Testing", "جارٍ الفحص");
                self.start(&ctx, title, Job::Test { archive, password });
            }
            browser::Action::Protect => {
                let job = Job::Protect {
                    archive,
                    percent: 5,
                };
                let title = self
                    .lang
                    .t("Adding a 5% recovery record", "جارٍ إضافة سجل استرداد 5%");
                self.start(&ctx, title, job);
            }
            browser::Action::Add(files) => self.edit(&ctx, files, Vec::new()),
            browser::Action::Delete(names) => self.edit(&ctx, Vec::new(), names),
            browser::Action::Repair => self.pick_repair(&archive),
            browser::Action::Sfx => {
                let output = archive.with_extension("exe");
                self.wrap_as_program(&ctx, archive, output);
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        let lang = self.lang;
        if let Some(task) = &self.task {
            egui::Modal::new(egui::Id::unique("task")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.with_layout(lang.column(), |ui| {
                    ui.label(heading(ui, &task.title));
                    ui.add(egui::ProgressBar::new(task.progress.fraction()).show_percentage());
                    let current = shaped(ui, &task.progress.current());
                    ui.add(egui::Label::new(current).truncate());
                    if task.progress.is_cancelled() {
                        ui.label(weak(ui, lang.t("Cancelling...", "جارٍ الإلغاء...")));
                    } else if action(ui, icons::X, lang.t("Cancel", "إلغاء"), true, Kind::Normal)
                        .clicked()
                    {
                        task.progress.cancel();
                    }
                });
            });
            return;
        }

        if let Some(ask) = &mut self.ask {
            let mut submit = false;
            let mut close = false;
            let wrong = matches!(&self.result, Some(Err(_)));
            egui::Modal::new(egui::Id::unique("password")).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.with_layout(lang.column(), |ui| {
                    let title = lang.t("Password needed", "مطلوب كلمة المرور");
                    ui.label(heading(ui, title));
                    if wrong {
                        let text = lang.t("That password did not work.", "كلمة المرور غير صحيحة.");
                        ui.label(colored(ui, text, ui.visuals().error_fg_color));
                    }
                    let edit = egui::TextEdit::singleline(&mut ask.password).password(true);
                    let field = input(ui, edit);
                    submit = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if !submit {
                        field.request_focus();
                    }
                    lang.row(ui, |ui| {
                        let ok = lang.t("OK", "موافق");
                        submit |= action(ui, icons::CHECK, ok, true, Kind::Primary).clicked();
                        let cancel = lang.t("Cancel", "إلغاء");
                        close = action(ui, icons::X, cancel, true, Kind::Normal).clicked();
                    });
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
                                | Job::Test { password: p, .. }
                                | Job::Update { password: p, .. } => {
                                    *p = password;
                                }
                                _ => {}
                            }
                            let title = lang.t("Working", "جارٍ العمل");
                            self.task = Some(Task::job(ctx, title, *job));
                        }
                    }
                }
            } else if close {
                self.ask = None;
                self.result = None;
                self.return_to = None;
                self.queue.clear();
                self.so_far = Default::default();
            }
            return;
        }

        if let Some(result) = &self.result {
            let mut close = false;
            egui::Modal::new(egui::Id::unique("result")).show(ctx, |ui| {
                ui.set_width(420.0);
                ui.with_layout(lang.column(), |ui| {
                    match result {
                        Ok(report) => {
                            ui.label(heading(ui, lang.t("Done", "تم")));
                            ui.label(shaped(ui, &report.message));
                            if report.bytes_in > 0 && report.bytes_out > 0 {
                                let sizes = format!(
                                    "{} -> {}",
                                    size(report.bytes_in),
                                    size(report.bytes_out)
                                );
                                ui.weak(sizes);
                            }
                            egui::ScrollArea::vertical()
                                .max_height(120.0)
                                .show(ui, |ui| {
                                    for warning in &report.warnings {
                                        let color = ui.visuals().warn_fg_color;
                                        ui.label(colored(ui, warning, color));
                                    }
                                });
                        }
                        Err(message) => {
                            let title = lang.t("Something went wrong", "حدث خطأ");
                            ui.label(heading(ui, title));
                            let color = ui.visuals().error_fg_color;
                            ui.label(colored(ui, message, color));
                        }
                    }
                    lang.row(ui, |ui| {
                        let ok = lang.t("OK", "موافق");
                        close = action(ui, icons::CHECK, ok, true, Kind::Primary).clicked();
                        if let Ok(Report {
                            output: Some(path), ..
                        }) = result
                        {
                            let open = lang.t("Open folder", "فتح المجلد");
                            if action(ui, icons::FOLDER_OPEN, open, true, Kind::Normal).clicked() {
                                reveal(path);
                            }
                        }
                    });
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
        if self.task.is_none() && self.ask.is_none() {
            if let Some(job) = self.queue.pop_front() {
                let title = match job {
                    Job::Repair { .. } => self.lang.t("Repairing", "جارٍ الإصلاح"),
                    Job::Compress { .. } => self.lang.t("Compressing", "جارٍ الضغط"),
                    _ => self.lang.t("Extracting", "جارٍ فك الضغط"),
                };
                self.start(&ctx, title, job);
            }
        }
        // An errand with nothing left to do or to say is over.
        let idle = self.task.is_none() && self.ask.is_none() && self.result.is_none();
        if self.errand && idle && self.queue.is_empty() && matches!(self.screen, Screen::Blank) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // Windows can put the window on screen after the first picture was drawn,
        // which leaves it white until the pointer moves over it. This happens when
        // the program starts without focus, so keep drawing for a moment.
        let starting = ctx.input(|i| i.time) < 2.0;
        if self.task.is_some() || starting {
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
                Screen::Unpack { .. } | Screen::Blank => {}
                _ if dropped.len() == 1 && is_archive(&dropped[0]) => {
                    self.open(&ctx, dropped[0].clone());
                }
                // Files dropped on an open archive go into the folder shown.
                Screen::Browse(view) if view.editable => self.edit(&ctx, dropped, Vec::new()),
                _ => self.compress(dropped),
            }
        }

        let lang = self.lang;
        let frame = egui::Frame::central_panel(ui.style()).inner_margin(16);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            ui.with_layout(lang.column(), |ui| match &self.screen {
                Screen::Home => self.home(ui),
                Screen::Browse(_) => self.browse(ui),
                Screen::Unpack { .. } => self.unpack(ui),
                Screen::Bench(_) => self.bench(ui),
                Screen::Blank => {}
                Screen::Compress => match self.form.show(ui, &mut self.lang) {
                    compress::Action::None => {}
                    compress::Action::Back => self.screen = Screen::Home,
                    compress::Action::Start(job, sfx) => {
                        self.pending_sfx = sfx;
                        let ctx = ui.ctx().clone();
                        let title = lang.t("Compressing", "جارٍ الضغط");
                        self.start(&ctx, title, *job);
                    }
                },
            });
        });
        self.dialogs(&ctx);
    }
}
