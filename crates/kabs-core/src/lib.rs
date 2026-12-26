//! Kabs: a solid, deduplicating, encrypted, self-repairing archiver.
//!
//! Everything the command line, the desktop app and the Android app do goes
//! through [`job::run`] and [`job::list`].

mod codec;
mod crypto;
mod error;
mod formats;
mod io_util;
pub mod job;
// Used by the desktop app and its right-click menu.
mod kabs;
pub mod names;
mod paths;
mod progress;
mod recovery;

pub use codec::{benchmark, BenchRow, Codec};
pub use error::{Error, Result};
pub use job::{list, run, CompressOptions, Format, Job, ListEntry, Listing, Report};
pub use kabs::extract::Overwrite;
pub use progress::Progress;

/// Returns true when `path` is a self-extracting Kabs executable.
pub fn is_self_extracting(path: &std::path::Path) -> bool {
    io_util::sfx_window(path).ok().flatten().is_some()
}
