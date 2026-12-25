# Kabs (كبس)

An archiver for **Windows** and **Android**, written in Rust.

![Browsing an archive](docs/browse.png)

## Download

Get the latest build from the [Releases page](https://github.com/engkappo/kabs/releases/latest).

| File | For |
| --- | --- |
| `Kabs-x.y.z-windows-setup.exe` | Windows 10/11, 64-bit. Installs for your user, no administrator needed. |
| `Kabs-x.y.z-windows-portable.zip` | Windows, without installing. |
| `Kabs-x.y.z-android.apk` | Android 8.0 or newer (arm64, arm, x86-64). |

The programs are not code-signed, so Windows SmartScreen may warn the first
time (**More info → Run anyway**), and Android asks you to allow installing from
your browser or file manager. On first start the Android app asks for "All files
access", which it needs to compress and extract your files.

## What it does

| | |
| --- | --- |
| Create | `.kabs`, `.zip`, `.7z`, `.tar.gz`, `.tar.xz`, `.tar.zst` |
| Extract | all of the above, plus `.rar`, `.gz`, `.xz`, `.zst`, `.bz2` |
| Compression | Zstandard, LZMA2 and Brotli, six levels, automatic choice per block, "try all three" mode |
| Smaller archives | solid blocks, files grouped by type, x86 filter for programs, duplicate data stored once (content-defined chunking) |
| Safety | BLAKE3 checksum on every block, Reed-Solomon **recovery record** that repairs damaged archives |
| Privacy | XChaCha20-Poly1305 with an Argon2id key; file names are encrypted too |
| Extras | split volumes, self-extracting `.exe`, exclude patterns, multi-core, codec benchmark, Arabic file names |

RAR archives can be opened but not created: the RAR compression method is
proprietary.

## Command line

`kabs.exe` is installed next to the app.

```powershell
kabs a backup.kabs Documents -l 4 --recovery 5 -P   # compress, protect, ask for a password
kabs l backup.kabs -P                               # list
kabs t backup.kabs -P                               # test
kabs x backup.kabs -o restored -P                   # extract
kabs repair damaged.kabs fixed.kabs                 # rebuild from the recovery record
kabs a big.kabs videos --split 700m                 # split into volumes
kabs sfx backup.kabs backup.exe                     # self-extracting program
kabs a site.zip public -x "*.map" -x node_modules   # ordinary zip, leaving things out
kabs bench somefile                                 # compare codecs on your data
```

## How small?

One measurement, on 11.3 MB of Rust source code plus one program file. Your
data will differ; `kabs bench` shows what each codec does with it.

| Archive | Size |
| --- | --- |
| zip, ultra | 4.27 MB |
| kabs, normal (level 3) | 3.78 MB |
| tar.xz, ultra | 3.10 MB |
| kabs, ultra (level 5) | 2.99 MB |

## Limits

* Changing an existing archive (adding or deleting files) is not supported yet;
  create a new one.
* Symbolic links are skipped, never followed or restored.
* The desktop app's own labels are in English; the Android app is in English and
  Arabic.
* The desktop app needs OpenGL 2.0 or newer. Some virtual machines and remote
  desktops lack it; `kabs.exe` works everywhere.
* Android may stop a long job if you switch away from the app.
* With both split volumes and a recovery record, the record is added to the last
  volume, which can then be larger than the size you chose.
* The `.kabs` format is new. Keep another copy of anything you cannot lose.

## Build it yourself

Desktop (needs [Rust](https://rustup.rs)):

```sh
cargo build --release -p kabs-cli -p kabs-gui
cargo test --workspace --features kabs-core/unrar
```

Installer: compile `installer/kabs.iss` with [Inno Setup 6](https://jrsoftware.org/isinfo.php).

Android (needs the Android SDK and NDK, Gradle and
[cargo-ndk](https://github.com/bbqsrc/cargo-ndk)):

```sh
cargo ndk --platform 26 -t arm64-v8a -t armeabi-v7a -t x86_64 \
  -o android/app/src/main/jniLibs build --release -p kabs-android
gradle -p android assembleRelease
```

Every push is built and tested by [GitHub Actions](.github/workflows/build.yml),
including an install/uninstall run on Windows and native tests on an Android
emulator. Pushing a tag such as `v0.1.0` publishes a release.

To sign Android releases with your own key, add the repository secrets
`KABS_KEYSTORE_BASE64`, `KABS_KEYSTORE_PASSWORD` and `KABS_KEY_ALIAS`. Without
them each build is signed with a temporary debug key, and Android will ask you to
uninstall the old version before installing a new one.

## Layout

| Path | Contents |
| --- | --- |
| `crates/kabs-core` | compression engine and formats ([format notes](docs/FORMAT.md)) |
| `crates/kabs-cli` | the `kabs` command |
| `crates/kabs-gui` | desktop app (egui), also the self-extractor |
| `crates/kabs-android` | JNI bridge |
| `android` | Android app (Kotlin) |

## License

[MIT](LICENSE). Includes the UnRAR source for reading RAR files under its own
[terms](THIRD-PARTY.md).
