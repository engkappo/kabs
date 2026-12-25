//! `kabs`: the command line front end.

use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};
use kabs_core::{Codec, CompressOptions, Error, Format, Job, Overwrite, Progress, Report};

#[derive(Parser)]
#[command(
    name = "kabs",
    version,
    about = "A solid, deduplicating, self-repairing archiver"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create an archive; the format follows the file name.
    #[command(visible_alias = "a")]
    Compress(CompressArgs),
    /// Unpack kabs, zip, 7z, rar, tar, gz, xz, zst and bz2.
    #[command(visible_alias = "x")]
    Extract {
        archive: PathBuf,
        /// Destination folder.
        #[arg(short, long, default_value = ".")]
        output: PathBuf,
        /// Only these files or folders.
        selection: Vec<String>,
        #[command(flatten)]
        password: PasswordArgs,
        /// What to do when a file already exists.
        #[arg(long, value_enum, default_value_t = OnExisting::Rename)]
        existing: OnExisting,
    },
    /// Show what is inside an archive.
    #[command(visible_alias = "l")]
    List {
        archive: PathBuf,
        #[command(flatten)]
        password: PasswordArgs,
    },
    /// Check an archive for damage.
    #[command(visible_alias = "t")]
    Test {
        archive: PathBuf,
        #[command(flatten)]
        password: PasswordArgs,
    },
    /// Add files to a kabs or zip archive, replacing ones of the same name.
    #[command(visible_alias = "u")]
    Add {
        archive: PathBuf,
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
        /// Folder inside the archive to put them in.
        #[arg(long, default_value = "")]
        into: String,
        /// Compression level for the new data.
        #[arg(short, long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(0..=5))]
        level: u8,
        #[command(flatten)]
        password: PasswordArgs,
    },
    /// Delete files or folders from a kabs or zip archive.
    #[command(visible_alias = "d")]
    Delete {
        archive: PathBuf,
        #[arg(required = true)]
        names: Vec<String>,
        #[command(flatten)]
        password: PasswordArgs,
    },
    /// Add a recovery record so damage can be repaired later.
    Protect {
        archive: PathBuf,
        /// Size of the record as a percentage of the archive.
        #[arg(default_value_t = 5)]
        percent: u8,
    },
    /// Rebuild a damaged archive from its recovery record.
    Repair { archive: PathBuf, output: PathBuf },
    /// Turn a kabs archive into a self-extracting program.
    Sfx {
        archive: PathBuf,
        output: PathBuf,
        /// Program to prepend; defaults to the Kabs desktop app next to this one.
        #[arg(long)]
        stub: Option<PathBuf>,
    },
    /// Measure each codec on a file of yours.
    Bench { file: PathBuf },
}

#[derive(Args)]
struct PasswordArgs {
    /// Password on the command line (visible to other programs; prefer -P).
    #[arg(short, long)]
    password: Option<String>,
    /// Ask for the password.
    #[arg(short = 'P', long, conflicts_with = "password")]
    ask_password: bool,
}

#[derive(Args)]
struct CompressArgs {
    /// Archive to create, e.g. backup.kabs, photos.zip, src.tar.zst
    output: PathBuf,
    /// Files and folders to put in it.
    #[arg(required = true)]
    inputs: Vec<PathBuf>,
    /// 0 store, 1 fastest, 3 normal, 4 maximum, 5 ultra.
    #[arg(short, long, default_value_t = 3, value_parser = clap::value_parser!(u8).range(0..=5))]
    level: u8,
    #[arg(long, value_enum, default_value_t = CodecArg::Auto)]
    codec: CodecArg,
    #[command(flatten)]
    password: PasswordArgs,
    /// Split into volumes of this size, e.g. 100m, 700k, 4g.
    #[arg(long, value_parser = parse_size)]
    split: Option<u64>,
    /// Add a recovery record of this many percent.
    #[arg(long, default_value_t = 0)]
    recovery: u8,
    /// Compress every file on its own.
    #[arg(long)]
    no_solid: bool,
    /// Store repeated data again instead of once.
    #[arg(long)]
    no_dedup: bool,
    /// Leave out names matching this pattern (repeatable).
    #[arg(short = 'x', long)]
    exclude: Vec<String>,
    /// Compression threads; 0 chooses automatically.
    #[arg(short, long, default_value_t = 0)]
    threads: usize,
    #[arg(long, default_value = "")]
    comment: String,
}

