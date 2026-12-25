//! The one entry point used by the command line, desktop and Android apps.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::kabs::extract::Overwrite;
use crate::kabs::update::{self, Changes};
use crate::kabs::{create::create, extract, Archive};
use crate::{formats, recovery, Codec, Error, Progress, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    #[default]
    Kabs,
    Zip,
    #[serde(rename = "7z")]
    SevenZ,
    Rar,
    Tar,
    #[serde(rename = "tar.gz")]
    TarGz,
    #[serde(rename = "tar.xz")]
    TarXz,
    #[serde(rename = "tar.zst")]
    TarZst,
    /// One compressed file, such as `log.gz`.
    Single,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Kabs => "kabs",
            Format::Zip => "zip",
            Format::SevenZ => "7z",
            Format::Rar => "rar",
            Format::Tar => "tar",
            Format::TarGz => "tar.gz",
            Format::TarXz => "tar.xz",
            Format::TarZst => "tar.zst",
            Format::Single => "",
        }
    }

    /// Guess the format to create from an output file name.
    pub fn from_name(name: &str) -> Format {
        let name = name.to_lowercase();
        [
            Format::Zip,
            Format::SevenZ,
            Format::TarGz,
            Format::TarXz,
            Format::TarZst,
        ]
        .into_iter()
        .find(|f| name.ends_with(&format!(".{}", f.extension())))
        .unwrap_or(Format::Kabs)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CompressOptions {
    pub format: Format,
    /// 0 (store) to 5 (ultra).
    pub level: u8,
    pub codec: Codec,
    pub password: Option<String>,
    /// Split the archive into files of at most this many bytes.
    pub volume_size: Option<u64>,
    pub recovery_percent: u8,
    pub solid: bool,
    pub dedup: bool,
    /// File name patterns to leave out, such as `*.tmp` or `node_modules`.
    pub exclude: Vec<String>,
    /// 0 means one per processor core, within the memory budget.
    pub threads: usize,
    pub comment: String,
}

impl Default for CompressOptions {
    fn default() -> Self {
        Self {
            format: Format::Kabs,
            level: 3,
            codec: Codec::Auto,
            password: None,
            volume_size: None,
            recovery_percent: 0,
            solid: true,
            dedup: true,
            exclude: Vec::new(),
            threads: 0,
            comment: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "job", rename_all = "lowercase")]
pub enum Job {
    Compress {
        inputs: Vec<PathBuf>,
        output: PathBuf,
        #[serde(default)]
        options: CompressOptions,
    },
    Extract {
        archive: PathBuf,
        dest: PathBuf,
        /// Entry names to extract; empty means everything.
        #[serde(default)]
        selection: Vec<String>,
        #[serde(default)]
        password: Option<String>,
        #[serde(default)]
        overwrite: Overwrite,
    },
    Test {
        archive: PathBuf,
        #[serde(default)]
        password: Option<String>,
    },
    /// Add and delete files inside a kabs or zip archive.
    Update {
        archive: PathBuf,
        #[serde(default)]
        add: Vec<PathBuf>,
        /// Folder inside the archive for the new files.
        #[serde(default)]
        into: String,
        /// Entry names to delete.
        #[serde(default)]
        remove: Vec<String>,
        #[serde(default)]
        password: Option<String>,
        #[serde(default = "normal_level")]
        level: u8,
    },
    /// Add a recovery record to an existing archive.
    Protect {
        archive: PathBuf,
        percent: u8,
    },
    Repair {
        archive: PathBuf,
        output: PathBuf,
    },
    /// Turn an archive into a self-extracting program.
    Sfx {
        archive: PathBuf,
        stub: PathBuf,
        output: PathBuf,
    },
}

fn normal_level() -> u8 {
    3
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub message: String,
    pub files: u64,
    pub bytes_in: u64,
    pub bytes_out: u64,
    pub warnings: Vec<String>,
    /// The file or folder the job produced.
    pub output: Option<PathBuf>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ListEntry {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// Seconds since 1970, or 0 when the format does not say.
    pub mtime: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Listing {
    pub format: Format,
    pub encrypted: bool,
    pub total_size: u64,
    pub stored_size: u64,
    pub comment: String,
    pub entries: Vec<ListEntry>,
}

/// List the contents of any supported archive.
pub fn list(path: &Path, password: Option<&str>) -> Result<Listing> {
    let format = formats::detect(path)?;
    if format != Format::Kabs {
        return formats::list(path, format, password);
    }
    let archive = Archive::open(path, password)?;
    let entries: Vec<ListEntry> = archive
        .index
        .entries
        .iter()
        .map(|e| ListEntry {
            path: e.path.clone(),
            is_dir: e.is_dir,
            size: e.size,
            mtime: e.mtime,
        })
        .collect();
    let mut stored_size = 0;
    for part in crate::io_util::volumes(path)? {
        stored_size += fs::metadata(part)?.len();
    }
    Ok(Listing {
        format,
        encrypted: archive.header.kdf.is_some(),
        total_size: entries.iter().map(|e| e.size).sum(),
        stored_size,
        comment: archive.index.comment.clone(),
        entries,
    })
}

/// Run a job to completion, reporting through `progress`.
pub fn run(job: &Job, progress: &Progress) -> Result<Report> {
    match job {
        Job::Compress {
            inputs,
            output,
            options,
        } => {
            if options.format != Format::Kabs {
                return formats::create(inputs, output, options, progress);
            }
            if options.recovery_percent > 100 {
                return Err(Error::other(
                    "the recovery size must be at most 100 percent",
                ));
            }
            let mut report = create(inputs, output, options, progress)?;
            if options.recovery_percent > 0 {
                let first = report.output.clone().unwrap_or_else(|| output.clone());
                progress.set_current("adding recovery record");
                let protected = recovery::protect(&first, options.recovery_percent, progress)?;
                report.bytes_out = protected.bytes_out;
            }
            Ok(report)
        }
        Job::Extract {
            archive,
            dest,
            selection,
            password,
            overwrite,
        } => {
            let password = password.as_deref();
            match formats::detect(archive)? {
                Format::Kabs => {
                    extract::extract(archive, dest, selection, password, *overwrite, progress)
                }
                other => formats::extract(
                    archive, other, dest, selection, password, *overwrite, progress,
                ),
            }
        }
        Job::Test { archive, password } => match formats::detect(archive)? {
            Format::Kabs => extract::test(archive, password.as_deref(), progress),
            other => test_other(archive, other, password.as_deref(), progress),
        },
        Job::Update {
            archive,
            add,
            into,
            remove,
            password,
            level,
        } => {
            let changes = Changes {
                add,
                into,
                remove,
                password: password.as_deref(),
                level: *level,
            };
            match formats::detect(archive)? {
                Format::Kabs => update::update(archive, changes, progress),
                Format::Zip => formats::update_zip(archive, changes, progress),
                _ => Err(Error::other("only kabs and zip archives can be edited")),
            }
        }
        Job::Protect { archive, percent } => recovery::protect(archive, *percent, progress),
        Job::Repair { archive, output } => recovery::repair(archive, output, progress),
        Job::Sfx {
            archive,
            stub,
            output,
        } => formats::make_sfx(archive, stub, output),
    }
}

/// Other formats are tested by unpacking into a scratch folder.
fn test_other(
    archive: &Path,
    format: Format,
    password: Option<&str>,
    progress: &Progress,
) -> Result<Report> {
    let id: [u8; 8] = crate::crypto::random()?;
    let name: String = id.iter().map(|b| format!("{b:02x}")).collect();
    let scratch = archive
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join(format!(".kabs-test-{name}"));
    let result = formats::extract(
        archive,
        format,
        &scratch,
        &[],
        password,
        Overwrite::Rename,
        progress,
    );
    let _ = fs::remove_dir_all(&scratch);
    let report = result?;
    Ok(Report {
        message: format!("No errors: {} files unpacked correctly", report.files),
        output: None,
        ..report
    })
}
