//! Other archive formats: zip, 7z, tar and friends, and RAR (read only).

use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sevenz_rust2::encoder_options::{AesEncoderOptions, Lzma2Options};
use sevenz_rust2::{ArchiveEntry, ArchiveReader, ArchiveWriter, Password};

use crate::io_util::{with_suffix, OutputFile};
use crate::job::{CompressOptions, Format, ListEntry, Listing, Report};
use crate::kabs::extract::{selected, Overwrite, Targets};
use crate::kabs::update::{inputs_for, survivors, Changes};
use crate::paths::{collect, safe_join, Input};
use crate::{Error, Progress, Result};

fn read_start(path: &Path, len: usize) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    File::open(path)?.take(len as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

fn is_tar(start: &[u8]) -> bool {
    start.len() > 262 && &start[257..262] == b"ustar"
}

/// Wrap `path` in the decompressor its first bytes call for.
fn decompressed(path: &Path) -> Result<Box<dyn Read>> {
    let start = read_start(path, 6)?;
    let file = BufReader::new(File::open(path)?);
    Ok(if start.starts_with(&[0x1f, 0x8b]) {
        Box::new(flate2::read::MultiGzDecoder::new(file))
    } else if start.starts_with(b"\xfd7zXZ\0") {
        Box::new(liblzma::read::XzDecoder::new_multi_decoder(file))
    } else if start.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
        Box::new(zstd::stream::read::Decoder::new(file)?)
    } else if start.starts_with(b"BZh") {
        Box::new(bzip2::read::MultiBzDecoder::new(file))
    } else {
        Box::new(file)
    })
}

/// Identify a file by its contents.
pub(crate) fn detect(path: &Path) -> Result<Format> {
    // Split volumes and self-extracting programs are always our own.
    if path.extension().is_some_and(|e| e == "001")
        || !path.exists()
        || crate::io_util::sfx_window(path)?.is_some()
    {
        return Ok(Format::Kabs);
    }
    let start = read_start(path, 512)?;
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    Ok(
        if start.starts_with(crate::kabs::MAGIC) || name.ends_with(".kabs") {
            Format::Kabs
        } else if start.starts_with(b"PK\x03\x04") || start.starts_with(b"PK\x05\x06") {
            Format::Zip
        } else if start.starts_with(b"7z\xbc\xaf\x27\x1c") {
            Format::SevenZ
        } else if start.starts_with(b"Rar!\x1a\x07") {
            Format::Rar
        } else if is_tar(&start) {
            Format::Tar
        } else if start.starts_with(&[0x1f, 0x8b])
            || start.starts_with(b"\xfd7zXZ\0")
            || start.starts_with(&[0x28, 0xb5, 0x2f, 0xfd])
            || start.starts_with(b"BZh")
        {
            let mut inner = Vec::new();
            decompressed(path)?.take(512).read_to_end(&mut inner)?;
            if is_tar(&inner) {
                Format::Tar
            } else {
                Format::Single
            }
        } else {
            return Err(Error::other(format!(
                "{} is not a supported archive",
                path.display()
            )));
        },
    )
}

/// The name a lone compressed file unpacks to.
fn single_name(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "file".into(), |s| s.to_string_lossy().into_owned())
}

/// Days since 1970-01-01 for a calendar date.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn zip_time(t: Option<zip::DateTime>) -> i64 {
    t.map_or(0, |t| {
        days_from_civil(t.year().into(), t.month().into(), t.day().into()) * 86_400
            + i64::from(t.hour()) * 3600
            + i64::from(t.minute()) * 60
            + i64::from(t.second())
    })
}

fn open_zip(path: &Path) -> Result<zip::ZipArchive<BufReader<File>>> {
    zip::ZipArchive::new(BufReader::new(File::open(path)?)).map_err(Error::other)
}

fn password_of(password: Option<&str>) -> Password {
    match password.filter(|p| !p.is_empty()) {
        Some(p) => Password::from(p),
        None => Password::empty(),
    }
}

fn open_7z(path: &Path, password: Option<&str>) -> Result<ArchiveReader<File>> {
    ArchiveReader::open(path, password_of(password)).map_err(|e| sevenz_error(e, password))
}

fn sevenz_error(e: sevenz_rust2::Error, password: Option<&str>) -> Error {
    let text = e.to_string();
    if text.to_lowercase().contains("password") {
        match password {
            Some(p) if !p.is_empty() => Error::WrongPassword,
            _ => Error::PasswordRequired,
        }
    } else {
        Error::other(text)
    }
}

