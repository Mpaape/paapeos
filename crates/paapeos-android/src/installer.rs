//! What Android says about this application and a downloaded package, the
//! system's installer, and the applications a downloaded file is handed to.

use crate::intent::DOWNLOADS;
use crate::update::{hex, Failure, Package};
use jni::errors::Result;
use jni::objects::{JByteArray, JObject, JObjectArray, JString, JValue};
use jni::{JNIEnv, JavaVM};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// `PackageManager.GET_SIGNATURES`.
const GET_SIGNATURES: i32 = 0x40;
/// `PackageManager.GET_SIGNING_CERTIFICATES`.
const GET_SIGNING_CERTIFICATES: i32 = 0x0800_0000;
/// `Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK`:
/// whoever opens the file may read that one, while it shows it.
const VIEW_FLAGS: i32 = 0x1 | 0x1000_0000;

/// Runs `operation` with the application's context. An exception a platform
/// method throws ends here: it never reaches the caller of the thread.
#[allow(unsafe_code)]
pub(crate) fn with_context<T>(
    operation: impl FnOnce(&mut JNIEnv<'_>, &JObject<'_>) -> Result<T>,
) -> Option<T> {
    let context = ndk_context::android_context();
    // SAFETY: Tao initializes ndk-context before invoking the native shell.
    let vm = unsafe { JavaVM::from_raw(context.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    // SAFETY: ndk-context owns this live global Context reference.
    let context = unsafe { JObject::from_raw(context.context().cast()) };
    let result = env.with_local_frame(64, |env| operation(env, &context));
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    result.ok()
}

/// The text a method without arguments returns; empty for `null`.
fn text(env: &mut JNIEnv<'_>, object: &JObject<'_>, method: &str) -> Result<String> {
    let value = env
        .call_method(object, method, "()Ljava/lang/String;", &[])?
        .l()?;
    string(env, value)
}

fn string(env: &mut JNIEnv<'_>, value: JObject<'_>) -> Result<String> {
    if value.is_null() {
        return Ok(String::new());
    }
    Ok(env.get_string(&JString::from(value))?.into())
}

fn package_manager<'local>(
    env: &mut JNIEnv<'local>,
    context: &JObject<'_>,
) -> Result<JObject<'local>> {
    env.call_method(
        context,
        "getPackageManager",
        "()Landroid/content/pm/PackageManager;",
        &[],
    )?
    .l()
}

/// The SHA-256 of each certificate among `signatures`, in order.
fn digests(env: &mut JNIEnv<'_>, signatures: JObject<'_>) -> Result<Vec<String>> {
    if signatures.is_null() {
        return Ok(Vec::new());
    }
    let signatures = JObjectArray::from(signatures);
    let mut digests = Vec::new();
    for index in 0..env.get_array_length(&signatures)? {
        let signature = env.get_object_array_element(&signatures, index)?;
        let certificate = JByteArray::from(
            env.call_method(&signature, "toByteArray", "()[B", &[])?
                .l()?,
        );
        digests.push(hex(&Sha256::digest(env.convert_byte_array(&certificate)?)));
    }
    digests.sort();
    Ok(digests)
}

/// The certificates of a `PackageInfo` read with
/// [`GET_SIGNING_CERTIFICATES`]; none when it tells no signer.
fn signers(env: &mut JNIEnv<'_>, info: &JObject<'_>) -> Result<Vec<String>> {
    let signing = env
        .get_field(info, "signingInfo", "Landroid/content/pm/SigningInfo;")?
        .l()?;
    if signing.is_null() {
        return Ok(Vec::new());
    }
    let signatures = env
        .call_method(
            &signing,
            "getApkContentsSigners",
            "()[Landroid/content/pm/Signature;",
            &[],
        )?
        .l()?;
    digests(env, signatures)
}

/// A `PackageInfo` without its certificates.
fn describe(env: &mut JNIEnv<'_>, info: &JObject<'_>) -> Result<Package> {
    let name = env
        .get_field(info, "packageName", "Ljava/lang/String;")?
        .l()?;
    let version_name = env
        .get_field(info, "versionName", "Ljava/lang/String;")?
        .l()?;
    Ok(Package {
        name: string(env, name)?,
        version_name: string(env, version_name)?,
        version_code: env
            .call_method(info, "getLongVersionCode", "()J", &[])?
            .j()?,
        certificates: Vec::new(),
    })
}

