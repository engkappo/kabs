//! Work that runs off the interface thread.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use eframe::egui;
use kabs_core::{BenchRow, Job, Listing, Progress, Report, Result};

pub enum Done {
    Job(Box<Job>, Result<Report>),
    Listed {
        path: PathBuf,
        password: Option<String>,
        result: Result<Listing>,
    },
    Bench(Result<Vec<BenchRow>>),
}

pub struct Task {
    pub title: String,
    pub progress: Arc<Progress>,
    receiver: Receiver<Done>,
}

impl Task {
    fn spawn(
        ctx: &egui::Context,
        title: impl Into<String>,
        work: impl FnOnce(&Progress) -> Done + Send + 'static,
    ) -> Self {
        let progress = Arc::new(Progress::new());
        let (sender, receiver) = channel();
        let (shared, ctx) = (progress.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = sender.send(work(&shared));
            ctx.request_repaint();
        });
        Self {
            title: title.into(),
            progress,
            receiver,
        }
    }

    pub fn job(ctx: &egui::Context, title: &str, job: Job) -> Self {
        Self::spawn(ctx, title, move |progress| {
            let result = kabs_core::run(&job, progress);
            Done::Job(Box::new(job), result)
        })
    }

    pub fn list(ctx: &egui::Context, path: PathBuf, password: Option<String>) -> Self {
        Self::spawn(ctx, "Opening archive", move |_| {
            let result = kabs_core::list(&path, password.as_deref());
            Done::Listed {
                path,
                password,
                result,
            }
        })
    }

    pub fn bench(ctx: &egui::Context, file: PathBuf) -> Self {
        Self::spawn(ctx, "Benchmarking", move |progress| {
            let run = || {
                use std::io::Read;
                let mut sample = Vec::new();
                std::fs::File::open(&file)?
                    .take(32 << 20)
                    .read_to_end(&mut sample)?;
                kabs_core::benchmark(&sample, progress)
            };
            Done::Bench(run())
        })
    }

    /// The result, once the thread has finished.
    pub fn poll(&self) -> Option<Done> {
        match self.receiver.try_recv() {
            Ok(done) => Some(done),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Done::Bench(Err(kabs_core::Error::Other(
                "the task stopped unexpectedly".into(),
            )))),
        }
    }
}
