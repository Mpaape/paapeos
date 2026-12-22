//! JNI bindings for the Android Keystore's non-exportable AES keys.

use super::{failed, Cipher as VaultCipher, EncryptedVault, Sealed, VaultError, IV_BYTES};
use jni::errors::{Error, Result};
use jni::objects::{JByteArray, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use paapeos_desktop::vault::Vault;
use std::path::PathBuf;

const PURPOSE_ENCRYPT: i32 = 1;
const PURPOSE_DECRYPT: i32 = 2;
const ENCRYPT_MODE: i32 = 1;
const DECRYPT_MODE: i32 = 2;
const KEY_SIZE: i32 = 256;
const TAG_BITS: i32 = 128;

pub(super) struct AndroidCipher {
    vm: JavaVM,
}

/// A device credential encrypted by a per-server Android Keystore key.
pub struct AndroidVault(EncryptedVault<AndroidCipher>);

impl AndroidVault {
    /// Opens the vault from the Android context installed by the Tao activity.
    ///
    /// # Errors
    /// Returns an error when Android's context or private credential directory
    /// is unavailable.
    #[allow(unsafe_code)]
    pub fn from_android_context() -> std::result::Result<Self, VaultError> {
        let context = ndk_context::android_context();
        // SAFETY: Tao initializes ndk-context before invoking the native shell;
        // its context handle is a live global reference for the activity.
        let vm = unsafe { JavaVM::from_raw(context.vm().cast()) }
            .map_err(|_| VaultError::Unavailable("Android VM is unavailable".into()))?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|_| VaultError::Unavailable("Android VM is unavailable".into()))?;
        // SAFETY: ndk-context owns this live global Context reference.
        let object = unsafe { JObject::from_raw(context.context().cast()) };
        Self::from_context(&mut env, &object)
    }

    /// Opens a vault using the application's own no-backup directory. The
    /// caller supplies the activity or application context from Android.
    ///
    /// # Errors
    ///
    /// [`VaultError`] when the Android VM or private directory cannot be read.
    pub fn from_context(
        env: &mut JNIEnv<'_>,
        context: &JObject<'_>,
    ) -> std::result::Result<Self, VaultError> {
        let location = env.with_local_frame(16, |env| {
            let file = env
                .call_method(context, "getNoBackupFilesDir", "()Ljava/io/File;", &[])?
                .l()?;
            let path = JString::from(
                env.call_method(&file, "getAbsolutePath", "()Ljava/lang/String;", &[])?
                    .l()?,
            );
            let directory: String = env.get_string(&path)?.into();
            Ok::<_, Error>((env.get_java_vm()?, PathBuf::from(directory)))
        });
        clear_exception(env);
        let (vm, directory) = location.map_err(|_| {
            VaultError::Unavailable("Android credential storage is unavailable".into())
        })?;
        if !directory.is_absolute() {
            return Err(VaultError::Unavailable(
                "Android did not provide a private directory".into(),
            ));
        }
        Ok(Self(EncryptedVault::new(
            directory.join("paapeos-credentials"),
            AndroidCipher { vm },
        )))
    }
}

impl AndroidVault {
    /// The private directory the records are in, excluded from backups.
    #[must_use]
    pub fn directory(&self) -> &std::path::Path {
        &self.0.directory
    }
}

impl Vault for AndroidVault {
    fn load(&self, server: &str) -> std::result::Result<Option<String>, VaultError> {
        self.0.load(server)
    }

    fn store(&self, server: &str, credential: &str) -> std::result::Result<(), VaultError> {
        self.0.store(server, credential)
    }

    fn forget(&self, server: &str) -> std::result::Result<(), VaultError> {
        self.0.forget(server)
    }
}

impl AndroidCipher {
    fn with_env<T>(
        &self,
        stage: &str,
        operation: impl FnOnce(&mut JNIEnv<'_>) -> Result<T>,
    ) -> std::result::Result<T, VaultError> {
        let mut env = self
            .vm
            .attach_current_thread()
            .map_err(|_| VaultError::Unavailable("Android Keystore is unavailable".into()))?;
        let result = env.with_local_frame(64, operation);
        clear_exception(&mut env);
        result.map_err(|_| failed(stage))
    }
}

// An exception thrown by a platform method must not escape the JNI
// callback or be logged with credentials or addresses in its message.
fn clear_exception(env: &mut JNIEnv<'_>) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}

fn key_store<'local>(env: &mut JNIEnv<'local>) -> Result<JObject<'local>> {
    let provider = env.new_string("AndroidKeyStore")?;
    let store = env
        .call_static_method(
            "java/security/KeyStore",
            "getInstance",
            "(Ljava/lang/String;)Ljava/security/KeyStore;",
            &[JValue::Object(&provider)],
        )?
        .l()?;
    env.call_method(
        &store,
        "load",
        "(Ljava/security/KeyStore$LoadStoreParameter;)V",
        &[JValue::Object(&JObject::null())],
    )?;
    Ok(store)
}

fn get_key<'local>(
    env: &mut JNIEnv<'local>,
    store: &JObject<'_>,
    alias: &JString<'_>,
) -> Result<JObject<'local>> {
    env.call_method(
        store,
        "getKey",
        "(Ljava/lang/String;[C)Ljava/security/Key;",
        &[JValue::Object(alias), JValue::Object(&JObject::null())],
    )?
    .l()
}