pub(crate) fn list(path: &Path, format: Format, password: Option<&str>) -> Result<Listing> {
    let mut entries = Vec::new();
    let mut encrypted = false;
    match format {
        Format::Kabs => return Err(Error::other("not handled here")),
        Format::Zip => {
            let mut zip = open_zip(path)?;
            for i in 0..zip.len() {
                let f = zip.by_index_raw(i).map_err(Error::other)?;
                encrypted |= f.encrypted();
                entries.push(ListEntry {
                    path: f
                        .name()
                        .map_err(Error::other)?
                        .trim_end_matches('/')
                        .to_string(),
                    is_dir: f.is_dir(),
                    size: f.size(),
                    mtime: zip_time(f.last_modified()),
                });
            }
        }
        Format::SevenZ => {
            let reader = open_7z(path, password)?;
            for f in &reader.archive().files {
                entries.push(ListEntry {
                    path: f.name().to_string(),
                    is_dir: f.is_directory(),
                    size: f.size(),
                    mtime: 0,
                });
            }
        }
        Format::Tar => {
            let mut tar = tar::Archive::new(decompressed(path)?);
            for f in tar.entries()? {
                let f = f?;
                let kind = f.header().entry_type();
                if kind.is_file() || kind.is_dir() {
                    entries.push(ListEntry {
                        path: f
                            .path()?
                            .to_string_lossy()
                            .trim_end_matches('/')
                            .to_string(),
                        is_dir: kind.is_dir(),
                        size: f.size(),
                        mtime: f.header().mtime().unwrap_or(0) as i64,
                    });
                }
            }
        }
        Format::Single => {
            entries.push(ListEntry {
                path: single_name(path),
                is_dir: false,
                size: 0,
                mtime: 0,
            });
        }
        Format::Rar => rar::list(path, password, &mut entries)?,
        Format::TarGz | Format::TarXz | Format::TarZst => return list(path, Format::Tar, password),
    }
    Ok(Listing {
        format,
        encrypted,
        total_size: entries.iter().map(|e| e.size).sum(),
        stored_size: fs::metadata(path)?.len(),
        comment: String::new(),
        entries,
    })
}

/// Shared by the extractors: apply the path and overwrite rules to one entry.
struct Sink<'a> {
    dest: &'a Path,
    selection: &'a [String],
    targets: Targets,
    progress: &'a Progress,
    warnings: Vec<String>,
    files: u64,
    bytes: u64,
}

impl Sink<'_> {
    fn put(&mut self, name: &str, is_dir: bool, data: &mut dyn Read) -> Result<()> {
        self.progress.check()?;
        let name = name.replace('\\', "/");
        let name = name.trim_start_matches("./").trim_end_matches('/');
        if name.is_empty() || name == "." || !selected(name, self.selection) {
            return Ok(());
        }
        let target = safe_join(self.dest, name)?;
        if is_dir {
            fs::create_dir_all(target)?;
            return Ok(());
        }
        let Some(target) = self.targets.file(target) else {
            self.warnings.push(format!("kept existing file: {name}"));
            return Ok(());
        };
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        self.progress.set_current(name);
        let temp = with_suffix(&target, ".kabs-part");
        let written = (|| -> Result<()> {
            let mut out = BufWriter::new(File::create(&temp)?);
            let mut buf = vec![0; 1 << 16];
            loop {
                self.progress.check()?;
                let n = data.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                self.bytes += n as u64;
                self.progress.add(n as u64);
            }
            out.flush()?;
            Ok(())
        })();
        if let Err(e) = written {
            let _ = fs::remove_file(&temp);
            return Err(e);
        }
        if target.is_file() {
            fs::remove_file(&target)?;
        }
        fs::rename(&temp, &target)?;
        self.files += 1;
        Ok(())
    }
}

