//! JNI bridge for the Android app. Jobs and results cross as JSON strings.

use std::path::Path;
use std::sync::OnceLock;

use jni::errors::ThrowRuntimeExAndDefault;
use jni::objects::{JClass, JString};
use jni::EnvUnowned;
use kabs_core::{Error, Job, Progress};
use serde_json::json;

/// The app runs one job at a time and watches it through this.
fn progress() -> &'static Progress {
    static PROGRESS: OnceLock<Progress> = OnceLock::new();
    PROGRESS.get_or_init(Progress::new)
}

fn failure(e: &Error) -> String {
    let code = match e {
        Error::PasswordRequired => "password_required",
        Error::WrongPassword => "wrong_password",
        Error::Cancelled => "cancelled",
        Error::Corrupt(_) => "corrupt",
        _ => "error",
    };
    json!({ "ok": false, "code": code, "error": e.to_string() }).to_string()
}

fn run_json(job: &str) -> String {
    let job: Job = match serde_json::from_str(job) {
        Ok(job) => job,
        Err(e) => return failure(&Error::Other(format!("bad request: {e}"))),
    };
    progress().reset();
    match kabs_core::run(&job, progress()) {
        Ok(report) => json!({ "ok": true, "report": report }).to_string(),
        Err(e) => failure(&e),
    }
}

fn list_json(path: &str, password: &str) -> String {
    let password = (!password.is_empty()).then_some(password);
    match kabs_core::list(Path::new(path), password) {
        Ok(listing) => json!({ "ok": true, "listing": listing }).to_string(),
        Err(e) => failure(&e),
    }
}

fn progress_json() -> String {
    let p = progress();
    json!({ "fraction": p.fraction(), "current": p.current() }).to_string()
}

#[no_mangle]
pub extern "system" fn Java_io_github_engkappo_kabs_Native_run<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    job: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| -> jni::errors::Result<_> {
        let job = job.try_to_string(env)?;
        env.new_string(run_json(&job))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_io_github_engkappo_kabs_Native_list<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
    path: JString<'local>,
    password: JString<'local>,
) -> JString<'local> {
    env.with_env(|env| -> jni::errors::Result<_> {
        let path = path.try_to_string(env)?;
        let password = password.try_to_string(env)?;
        env.new_string(list_json(&path, &password))
    })
    .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_io_github_engkappo_kabs_Native_progress<'local>(
    mut env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> JString<'local> {
    env.with_env(|env| -> jni::errors::Result<_> { env.new_string(progress_json()) })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_io_github_engkappo_kabs_Native_cancel<'local>(
    _env: EnvUnowned<'local>,
    _class: JClass<'local>,
) {
    progress().cancel();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact request shapes the Kotlin app sends.
    #[test]
    fn speaks_the_apps_json() {
        let dir = std::env::temp_dir().join(format!("kabs-android-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in")).unwrap();
        std::fs::write(dir.join("in/a.txt"), "hello").unwrap();
        let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let compress = json!({
            "job": "compress", "inputs": [at("in")], "output": at("a.kabs"),
            "options": { "format": "kabs", "level": 3, "password": "pw",
                         "volume_size": null, "recovery_percent": 5 }
        });
        assert!(run_json(&compress.to_string()).contains("\"ok\":true"));
        assert!(list_json(&at("a.kabs"), "").contains("password_required"));
        assert!(list_json(&at("a.kabs"), "no").contains("wrong_password"));
        assert!(list_json(&at("a.kabs"), "pw").contains("in/a.txt"));
        let extract = json!({
            "job": "extract", "archive": at("a.kabs"), "dest": at("out"),
            "selection": [], "password": "pw", "overwrite": "rename"
        });
        assert!(run_json(&extract.to_string()).contains("\"ok\":true"));
        std::fs::write(dir.join("new.txt"), "more").unwrap();
        let add = json!({
            "job": "update", "archive": at("a.kabs"), "add": [at("new.txt")],
            "into": "in", "password": "pw"
        });
        assert!(run_json(&add.to_string()).contains("\"ok\":true"));
        assert!(list_json(&at("a.kabs"), "pw").contains("in/new.txt"));
        let delete = json!({
            "job": "update", "archive": at("a.kabs"), "remove": ["in/new.txt"],
            "password": "pw"
        });
        assert!(run_json(&delete.to_string()).contains("\"ok\":true"));
        assert!(!list_json(&at("a.kabs"), "pw").contains("in/new.txt"));
        for job in [
            json!({"job": "test", "archive": at("a.kabs"), "password": "pw"}),
            json!({"job": "repair", "archive": at("a.kabs"), "output": at("fixed.kabs")}),
        ] {
            assert!(run_json(&job.to_string()).contains("\"ok\":true"), "{job}");
        }
        assert!(run_json("{}").contains("bad request"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
