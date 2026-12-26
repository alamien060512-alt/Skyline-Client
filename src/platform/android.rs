//! Android integration through JNI. `MainActivity.java` holds the Java half.

use android_activity::AndroidApp;
use anyhow::{Context, Result, anyhow};
use jni::objects::{JClass, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};

static APP: Mutex<Option<AndroidApp>> = Mutex::new(None);
/// URIs and file paths handed over by intents and pickers.
static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Must run first in `android_main`, before any networking.
pub fn init(app: AndroidApp) -> Result<()> {
    *APP.lock() = Some(app);
    let c = ndk_context::android_context();
    // SAFETY: android-activity published a valid VM and a global reference to the application
    // object, and both live as long as the process.
    let vm = unsafe { JavaVM::from_raw(c.vm().cast()) }?;
    let env = vm.attach_current_thread_permanently()?;
    // The TLS verifier asks Android's trust store and needs the VM and app context for it.
    // SAFETY: `env` belongs to this attached thread and the context reference is valid.
    let outcome = unsafe {
        let mut unowned = jni22::EnvUnowned::from_raw(env.get_raw().cast());
        unowned
            .with_env(|e| {
                let context = jni22::objects::JObject::from_raw(e, c.context().cast());
                rustls_platform_verifier::android::init_with_env(e, context)
            })
            .into_outcome()
    };
    match outcome {
        jni22::Outcome::Ok(()) => {}
        jni22::Outcome::Err(e) => anyhow::bail!("certificate verifier: {e}"),
        jni22::Outcome::Panic(_) => anyhow::bail!("certificate verifier panicked"),
    }
    Ok(())
}

/// Runs `f` with the current activity, turning Java exceptions into errors.
fn activity<R>(f: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> jni::errors::Result<R>) -> Result<R> {
    let app = APP.lock().clone().context("no activity")?;
    // SAFETY: both pointers are valid while `app` is alive, and `JObject` does not free the
    // reference it wraps.
    let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }?;
    let mut env = vm.attach_current_thread()?;
    let act = unsafe { JObject::from_raw(app.activity_as_ptr().cast()) };
    let r = env.with_local_frame(16, |env| f(env, &act));
    if env.exception_check()? {
        env.exception_describe()?;
        env.exception_clear()?;
    }
    r.map_err(|e| anyhow!("Android call failed: {e}"))
}

fn call(method: &str, args: &[&str]) -> Result<()> {
    activity(|env, act| {
        let strings = args.iter().map(|a| env.new_string(a).map(JObject::from)).collect::<jni::errors::Result<Vec<_>>>()?;
        let sig = format!("({})V", "Ljava/lang/String;".repeat(args.len()));
        let values: Vec<JValue<'_, '_>> = strings.iter().map(JValue::Object).collect();
        env.call_method(act, method, sig, &values).map(drop)
    })
}

/// Asks `PackageManager` whether an app is installed.
pub fn is_package_installed(package: &str) -> Result<bool> {
    activity(|env, act| {
        let pm = env.call_method(act, "getPackageManager", "()Landroid/content/pm/PackageManager;", &[])?.l()?;
        let name = env.new_string(package)?;
        let r = env.call_method(&pm, "getPackageInfo", "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;", &[JValue::Object(&name), JValue::Int(0)]);
        match r {
            Ok(v) => Ok(!v.l()?.is_null()),
            Err(jni::errors::Error::JavaException) => {
                let e = env.exception_occurred()?;
                env.exception_clear()?;
                if env.is_instance_of(&e, "android/content/pm/PackageManager$NameNotFoundException")? { Ok(false) } else { Err(jni::errors::Error::JavaException) }
            }
            Err(e) => Err(e),
        }
    })
}

pub fn app_storage_dir() -> Option<PathBuf> {
    let app = APP.lock().clone()?;
    app.external_data_path().or_else(|| app.internal_data_path())
}

pub fn open_url(url: &str) {
    if !["https://", "http://", "market://"].iter().any(|s| url.starts_with(s)) {
        log::warn!("refused to open {url}");
        return;
    }
    if let Err(e) = call("openUrl", &[url]) {
        log::warn!("{e:#}");
    }
}

/// Android has no public way to open a folder, so the location is shown instead.
pub fn open_folder(dir: &Path) {
    if let Err(e) = call("showMessage", &[&dir.to_string_lossy()]) {
        log::warn!("{e:#}");
    }
}

/// Opens the system picker. Results arrive later through [`take_opened`].
pub fn pick_files() -> Vec<PathBuf> {
    if let Err(e) = call("pickFiles", &[]) {
        log::warn!("{e:#}");
    }
    vec![]
}

/// Lets the user choose where to save a copy of `file` (`ACTION_CREATE_DOCUMENT`).
pub fn create_document(file: &Path) -> Result<()> {
    let name = file.file_name().context("no file name")?.to_string_lossy();
    call("saveAs", &[&file.to_string_lossy(), &name])
}

/// Opens the system page where the user can grant access to shared storage.
pub fn request_storage_access() {
    if let Err(e) = call("requestStorage", &[]) {
        log::warn!("{e:#}");
    }
}

pub fn show_message(text: &str) {
    let _ = call("showMessage", &[text]);
}

pub fn take_opened() -> Vec<String> {
    std::mem::take(&mut *OPENED.lock())
}

pub fn register_protocols() -> std::io::Result<()> {
    Ok(()) // the manifest declares them
}

/// Called by `MainActivity` with a URI or the path of a copied file.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_rustbedrock_client_MainActivity_nativeOpen<'a>(mut env: JNIEnv<'a>, _: JClass<'a>, what: JString<'a>) {
    if let Ok(s) = env.get_string(&what) {
        OPENED.lock().push(s.into());
    }
}