pub(crate) fn extract(
    path: &Path,
    format: Format,
    dest: &Path,
    selection: &[String],
    password: Option<&str>,
    overwrite: Overwrite,
    progress: &Progress,
) -> Result<Report> {
    fs::create_dir_all(dest)?;
    let mut sink = Sink {
        dest,
        selection,
        targets: Targets::new(overwrite),
        progress,
        warnings: Vec::new(),
        files: 0,
        bytes: 0,
    };
    match format {
        Format::Kabs => return Err(Error::other("not handled here")),
        Format::Zip => {
            let mut zip = open_zip(path)?;
            let mut total = 0;
            for i in 0..zip.len() {
                total += zip.by_index_raw(i).map_err(Error::other)?.size();
            }
            progress.set_total(total);
            for i in 0..zip.len() {
                let encrypted = zip.by_index_raw(i).map_err(Error::other)?.encrypted();
                let mut file = if encrypted {
                    let password = password
                        .filter(|p| !p.is_empty())
                        .ok_or(Error::PasswordRequired)?;
                    zip.by_index_decrypt(i, password.as_bytes()).map_err(|e| {
                        if e.to_string().to_lowercase().contains("password") {
                            Error::WrongPassword
                        } else {
                            Error::other(e)
                        }
                    })?
                } else {
                    zip.by_index(i).map_err(Error::other)?
                };
                if file.is_symlink() {
                    sink.warnings.push("skipped a link".into());
                    continue;
                }
                let name = file.name().map_err(Error::other)?.into_owned();
                let is_dir = file.is_dir();
                sink.put(&name, is_dir, &mut file)?;
            }
        }
        Format::SevenZ => {
            let mut reader = open_7z(path, password)?;
            progress.set_total(reader.archive().files.iter().map(|f| f.size()).sum());
            let mut failure = None;
            let walked = reader.for_each_entries(|entry, data| {
                match sink.put(entry.name(), entry.is_directory(), data) {
                    Ok(()) => Ok(true),
                    Err(e) => {
                        failure = Some(e);
                        Ok(false)
                    }
                }
            });
            if let Some(e) = failure {
                return Err(e);
            }
            walked.map_err(|e| sevenz_error(e, password))?;
        }
        Format::Tar | Format::TarGz | Format::TarXz | Format::TarZst => {
            let mut tar = tar::Archive::new(decompressed(path)?);
            for file in tar.entries()? {
                let mut file = file?;
                let kind = file.header().entry_type();
                if !kind.is_file() && !kind.is_dir() {
                    sink.warnings.push("skipped a link or device".into());
                    continue;
                }
                let name = file.path()?.to_string_lossy().into_owned();
                sink.put(&name, kind.is_dir(), &mut file)?;
            }
        }
        Format::Single => {
            sink.put(&single_name(path), false, &mut decompressed(path)?)?;
        }
        Format::Rar => rar::extract(path, password, &mut sink)?,
    }
    Ok(Report {
        message: format!("Extracted {} files to {}", sink.files, dest.display()),
        files: sink.files,
        bytes_in: 0,
        bytes_out: sink.bytes,
        warnings: sink.warnings,
        output: Some(dest.to_path_buf()),
    })
}

/// Add and delete files inside a zip. Entries that stay are copied without
/// being decompressed.
pub(crate) fn update_zip(path: &Path, changes: Changes<'_>, progress: &Progress) -> Result<Report> {
    let mut old = open_zip(path)?;
    let mut names = Vec::new();
    let mut encrypted = None;
    for i in 0..old.len() {
        let file = old.by_index_raw(i).map_err(Error::other)?;
        if file.encrypted() && !file.is_dir() {
            encrypted.get_or_insert(i);
        }
        let name = file.name().map_err(Error::other)?.replace('\\', "/");
        names.push((name.trim_end_matches('/').to_string(), file.is_dir()));
    }

    let password = changes.password.filter(|p| !p.is_empty());
    let mut warnings = Vec::new();
    let new = if changes.add.is_empty() {
        Vec::new()
    } else {
        inputs_for(changes.add, changes.into, path, &mut warnings)?
    };
    // New files must not end up unprotected, or behind a second password.
    if let (Some(i), false) = (encrypted, new.is_empty()) {
        let password = password.ok_or(Error::PasswordRequired)?;
        let mut file = old
            .by_index_decrypt(i, password.as_bytes())
            .map_err(|_| Error::WrongPassword)?;
        io::copy(&mut file, &mut io::sink()).map_err(|_| Error::WrongPassword)?;
    }

    let keep = survivors(
        names.iter().map(|(n, d)| (n.as_str(), *d)),
        &new,
        changes.remove,
    )?;
    if new.is_empty() && keep.iter().all(|&k| k) {
        return Err(Error::other("there is nothing to change"));
    }
    let removed = names
        .iter()
        .zip(&keep)
        .filter(|((_, is_dir), &kept)| !kept && !is_dir)
        .count();
    let total: u64 = new.iter().map(|f| f.size).sum();
    progress.set_total(total);

    let temp = with_suffix(path, ".part");
    let written = (|| -> Result<()> {
        let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(&temp)?));
        for (i, _) in keep.iter().enumerate().filter(|(_, &k)| k) {
            progress.check()?;
            let file = old.by_index_raw(i).map_err(Error::other)?;
            zip.raw_copy_file(file).map_err(Error::other)?;
        }
        add_to_zip(&mut zip, &new, changes.level.min(5), password, progress)?;
        zip.finish().map_err(Error::other)?.flush()?;
        Ok(())
    })();
    // Close the old file before replacing it.
    drop(old);
    if let Err(e) = written.and_then(|()| Ok(fs::rename(&temp, path)?)) {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }

    let added = new.iter().filter(|f| !f.is_dir).count();
    Ok(Report {
        message: format!(
            "Updated {}: {added} files added, {removed} removed or replaced",
            path.file_name().unwrap_or_default().to_string_lossy()
        ),
        files: added as u64,
        bytes_in: total,
        bytes_out: fs::metadata(path)?.len(),
        warnings,
        output: Some(path.to_path_buf()),
    })
}

