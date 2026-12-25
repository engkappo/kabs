use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use kabs_core::{
    list, run, Codec, CompressOptions, Error, Format, Job, Overwrite, Progress, Report, Result,
};

/// Deterministic noise that no compressor can shrink.
fn noise(len: usize, mut seed: u64) -> Vec<u8> {
    (0..len)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 24) as u8
        })
        .collect()
}

fn sample_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let text = "Kabs compresses repeated text very well. "
        .repeat(4000)
        .into_bytes();
    let random = noise(700_000, 42);
    let files: BTreeMap<String, Vec<u8>> = [
        ("data/notes.txt", text.clone()),
        ("data/empty.bin", Vec::new()),
        ("data/sub/copy-a.dat", random.clone()),
        ("data/sub/copy-b.dat", random.clone()),
        (
            "data/sub/تقرير المصنع.txt",
            "مرحبا بالعالم\n".repeat(300).into_bytes(),
        ),
        ("data/photo.jpg", noise(90_000, 7)),
        ("data/tool.exe", [text, noise(2000, 9)].concat()),
    ]
    .into_iter()
    .map(|(name, data)| (name.to_string(), data))
    .collect();
    for (name, data) in &files {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fs::create_dir_all(root.join("data/empty-folder")).unwrap();
    files
}

fn job(job: Job) -> Result<Report> {
    run(&job, &Progress::new())
}

fn compress(root: &Path, output: &Path, options: CompressOptions) -> Result<Report> {
    job(Job::Compress {
        inputs: vec![root.join("data")],
        output: output.into(),
        options,
    })
}

fn extract(archive: &Path, dest: &Path, password: Option<&str>) -> Result<Report> {
    job(Job::Extract {
        archive: archive.into(),
        dest: dest.into(),
        selection: Vec::new(),
        password: password.map(Into::into),
        overwrite: Overwrite::Rename,
    })
}

fn assert_same(dest: &Path, files: &BTreeMap<String, Vec<u8>>) {
    for (name, data) in files {
        let got = fs::read(dest.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(&got == data, "{name} differs");
    }
    assert!(dest.join("data/empty-folder").is_dir());
}

struct Work {
    dir: tempfile::TempDir,
    files: BTreeMap<String, Vec<u8>>,
}

impl Work {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let files = sample_tree(dir.path());
        Self { dir, files }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
}

#[test]
fn every_level_and_codec_round_trips() {
    let work = Work::new();
    let mut cases: Vec<(u8, Codec)> = (0..=5).map(|l| (l, Codec::Auto)).collect();
    cases.extend([
        (3, Codec::Lzma2),
        (3, Codec::Brotli),
        (4, Codec::Best),
        (3, Codec::Store),
    ]);
    for (i, (level, codec)) in cases.into_iter().enumerate() {
        let archive = work.path(&format!("a{i}.kabs"));
        let options = CompressOptions {
            level,
            codec,
            ..Default::default()
        };
        compress(work.dir.path(), &archive, options).unwrap();
        let dest = work.path(&format!("out{i}"));
        extract(&archive, &dest, None).unwrap();
        assert_same(&dest, &work.files);
        job(Job::Test {
            archive,
            password: None,
        })
        .unwrap();
    }
}

#[test]
fn duplicates_are_stored_once() {
    let work = Work::new();
    let (with, without) = (work.path("dedup.kabs"), work.path("plain.kabs"));
    compress(work.dir.path(), &with, CompressOptions::default()).unwrap();
    let off = CompressOptions {
        dedup: false,
        solid: false,
        ..Default::default()
    };
    compress(work.dir.path(), &without, off).unwrap();
    let size = |p: &Path| fs::metadata(p).unwrap().len();
    assert!(
        size(&with) + 600_000 < size(&without),
        "{} {}",
        size(&with),
        size(&without)
    );
}

#[test]
fn encryption_hides_names_and_rejects_wrong_passwords() {
    let work = Work::new();
    let archive = work.path("secret.kabs");
    let options = CompressOptions {
        password: Some("correct horse".into()),
        ..Default::default()
    };
    compress(work.dir.path(), &archive, options).unwrap();
    let raw = fs::read(&archive).unwrap();
    assert!(!raw.windows(9).any(|w| w == b"notes.txt"));
    assert!(matches!(list(&archive, None), Err(Error::PasswordRequired)));
    assert!(matches!(
        list(&archive, Some("wrong")),
        Err(Error::WrongPassword)
    ));
    let dest = work.path("out");
    extract(&archive, &dest, Some("correct horse")).unwrap();
    assert_same(&dest, &work.files);
}

#[test]
fn split_volumes_round_trip() {
    let work = Work::new();
    let archive = work.path("split.kabs");
    let options = CompressOptions {
        volume_size: Some(100_000),
        ..Default::default()
    };
    compress(work.dir.path(), &archive, options).unwrap();
    assert!(work.path("split.kabs.003").exists());
    for name in ["split.kabs", "split.kabs.001"] {
        let dest = work.path(&format!("out-{name}"));
        extract(&work.path(name), &dest, None).unwrap();
        assert_same(&dest, &work.files);
    }
}

#[test]
fn recovery_record_repairs_damage_and_truncation() {
    let work = Work::new();
    let archive = work.path("safe.kabs");
    let options = CompressOptions {
        recovery_percent: 10,
        ..Default::default()
    };
    compress(work.dir.path(), &archive, options).unwrap();
    extract(&archive, &work.path("intact"), None).unwrap();
    let good = fs::read(&archive).unwrap();

    // A burst of damage in the data, then a destroyed tail (footer included).
    for (i, damage) in ["burst", "tail"].into_iter().enumerate() {
        let mut bad = good.clone();
        if damage == "burst" {
            bad[40_000..55_000].fill(0xAA);
        } else {
            bad[40_000..41_000].fill(0);
            bad.truncate(bad.len() - 30);
        }
        let broken = work.path(&format!("broken{i}.kabs"));
        fs::write(&broken, bad).unwrap();
        assert!(
            job(Job::Test {
                archive: broken.clone(),
                password: None
            })
            .is_err(),
            "{damage}"
        );

        let fixed = work.path(&format!("fixed{i}.kabs"));
        job(Job::Repair {
            archive: broken,
            output: fixed.clone(),
        })
        .unwrap();
        let dest = work.path(&format!("out{i}"));
        extract(&fixed, &dest, None).unwrap();
        assert_same(&dest, &work.files);
    }
}

#[test]
fn damage_is_detected_not_silently_extracted() {
    let work = Work::new();
    let archive = work.path("a.kabs");
    compress(work.dir.path(), &archive, CompressOptions::default()).unwrap();
    let mut bytes = fs::read(&archive).unwrap();
    bytes[5000] ^= 0xFF;
    fs::write(&archive, bytes).unwrap();
    let dest = work.path("out");
    assert!(extract(&archive, &dest, None).is_err());
    let leftovers = walk(&dest).into_iter().filter(|p| p.is_file()).count();
    assert_eq!(
        leftovers, 0,
        "a failed extraction must not leave partial files"
    );
}

fn walk(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        found.push(entry.path());
        if entry.path().is_dir() {
            found.extend(walk(&entry.path()));
        }
    }
    found
}

