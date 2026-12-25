use std::fs;
use std::path::{Path, PathBuf};

use kabs_core::{list, run, CompressOptions, Error, Format, Job, Overwrite, Progress, Report};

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

fn write(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn job(job: Job) -> kabs_core::Result<Report> {
    run(&job, &Progress::new())
}

fn names(archive: &Path, password: Option<&str>) -> Vec<String> {
    let mut names: Vec<String> = list(archive, password)
        .unwrap()
        .entries
        .into_iter()
        .filter(|e| !e.is_dir)
        .map(|e| e.path)
        .collect();
    names.sort();
    names
}

fn unpack(archive: &Path, password: Option<&str>, dest: &Path) {
    job(Job::Extract {
        archive: archive.into(),
        dest: dest.into(),
        selection: Vec::new(),
        password: password.map(Into::into),
        overwrite: Overwrite::Rename,
    })
    .unwrap();
}

fn update(
    archive: &Path,
    add: &[PathBuf],
    into: &str,
    remove: &[&str],
    password: Option<&str>,
) -> kabs_core::Result<Report> {
    job(Job::Update {
        archive: archive.into(),
        add: add.to_vec(),
        into: into.into(),
        remove: remove.iter().map(|s| s.to_string()).collect(),
        password: password.map(Into::into),
        level: 3,
    })
}

struct Work {
    dir: tempfile::TempDir,
}

impl Work {
    /// `in/` holds several small files that share blocks, and one large one.
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let at = |n: &str| dir.path().join(n);
        write(&at("in/a.txt"), &b"alpha line\n".repeat(3000));
        write(&at("in/b.txt"), &b"bravo line\n".repeat(3000));
        write(&at("in/sub/c.bin"), &noise(300_000, 5));
        write(&at("in/sub/d.jpg"), &noise(50_000, 6));
        write(&at("more/e.txt"), &b"echo line\n".repeat(2000));
        write(&at("more/copy.bin"), &noise(300_000, 5));
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn make(&self, name: &str, options: CompressOptions) -> PathBuf {
        let archive = self.path(name);
        job(Job::Compress {
            inputs: vec![self.path("in")],
            output: archive.clone(),
            options,
        })
        .unwrap();
        archive
    }

    fn same(&self, dest: &Path, extracted: &str, original: &str) {
        let got = fs::read(dest.join(extracted)).unwrap();
        assert!(got == fs::read(self.path(original)).unwrap(), "{extracted}");
    }
}

fn add_then_delete(options: CompressOptions, file: &str) {
    let password = options.password.clone();
    let password = password.as_deref();
    let work = Work::new();
    let archive = work.make(file, options);

    update(&archive, &[work.path("more")], "in/new", &[], password).unwrap();
    assert_eq!(
        names(&archive, password),
        [
            "in/a.txt",
            "in/b.txt",
            "in/new/more/copy.bin",
            "in/new/more/e.txt",
            "in/sub/c.bin",
            "in/sub/d.jpg"
        ]
    );
    let dest = work.path("out1");
    unpack(&archive, password, &dest);
    work.same(&dest, "in/a.txt", "in/a.txt");
    work.same(&dest, "in/sub/c.bin", "in/sub/c.bin");
    work.same(&dest, "in/new/more/copy.bin", "more/copy.bin");

    // Delete one file out of a shared block, and a whole folder.
    update(&archive, &[], "", &["in/a.txt", "in/sub"], password).unwrap();
    assert_eq!(
        names(&archive, password),
        ["in/b.txt", "in/new/more/copy.bin", "in/new/more/e.txt"]
    );
    let dest = work.path("out2");
    unpack(&archive, password, &dest);
    work.same(&dest, "in/b.txt", "in/b.txt");
    work.same(&dest, "in/new/more/copy.bin", "more/copy.bin");
    work.same(&dest, "in/new/more/e.txt", "more/e.txt");
    job(Job::Test {
        archive: archive.clone(),
        password: password.map(Into::into),
    })
    .unwrap();
}

#[test]
fn edits_a_plain_archive() {
    add_then_delete(CompressOptions::default(), "a.kabs");
}

#[test]
fn edits_an_encrypted_archive_with_maximum_compression() {
    let options = CompressOptions {
        password: Some("pw".into()),
        level: 4,
        ..Default::default()
    };
    add_then_delete(options, "a.kabs");
}

#[test]
fn edits_a_non_solid_split_archive() {
    let options = CompressOptions {
        volume_size: Some(100_000),
        solid: false,
        ..Default::default()
    };
    add_then_delete(options, "a.kabs");
}

#[test]
fn edits_a_zip() {
    let options = CompressOptions {
        format: Format::Zip,
        ..Default::default()
    };
    add_then_delete(options, "a.zip");
}

#[test]
fn edits_an_encrypted_zip_only_with_its_password() {
    let options = CompressOptions {
        format: Format::Zip,
        password: Some("pw".into()),
        ..Default::default()
    };
    let work = Work::new();
    let archive = work.make("s.zip", options.clone());
    let before = fs::read(&archive).unwrap();
    let add = [work.path("more/e.txt")];
    assert!(matches!(
        update(&archive, &add, "", &[], None),
        Err(Error::PasswordRequired)
    ));
    assert!(matches!(
        update(&archive, &add, "", &[], Some("no")),
        Err(Error::WrongPassword)
    ));
    assert!(fs::read(&archive).unwrap() == before);
    add_then_delete(options, "a.zip");
}

#[test]
fn replaces_a_file_and_keeps_the_recovery_record() {
    let work = Work::new();
    let options = CompressOptions {
        recovery_percent: 10,
        ..Default::default()
    };
    let archive = work.make("r.kabs", options);
    write(&work.path("in/a.txt"), &b"changed\n".repeat(100));
    update(&archive, &[work.path("in/a.txt")], "in", &[], None).unwrap();
    assert_eq!(names(&archive, None).len(), 4);

    // The new record still repairs damage.
    let mut bytes = fs::read(&archive).unwrap();
    bytes[5000..6000].fill(0);
    let broken = work.path("broken.kabs");
    fs::write(&broken, bytes).unwrap();
    let fixed = work.path("fixed.kabs");
    job(Job::Repair {
        archive: broken,
        output: fixed.clone(),
    })
    .unwrap();
    let dest = work.path("out");
    unpack(&fixed, None, &dest);
    work.same(&dest, "in/a.txt", "in/a.txt");
    work.same(&dest, "in/sub/c.bin", "in/sub/c.bin");
}

#[test]
fn refuses_impossible_changes_and_leaves_the_archive_alone() {
    let work = Work::new();
    let archive = work.make("a.kabs", CompressOptions::default());
    let before = fs::read(&archive).unwrap();
    write(&work.path("clash/sub"), b"a file named like a folder");
    for result in [
        update(&archive, &[work.path("clash/sub")], "in", &[], None),
        update(&archive, &[work.path("more/e.txt")], "in/a.txt", &[], None),
        update(&archive, &[work.path("more/e.txt")], "../x", &[], None),
        update(&archive, &[], "", &["no/such/file"], None),
        update(&archive, &[], "", &[], None),
    ] {
        assert!(result.is_err());
    }
    assert!(fs::read(&archive).unwrap() == before);
    assert!(!work.path("a.kabs.part").exists());
}

#[test]
fn deleting_everything_leaves_an_empty_archive() {
    let work = Work::new();
    let archive = work.make("a.kabs", CompressOptions::default());
    update(&archive, &[], "", &["in"], None).unwrap();
    assert!(list(&archive, None).unwrap().entries.is_empty());
}