#[derive(Clone, Copy, ValueEnum)]
enum CodecArg {
    Auto,
    Store,
    Zstd,
    Lzma2,
    Brotli,
    Best,
}

impl From<CodecArg> for Codec {
    fn from(c: CodecArg) -> Self {
        match c {
            CodecArg::Auto => Codec::Auto,
            CodecArg::Store => Codec::Store,
            CodecArg::Zstd => Codec::Zstd,
            CodecArg::Lzma2 => Codec::Lzma2,
            CodecArg::Brotli => Codec::Brotli,
            CodecArg::Best => Codec::Best,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum OnExisting {
    Rename,
    Replace,
    Skip,
}

impl From<OnExisting> for Overwrite {
    fn from(o: OnExisting) -> Self {
        match o {
            OnExisting::Rename => Overwrite::Rename,
            OnExisting::Replace => Overwrite::Replace,
            OnExisting::Skip => Overwrite::Skip,
        }
    }
}

fn parse_size(text: &str) -> Result<u64, String> {
    let text = text.trim().to_ascii_lowercase();
    let text = text.strip_suffix('b').unwrap_or(&text);
    let (number, unit) = match text.char_indices().last() {
        Some((i, 'k')) => (&text[..i], 1u64 << 10),
        Some((i, 'm')) => (&text[..i], 1 << 20),
        Some((i, 'g')) => (&text[..i], 1 << 30),
        _ => (text, 1),
    };
    let number: u64 = number.parse().map_err(|_| format!("not a size: {text}"))?;
    number
        .checked_mul(unit)
        .filter(|&n| n >= 1024)
        .ok_or_else(|| "volumes must be at least 1k".to_string())
}

fn prompt(label: &str) -> Result<String, Error> {
    rpassword::prompt_password(label).map_err(Error::Io)
}

/// The password to use for a new archive.
fn new_password(args: &PasswordArgs) -> Result<Option<String>, Error> {
    if !args.ask_password {
        return Ok(args.password.clone());
    }
    let first = prompt("Password: ")?;
    if first != prompt("Repeat password: ")? {
        return Err(Error::Other("the passwords do not match".into()));
    }
    Ok(Some(first))
}

/// Run `op`, asking for a password if the archive turns out to need one.
fn with_password<T>(
    args: &PasswordArgs,
    op: impl Fn(Option<String>) -> Result<T, Error>,
) -> Result<T, Error> {
    let given = if args.ask_password {
        Some(prompt("Password: ")?)
    } else {
        args.password.clone()
    };
    match op(given) {
        Err(Error::PasswordRequired) if std::io::stdin().is_terminal() => {
            op(Some(prompt("Password: ")?))
        }
        other => other,
    }
}

/// Run a job while drawing its progress on the error stream.
fn run(job: &Job) -> Result<Report, Error> {
    let progress = Progress::new();
    let finished = AtomicBool::new(false);
    let show = std::io::stderr().is_terminal();
    std::thread::scope(|scope| {
        if show {
            scope.spawn(|| {
                while !finished.load(Ordering::Relaxed) {
                    let percent = progress.fraction() * 100.0;
                    let name: String = progress.current().chars().take(50).collect();
                    eprint!("\r{percent:5.1}%  {name:<50}");
                    let _ = std::io::stderr().flush();
                    std::thread::sleep(Duration::from_millis(100));
                }
                eprint!("\r{:60}\r", "");
            });
        }
        let result = kabs_core::run(job, &progress);
        finished.store(true, Ordering::Relaxed);
        result
    })
}

fn size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB"] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    if unit == "B" {
        format!("{bytes} B")
    } else {
        format!("{value:.1} {unit}")
    }
}

fn finish(report: Report) {
    for warning in &report.warnings {
        eprintln!("warning: {warning}");
    }
    println!("{}", report.message);
}

fn execute(command: Command) -> Result<(), Error> {
    match command {
        Command::Compress(a) => {
            let options = CompressOptions {
                format: Format::from_name(&a.output.to_string_lossy()),
                level: a.level,
                codec: a.codec.into(),
                password: new_password(&a.password)?,
                volume_size: a.split,
                recovery_percent: a.recovery,
                solid: !a.no_solid,
                dedup: !a.no_dedup,
                exclude: a.exclude,
                threads: a.threads,
                comment: a.comment,
            };
            let report = run(&Job::Compress {
                inputs: a.inputs,
                output: a.output,
                options,
            })?;
            let (input, output) = (report.bytes_in, report.bytes_out);
            finish(report);
            let ratio = output as f64 * 100.0 / input.max(1) as f64;
            println!("{} -> {} ({ratio:.1}%)", size(input), size(output));
        }
        Command::Extract {
            archive,
            output,
            selection,
            password,
            existing,
        } => {
            finish(with_password(&password, |password| {
                run(&Job::Extract {
                    archive: archive.clone(),
                    dest: output.clone(),
                    selection: selection.clone(),
                    password,
                    overwrite: existing.into(),
                })
            })?);
        }
        Command::List { archive, password } => {
            let listing = with_password(&password, |p| kabs_core::list(&archive, p.as_deref()))?;
            let mut out = std::io::stdout().lock();
            for e in &listing.entries {
                let kind = if e.is_dir { "/" } else { "" };
                // A closed pipe (e.g. `kabs l x | head`) is not an error.
                if writeln!(out, "{:>12}  {}{kind}", size(e.size), e.path).is_err() {
                    return Ok(());
                }
            }
            let _ = writeln!(
                out,
                "\n{} entries, {} unpacked, {} on disk, format {}{}",
                listing.entries.len(),
                size(listing.total_size),
                size(listing.stored_size),
                listing.format.extension(),
                if listing.encrypted { ", encrypted" } else { "" },
            );
            if !listing.comment.is_empty() {
                let _ = writeln!(out, "Comment: {}", listing.comment);
            }
        }
        Command::Test { archive, password } => {
            finish(with_password(&password, |password| {
                run(&Job::Test {
                    archive: archive.clone(),
                    password,
                })
            })?);
        }
        Command::Add {
            archive,
            inputs,
            into,
            level,
            password,
        } => {
            finish(with_password(&password, |password| {
                run(&Job::Update {
                    archive: archive.clone(),
                    add: inputs.clone(),
                    into: into.clone(),
                    remove: Vec::new(),
                    password,
                    level,
                })
            })?);
        }
        Command::Delete {
            archive,
            names,
            password,
        } => {
            finish(with_password(&password, |password| {
                run(&Job::Update {
                    archive: archive.clone(),
                    add: Vec::new(),
                    into: String::new(),
                    remove: names.clone(),
                    password,
                    level: 3,
                })
            })?);
        }
        Command::Protect { archive, percent } => {
            finish(run(&Job::Protect { archive, percent })?);
        }
        Command::Repair { archive, output } => {
            finish(run(&Job::Repair { archive, output })?);
        }
        Command::Sfx {
            archive,
            output,
            stub,
        } => {
            let stub = match stub {
                Some(s) => s,
                None => {
                    let name = format!("kabs-gui{}", std::env::consts::EXE_SUFFIX);
                    let beside = std::env::current_exe()?.with_file_name(name);
                    if !beside.exists() {
                        return Err(Error::Other("desktop app not found; pass --stub".into()));
                    }
                    beside
                }
            };
            finish(run(&Job::Sfx {
                archive,
                stub,
                output,
            })?);
        }
        Command::Bench { file } => {
            const LIMIT: u64 = 64 << 20;
            let mut sample = Vec::new();
            std::fs::File::open(file)?
                .take(LIMIT)
                .read_to_end(&mut sample)?;
            println!("sample: {}", size(sample.len() as u64));
            println!(
                "{:<8}{:>6}{:>10}{:>14}{:>16}",
                "codec", "level", "ratio", "pack MB/s", "unpack MB/s"
            );
            for r in kabs_core::benchmark(&sample, &Progress::new())? {
                println!(
                    "{:<8}{:>6}{:>9.1}%{:>14.1}{:>16.1}",
                    r.codec, r.level, r.ratio, r.compress_mb_s, r.decompress_mb_s
                );
            }
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    match execute(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