/// Create a zip, 7z or compressed tar.
pub(crate) fn create(
    inputs: &[PathBuf],
    output: &Path,
    options: &CompressOptions,
    progress: &Progress,
) -> Result<Report> {
    let password = options.password.as_deref().filter(|p| !p.is_empty());
    if options.volume_size.unwrap_or(0) > 0 || options.recovery_percent > 0 {
        return Err(Error::other(
            "split volumes and recovery records need the kabs format",
        ));
    }
    let mut warnings = Vec::new();
    let skip = [output.to_path_buf(), with_suffix(output, ".part")];
    let files = collect(inputs, &options.exclude, &skip, &mut warnings)?;
    if files.is_empty() {
        return Err(Error::other("there is nothing to compress"));
    }
    let total: u64 = files.iter().map(|f| f.size).sum();
    progress.set_total(total);
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let temp = with_suffix(output, ".part");
    let level = options.level.min(5);
    let result = match options.format {
        Format::Zip => write_zip(&temp, &files, level, password, progress),
        Format::SevenZ => write_7z(&temp, &files, level, password, progress),
        Format::TarGz | Format::TarXz | Format::TarZst => {
            if password.is_some() {
                Err(Error::other(
                    "tar archives cannot be encrypted; use kabs, zip or 7z",
                ))
            } else {
                write_tar(&temp, &files, options.format, level, progress)
            }
        }
        _ => Err(Error::other(
            "Kabs can create kabs, zip, 7z, tar.gz, tar.xz and tar.zst",
        )),
    };
    if let Err(e) = result {
        let _ = fs::remove_file(&temp);
        return Err(e);
    }
    if output.exists() {
        fs::remove_file(output)?;
    }
    fs::rename(&temp, output)?;
    let count = files.iter().filter(|f| !f.is_dir).count() as u64;
    Ok(Report {
        message: format!("Created {} ({count} files)", output.display()),
        files: count,
        bytes_in: total,
        bytes_out: fs::metadata(output)?.len(),
        warnings,
        output: Some(output.to_path_buf()),
    })
}

/// Counts bytes and notices cancellation while a library reads a file.
struct Tracked<'a, R> {
    inner: R,
    progress: &'a Progress,
}

impl<R: Read> Read for Tracked<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.progress.is_cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        let n = self.inner.read(buf)?;
        self.progress.add(n as u64);
        Ok(n)
    }
}

impl<R: Seek> Seek for Tracked<'_, R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.inner.seek(to)
    }
}

fn open_input<'a>(input: &Input, progress: &'a Progress) -> Result<Tracked<'a, File>> {
    progress.check()?;
    progress.set_current(&input.name);
    let inner = File::open(&input.disk)
        .map_err(|e| Error::other(format!("{}: {e}", input.disk.display())))?;
    Ok(Tracked { inner, progress })
}

fn write_zip(
    path: &Path,
    files: &[Input],
    level: u8,
    password: Option<&str>,
    progress: &Progress,
) -> Result<()> {
    let mut zip = zip::ZipWriter::new(BufWriter::new(File::create(path)?));
    add_to_zip(&mut zip, files, level, password, progress)?;
    zip.finish().map_err(Error::other)?.flush()?;
    Ok(())
}