/// This application, as it is installed.
pub(crate) fn own() -> Option<Package> {
    with_context(|env, context| {
        let manager = package_manager(env, context)?;
        let name = text(env, context, "getPackageName")?;
        let name = env.new_string(name)?;
        let info = env
            .call_method(
                &manager,
                "getPackageInfo",
                "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
                &[JValue::Object(&name), JValue::Int(GET_SIGNING_CERTIFICATES)],
            )?
            .l()?;
        let mut package = describe(env, &info)?;
        package.certificates = signers(env, &info)?;
        Ok(package)
    })
}

/// The package in the file `path`. `None` when Android reads none there.
pub(crate) fn inspect(path: &Path) -> Option<Package> {
    let path = path.to_str()?;
    with_context(|env, context| {
        let manager = package_manager(env, context)?;
        let path = env.new_string(path)?;
        let info = archive(env, &manager, &path, GET_SIGNING_CERTIFICATES)?;
        let mut package = describe(env, &info)?;
        package.certificates = signers(env, &info)?;
        // Android 9 tells the signers of a file only the older way.
        if package.certificates.is_empty() {
            let info = archive(env, &manager, &path, GET_SIGNATURES)?;
            let signatures = env
                .get_field(&info, "signatures", "[Landroid/content/pm/Signature;")?
                .l()?;
            package.certificates = digests(env, signatures)?;
        }
        Ok(package)
    })
}

/// The `PackageInfo` of the package in the file `path`.
fn archive<'local>(
    env: &mut JNIEnv<'local>,
    manager: &JObject<'_>,
    path: &JString<'_>,
    flags: i32,
) -> Result<JObject<'local>> {
    let info = env
        .call_method(
            manager,
            "getPackageArchiveInfo",
            "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
            &[JValue::Object(path), JValue::Int(flags)],
        )?
        .l()?;
    if info.is_null() {
        return Err(jni::errors::Error::NullPtr("the package in the file"));
    }
    Ok(info)
}

/// Where downloaded packages wait for the installer: the directory
/// `updates` of the application's cache, the only one the manifest's
/// `FileProvider` shares from there.
pub(crate) fn directory() -> Option<PathBuf> {
    Some(own_directory("getCacheDir")?.0.join("updates"))
}

/// Where the files a person downloads wait for the application that opens
/// them, which the manifest's `FileProvider` shares too, and how many bytes
/// are free there.
pub(crate) fn downloads() -> Option<(PathBuf, Option<u64>)> {
    let (files, space) = own_directory("getFilesDir")?;
    Some((files.join(DOWNLOADS), space))
}

/// The directory of the application that `method` of its context names, and
/// how many bytes are free there, when Android tells.
fn own_directory(method: &str) -> Option<(PathBuf, Option<u64>)> {
    let (path, space) = with_context(|env, context| {
        let directory = env
            .call_method(context, method, "()Ljava/io/File;", &[])?
            .l()?;
        let space = env.call_method(&directory, "getUsableSpace", "()J", &[])?;
        Ok((text(env, &directory, "getAbsolutePath")?, space.j()?))
    })?;
    let path = PathBuf::from(path);
    // Zero is also what Android says when it cannot tell.
    let space = u64::try_from(space).ok().filter(|space| *space > 0);
    path.is_absolute().then_some((path, space))
}

/// Opens Android's installer on the package at `path`.
pub(crate) fn open(path: &Path) -> std::result::Result<(), Failure> {
    path.to_str()
        .and_then(|path| {
            with_context(|env, context| {
                let uri = shared(env, context, path)?;
                let kind = env.new_string("application/vnd.android.package-archive")?;
                view(env, context, &uri, &kind)
            })
        })
        .ok_or(Failure::Installer)
}

/// What another application is to do with a downloaded file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hand {
    /// Open it.
    Open,
    /// Take it, to keep it or to send it on.
    Send,
}