#[test]
fn selection_and_overwrite_rules() {
    let work = Work::new();
    let archive = work.path("a.kabs");
    compress(work.dir.path(), &archive, CompressOptions::default()).unwrap();
    let dest = work.path("out");
    let go = |overwrite| {
        job(Job::Extract {
            archive: archive.clone(),
            dest: dest.clone(),
            selection: vec!["data/notes.txt".into()],
            password: None,
            overwrite,
        })
        .unwrap()
    };
    assert_eq!(go(Overwrite::Rename).files, 1);
    assert!(!dest.join("data/photo.jpg").exists());
    fs::write(dest.join("data/notes.txt"), "mine").unwrap();
    assert_eq!(go(Overwrite::Skip).files, 0);
    go(Overwrite::Rename);
    assert_eq!(fs::read(dest.join("data/notes.txt")).unwrap(), b"mine");
    assert!(dest.join("data/notes (2).txt").exists());
    go(Overwrite::Replace);
    assert_eq!(
        fs::read(dest.join("data/notes.txt")).unwrap(),
        work.files["data/notes.txt"]
    );
}

#[test]
fn self_extracting_program_contains_the_archive() {
    let work = Work::new();
    let archive = work.path("a.kabs");
    compress(work.dir.path(), &archive, CompressOptions::default()).unwrap();
    let stub = work.path("stub.exe");
    fs::write(&stub, noise(30_000, 3)).unwrap();
    let exe = work.path("setup.exe");
    job(Job::Sfx {
        archive,
        stub,
        output: exe.clone(),
    })
    .unwrap();
    assert!(kabs_core::is_self_extracting(&exe));
    let dest = work.path("out");
    extract(&exe, &dest, None).unwrap();
    assert_same(&dest, &work.files);
}

#[test]
fn other_formats_round_trip() {
    let work = Work::new();
    for format in [
        Format::Zip,
        Format::SevenZ,
        Format::TarGz,
        Format::TarXz,
        Format::TarZst,
    ] {
        let archive = work.path(&format!("a.{}", format.extension()));
        let options = CompressOptions {
            format,
            ..Default::default()
        };
        compress(work.dir.path(), &archive, options).unwrap();
        let listing = list(&archive, None).unwrap();
        assert!(
            listing.entries.iter().any(|e| e.path == "data/notes.txt"),
            "{format:?}"
        );
        let dest = work.path(&format!("out-{}", format.extension()));
        extract(&archive, &dest, None).unwrap();
        assert_same(&dest, &work.files);
    }
}

#[test]
fn encrypted_zip_and_7z() {
    let work = Work::new();
    for format in [Format::Zip, Format::SevenZ] {
        let archive = work.path(&format!("s.{}", format.extension()));
        let options = CompressOptions {
            format,
            password: Some("pw-123".into()),
            ..Default::default()
        };
        compress(work.dir.path(), &archive, options).unwrap();
        assert!(
            extract(&archive, &work.path("no"), None).is_err(),
            "{format:?}"
        );
        assert!(
            extract(&archive, &work.path("bad"), Some("nope")).is_err(),
            "{format:?}"
        );
        let dest = work.path(&format!("out-{}", format.extension()));
        extract(&archive, &dest, Some("pw-123")).unwrap();
        assert_same(&dest, &work.files);
    }
}

#[test]
fn hostile_zip_cannot_write_outside_the_destination() {
    let dir = tempfile::tempdir().unwrap();
    let archive = dir.path().join("evil.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
    zip.start_file("../escaped.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    std::io::Write::write_all(&mut zip, b"gotcha").unwrap();
    zip.finish().unwrap();
    assert!(extract(&archive, &dir.path().join("out"), None).is_err());
    assert!(!dir.path().join("escaped.txt").exists());
}

#[test]
fn cancelling_leaves_no_archive_behind() {
    let work = Work::new();
    let archive = work.path("c.kabs");
    let progress = Progress::new();
    progress.cancel();
    let result = run(
        &Job::Compress {
            inputs: vec![work.path("data")],
            output: archive.clone(),
            options: CompressOptions::default(),
        },
        &progress,
    );
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(!archive.exists() && !work.path("c.kabs.part").exists());
}