fn add_to_zip<W: Write + Seek>(
    zip: &mut zip::ZipWriter<W>,
    files: &[Input],
    level: u8,
    password: Option<&str>,
    progress: &Progress,
) -> Result<()> {
    let method = if level == 0 {
        zip::CompressionMethod::Stored
    } else {
        zip::CompressionMethod::Deflated
    };
    let zip_level = (level > 0).then(|| i64::from([1, 3, 6, 8, 9][usize::from(level - 1)]));
    for input in files {
        let mut options = zip::write::SimpleFileOptions::default()
            .compression_method(method)
            .compression_level(zip_level)
            .unix_permissions(input.mode)
            .large_file(input.size >= u64::from(u32::MAX) - (1 << 20));
        if let Some(p) = password {
            options = options.with_aes_encryption(zip::AesMode::Aes256, p);
        }
        if input.is_dir {
            zip.add_directory(input.name.as_str(), options)
                .map_err(Error::other)?;
        } else {
            zip.start_file(input.name.as_str(), options)
                .map_err(Error::other)?;
            io::copy(&mut open_input(input, progress)?, zip)?;
        }
    }
    Ok(())
}

fn write_7z(
    path: &Path,
    files: &[Input],
    level: u8,
    password: Option<&str>,
    progress: &Progress,
) -> Result<()> {
    let mut writer = ArchiveWriter::create(path).map_err(Error::other)?;
    let lzma = Lzma2Options::from_level([0u32, 1, 3, 5, 7, 9][usize::from(level)]);
    match password {
        Some(p) => {
            writer.set_content_methods(vec![
                AesEncoderOptions::new(Password::from(p)).into(),
                lzma.into(),
            ]);
        }
        None => {
            writer.set_content_methods(vec![lzma.into()]);
        }
    }
    for input in files {
        let entry = ArchiveEntry::from_path(&input.disk, input.name.clone());
        let data = if input.is_dir {
            None
        } else {
            Some(open_input(input, progress)?)
        };
        writer
            .push_archive_entry(entry, data)
            .map_err(|e| progress.check().err().unwrap_or_else(|| Error::other(e)))?;
    }
    writer.finish()?;
    Ok(())
}

fn write_tar(
    path: &Path,
    files: &[Input],
    format: Format,
    level: u8,
    progress: &Progress,
) -> Result<()> {
    let out = BufWriter::new(File::create(path)?);
    let level = usize::from(level);
    match format {
        Format::TarGz => {
            let level = flate2::Compression::new([0, 1, 3, 6, 8, 9][level]);
            let enc = flate2::write::GzEncoder::new(out, level);
            fill_tar(enc, files, progress)?.finish()?.flush()?;
        }
        Format::TarXz => {
            let enc = liblzma::write::XzEncoder::new(out, [0, 1, 3, 6, 7, 9][level]);
            fill_tar(enc, files, progress)?.finish()?.flush()?;
        }
        _ => {
            let enc = zstd::stream::write::Encoder::new(out, [1, 1, 5, 12, 19, 22][level])?;
            fill_tar(enc, files, progress)?.finish()?.flush()?;
        }
    }
    Ok(())
}

fn fill_tar<W: Write>(out: W, files: &[Input], progress: &Progress) -> Result<W> {
    let mut tar = tar::Builder::new(out);
    for input in files {
        let mut header = tar::Header::new_gnu();
        header.set_mode(input.mode);
        header.set_mtime(input.mtime.max(0) as u64);
        if input.is_dir {
            header.set_entry_type(tar::EntryType::Directory);
            header.set_mode(input.mode | 0o111);
            header.set_size(0);
            tar.append_data(&mut header, &input.name, io::empty())?;
        } else {
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(input.size);
            // The header already promised this many bytes.
            let mut data = open_input(input, progress)?.take(input.size);
            tar.append_data(&mut header, &input.name, &mut data)?;
            if data.limit() > 0 {
                return Err(Error::other(format!(
                    "{} changed while being read",
                    input.name
                )));
            }
        }
    }
    Ok(tar.into_inner()?)
}