/// Hands the downloaded file at `path` to another application, as what its
/// name's extension says it is. Returns whether one was started.
pub(crate) fn hand(path: &Path, how: Hand) -> bool {
    let started = path.to_str().and_then(|path| {
        with_context(|env, context| {
            let uri = shared(env, context, path)?;
            let resolver = env
                .call_method(
                    context,
                    "getContentResolver",
                    "()Landroid/content/ContentResolver;",
                    &[],
                )?
                .l()?;
            let kind = env
                .call_method(
                    &resolver,
                    "getType",
                    "(Landroid/net/Uri;)Ljava/lang/String;",
                    &[JValue::Object(&uri)],
                )?
                .l()?;
            match how {
                Hand::Open => view(env, context, &uri, &kind),
                Hand::Send => send(env, context, &uri, &kind),
            }
        })
    });
    started.is_some()
}

/// The address at which another application may read the file at `path`.
fn shared<'local>(
    env: &mut JNIEnv<'local>,
    context: &JObject<'_>,
    path: &str,
) -> Result<JObject<'local>> {
    let path = env.new_string(path)?;
    let file = env.new_object(
        "java/io/File",
        "(Ljava/lang/String;)V",
        &[JValue::Object(&path)],
    )?;
    let authority = format!("{}.fileprovider", text(env, context, "getPackageName")?);
    let authority = env.new_string(authority)?;
    // A thread attached from Rust finds only the system's classes by name:
    // this one is the application's.
    let loader = env
        .call_method(context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    let name = env.new_string("androidx.core.content.FileProvider")?;
    let provider = env
        .call_method(
            &loader,
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&name)],
        )?
        .l()?;
    env.call_static_method(
        jni::objects::JClass::from(provider),
        "getUriForFile",
        "(Landroid/content/Context;Ljava/lang/String;Ljava/io/File;)Landroid/net/Uri;",
        &[
            JValue::Object(context),
            JValue::Object(&authority),
            JValue::Object(&file),
        ],
    )?
    .l()
}

/// An `Intent` of the action `name`.
fn action<'local>(env: &mut JNIEnv<'local>, name: &str) -> Result<JObject<'local>> {
    let name = env.new_string(name)?;
    env.new_object(
        "android/content/Intent",
        "(Ljava/lang/String;)V",
        &[JValue::Object(&name)],
    )
}

/// Starts `intent`, which may read what it was given.
fn start(env: &mut JNIEnv<'_>, context: &JObject<'_>, intent: &JObject<'_>) -> Result<()> {
    env.call_method(
        intent,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[JValue::Int(VIEW_FLAGS)],
    )?;
    env.call_method(
        context,
        "startActivity",
        "(Landroid/content/Intent;)V",
        &[JValue::Object(intent)],
    )?;
    Ok(())
}

/// Opens the file at `uri`, of the type `kind`.
fn view(
    env: &mut JNIEnv<'_>,
    context: &JObject<'_>,
    uri: &JObject<'_>,
    kind: &JObject<'_>,
) -> Result<()> {
    let intent = action(env, "android.intent.action.VIEW")?;
    env.call_method(
        &intent,
        "setDataAndType",
        "(Landroid/net/Uri;Ljava/lang/String;)Landroid/content/Intent;",
        &[JValue::Object(uri), JValue::Object(kind)],
    )?;
    start(env, context, &intent)
}

/// Lets the person choose who takes the file at `uri`, of the type `kind`.
fn send(
    env: &mut JNIEnv<'_>,
    context: &JObject<'_>,
    uri: &JObject<'_>,
    kind: &JObject<'_>,
) -> Result<()> {
    let intent = action(env, "android.intent.action.SEND")?;
    env.call_method(
        &intent,
        "setType",
        "(Ljava/lang/String;)Landroid/content/Intent;",
        &[JValue::Object(kind)],
    )?;
    let stream = env.new_string("android.intent.extra.STREAM")?;
    env.call_method(
        &intent,
        "putExtra",
        "(Ljava/lang/String;Landroid/os/Parcelable;)Landroid/content/Intent;",
        &[JValue::Object(&stream), JValue::Object(uri)],
    )?;
    // The permission to read, which the chooser passes on to who is chosen.
    env.call_method(
        &intent,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[JValue::Int(VIEW_FLAGS)],
    )?;
    let chooser = env
        .call_static_method(
            "android/content/Intent",
            "createChooser",
            "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;",
            &[JValue::Object(&intent), JValue::Object(&JObject::null())],
        )?
        .l()?;
    start(env, context, &chooser)
}