fn create_key<'local>(env: &mut JNIEnv<'local>, alias: &JString<'_>) -> Result<JObject<'local>> {
    let algorithm = env.new_string("AES")?;
    let provider = env.new_string("AndroidKeyStore")?;
    let generator = env
        .call_static_method(
            "javax/crypto/KeyGenerator",
            "getInstance",
            "(Ljava/lang/String;Ljava/lang/String;)Ljavax/crypto/KeyGenerator;",
            &[JValue::Object(&algorithm), JValue::Object(&provider)],
        )?
        .l()?;
    let builder = env.new_object(
        "android/security/keystore/KeyGenParameterSpec$Builder",
        "(Ljava/lang/String;I)V",
        &[
            JValue::Object(alias),
            JValue::Int(PURPOSE_ENCRYPT | PURPOSE_DECRYPT),
        ],
    )?;
    env.call_method(
        &builder,
        "setKeySize",
        "(I)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
        &[JValue::Int(KEY_SIZE)],
    )?;
    let gcm = env.new_string("GCM")?;
    let modes = env.new_object_array(1, "java/lang/String", &gcm)?;
    env.call_method(
        &builder,
        "setBlockModes",
        "([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
        &[JValue::Object(&modes)],
    )?;
    let no_padding = env.new_string("NoPadding")?;
    let paddings = env.new_object_array(1, "java/lang/String", &no_padding)?;
    env.call_method(
        &builder,
        "setEncryptionPaddings",
        "([Ljava/lang/String;)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
        &[JValue::Object(&paddings)],
    )?;
    env.call_method(
        &builder,
        "setRandomizedEncryptionRequired",
        "(Z)Landroid/security/keystore/KeyGenParameterSpec$Builder;",
        &[JValue::Bool(1)],
    )?;
    let spec = env
        .call_method(
            &builder,
            "build",
            "()Landroid/security/keystore/KeyGenParameterSpec;",
            &[],
        )?
        .l()?;
    env.call_method(
        &generator,
        "init",
        "(Ljava/security/spec/AlgorithmParameterSpec;)V",
        &[JValue::Object(&spec)],
    )?;
    env.call_method(&generator, "generateKey", "()Ljavax/crypto/SecretKey;", &[])?
        .l()
}

fn cipher<'local>(env: &mut JNIEnv<'local>) -> Result<JObject<'local>> {
    let transformation = env.new_string("AES/GCM/NoPadding")?;
    env.call_static_method(
        "javax/crypto/Cipher",
        "getInstance",
        "(Ljava/lang/String;)Ljavax/crypto/Cipher;",
        &[JValue::Object(&transformation)],
    )?
    .l()
}

fn crypt(env: &mut JNIEnv<'_>, cipher: &JObject<'_>, aad: &[u8], input: &[u8]) -> Result<Vec<u8>> {
    let aad = env.byte_array_from_slice(aad)?;
    env.call_method(cipher, "updateAAD", "([B)V", &[JValue::Object(&aad)])?;
    let input = env.byte_array_from_slice(input)?;
    let result = JByteArray::from(
        env.call_method(cipher, "doFinal", "([B)[B", &[JValue::Object(&input)])?
            .l()?,
    );
    env.convert_byte_array(&result)
}

impl VaultCipher for AndroidCipher {
    fn seal(
        &self,
        alias: &str,
        aad: &[u8],
        plain: &[u8],
    ) -> std::result::Result<Sealed, VaultError> {
        let (iv, ciphertext) =
            self.with_env("Android Keystore could not encrypt the credential", |env| {
                let store = key_store(env)?;
                let alias = env.new_string(alias)?;
                let key = get_key(env, &store, &alias)?;
                let key = if key.is_null() {
                    create_key(env, &alias)?
                } else {
                    key
                };
                let cipher = cipher(env)?;
                env.call_method(
                    &cipher,
                    "init",
                    "(ILjava/security/Key;)V",
                    &[JValue::Int(ENCRYPT_MODE), JValue::Object(&key)],
                )?;
                let ciphertext = crypt(env, &cipher, aad, plain)?;
                let iv = JByteArray::from(env.call_method(&cipher, "getIV", "()[B", &[])?.l()?);
                Ok((env.convert_byte_array(&iv)?, ciphertext))
            })?;
        let iv: [u8; IV_BYTES] = iv
            .try_into()
            .map_err(|_| failed("Android Keystore returned an invalid IV"))?;
        Ok(Sealed { iv, ciphertext })
    }

    fn open(
        &self,
        alias: &str,
        aad: &[u8],
        sealed: &Sealed,
    ) -> std::result::Result<Vec<u8>, VaultError> {
        self.with_env(
            "Android Keystore could not authenticate the credential",
            |env| {
                let store = key_store(env)?;
                let alias = env.new_string(alias)?;
                let key = get_key(env, &store, &alias)?;
                if key.is_null() {
                    return Err(Error::NullPtr("Android Keystore key"));
                }
                let iv = env.byte_array_from_slice(&sealed.iv)?;
                let spec = env.new_object(
                    "javax/crypto/spec/GCMParameterSpec",
                    "(I[B)V",
                    &[JValue::Int(TAG_BITS), JValue::Object(&iv)],
                )?;
                let cipher = cipher(env)?;
                env.call_method(
                    &cipher,
                    "init",
                    "(ILjava/security/Key;Ljava/security/spec/AlgorithmParameterSpec;)V",
                    &[
                        JValue::Int(DECRYPT_MODE),
                        JValue::Object(&key),
                        JValue::Object(&spec),
                    ],
                )?;
                crypt(env, &cipher, aad, &sealed.ciphertext)
            },
        )
    }

    fn forget(&self, alias: &str) -> std::result::Result<(), VaultError> {
        self.with_env(
            "Android Keystore could not delete the credential key",
            |env| {
                let store = key_store(env)?;
                let alias = env.new_string(alias)?;
                env.call_method(
                    &store,
                    "deleteEntry",
                    "(Ljava/lang/String;)V",
                    &[JValue::Object(&alias)],
                )?;
                Ok(())
            },
        )
    }
}