/// Copy `stub` and append the archive, producing a self-extracting program.
pub(crate) fn make_sfx(archive: &Path, stub: &Path, output: &Path) -> Result<Report> {
    if crate::io_util::volumes(archive)?.len() > 1 {
        return Err(Error::other(
            "split archives cannot be made self-extracting",
        ));
    }
    if detect(archive)? != Format::Kabs {
        return Err(Error::other(
            "only kabs archives can be made self-extracting",
        ));
    }
    // A stub that already carries an archive contributes only its program part.
    let stub_len = match crate::io_util::sfx_window(stub)? {
        Some((start, _)) => start,
        None => fs::metadata(stub)?.len(),
    };
    let mut out = OutputFile::create(output, None)?;
    io::copy(&mut File::open(stub)?.take(stub_len), &mut out)?;
    let mut source = crate::io_util::Volumes::open(archive)?;
    let size = source.len();
    io::copy(&mut source, &mut out)?;
    out.write_all(&size.to_le_bytes())?;
    out.write_all(crate::io_util::SFX_MAGIC)?;
    let total = out.written();
    out.commit()?;
    Ok(Report {
        message: format!("Created self-extracting program {}", output.display()),
        bytes_in: size,
        bytes_out: total,
        output: Some(output.to_path_buf()),
        ..Report::default()
    })
}

#[cfg(feature = "unrar")]
mod rar {
    use super::*;
    use unrar::Archive;

    fn error(e: unrar::error::UnrarError, password: Option<&str>) -> Error {
        use unrar::error::Code;
        match e.code {
            Code::MissingPassword => Error::PasswordRequired,
            Code::BadPassword => Error::WrongPassword,
            _ if password.is_none() && e.to_string().contains("assword") => Error::PasswordRequired,
            _ => Error::other(format!("RAR: {e}")),
        }
    }

    fn archive<'a>(path: &'a Path, password: Option<&'a str>) -> Archive<'a> {
        match password {
            Some(p) if !p.is_empty() => Archive::with_password(path, p),
            _ => Archive::new(path),
        }
    }

    pub(super) fn list(
        path: &Path,
        password: Option<&str>,
        entries: &mut Vec<ListEntry>,
    ) -> Result<()> {
        let open = archive(path, password)
            .open_for_listing()
            .map_err(|e| error(e, password))?;
        for header in open {
            let h = header.map_err(|e| error(e, password))?;
            entries.push(ListEntry {
                path: h.filename.to_string_lossy().replace('\\', "/"),
                is_dir: h.is_directory(),
                size: h.unpacked_size,
                mtime: 0,
            });
        }
        Ok(())
    }

    pub(super) fn extract(path: &Path, password: Option<&str>, sink: &mut Sink<'_>) -> Result<()> {
        // The library writes files itself, so unpack each one into a scratch
        // folder and let our own path rules decide where it ends up.
        let scratch = sink.dest.join(format!(".kabs-rar-{}", std::process::id()));
        fs::create_dir_all(&scratch)?;
        let result = (|| -> Result<()> {
            let mut open = archive(path, password)
                .open_for_processing()
                .map_err(|e| error(e, password))?;
            let temp = scratch.join("entry");
            while let Some(file) = open.read_header().map_err(|e| error(e, password))? {
                sink.progress.check()?;
                let name = file.entry().filename.to_string_lossy().into_owned();
                let normalized = name.replace('\\', "/");
                if file.entry().is_directory() {
                    sink.put(&normalized, true, &mut io::empty())?;
                    open = file.skip().map_err(|e| error(e, password))?;
                } else if selected(&normalized, sink.selection) {
                    // A wrong password shows up only as a failed checksum.
                    let encrypted = file.entry().is_encrypted();
                    open = file
                        .extract_to(&temp)
                        .map_err(|e| match error(e, password) {
                            Error::Other(_) if encrypted => Error::WrongPassword,
                            other => other,
                        })?;
                    let meta = fs::symlink_metadata(&temp)?;
                    if meta.is_file() {
                        sink.put(&normalized, false, &mut File::open(&temp)?)?;
                    } else {
                        sink.warnings.push(format!("skipped link: {normalized}"));
                    }
                    fs::remove_file(&temp)?;
                } else {
                    open = file.skip().map_err(|e| error(e, password))?;
                }
            }
            Ok(())
        })();
        let _ = fs::remove_dir_all(&scratch);
        result
    }
}

#[cfg(not(feature = "unrar"))]
mod rar {
    use super::*;

    fn unsupported() -> Error {
        Error::other("this build cannot read RAR archives")
    }

    pub(super) fn list(_: &Path, _: Option<&str>, _: &mut Vec<ListEntry>) -> Result<()> {
        Err(unsupported())
    }

    pub(super) fn extract(_: &Path, _: Option<&str>, _: &mut Sink<'_>) -> Result<()> {
        Err(unsupported())
    }
}
