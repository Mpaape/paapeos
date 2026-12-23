//! The certificate authorities the person added to this phone, and the one
//! function that configures a client with them.
//!
//! A household often signs its server's certificate with an authority of its
//! own (ADR 33), which a person installs in Android's settings. The client's
//! TLS knows only the public authorities compiled into it, so it is given
//! those of the person too: never the system's own list, and names, dates and
//! signatures are checked as before.

use paapeos_client::{ClientConfig, ClientError};

/// How Android names an entry a person added; its own begin with `system:`.
const PERSONS: &str = "user:";

/// The authorities a person added, as one PEM bundle: of the store's
/// `aliases`, only the person's are given to `read`, which returns a
/// certificate as DER. One that cannot be read, or that TLS would refuse as
/// an authority, is left out alone. `None` when nothing is left.
///
/// # Examples
///
/// ```
/// use paapeos_android::authorities::bundle;
///
/// let aliases = ["system:0a1b2c3d.0".to_string()];
/// assert_eq!(bundle(aliases, |_| unreachable!("not the person's")), None);
/// ```
pub fn bundle(
    aliases: impl IntoIterator<Item = String>,
    mut read: impl FnMut(&str) -> Option<Vec<u8>>,
) -> Option<Vec<u8>> {
    // A client refuses a bundle whole for one certificate it cannot use.
    let usable = |der: &Vec<u8>| {
        rustls::RootCertStore::empty()
            .add(der.clone().into())
            .is_ok()
    };
    let pem: String = aliases
        .into_iter()
        .filter(|alias| alias.starts_with(PERSONS))
        .filter_map(|alias| read(&alias))
        .filter(usable)
        .map(|der| paapeos_core::exposure::certs::pem(&der))
        .collect();
    (!pem.is_empty()).then(|| pem.into_bytes())
}

/// The authorities the person added to this phone now, as a PEM bundle;
/// `None` when there are none, or on another system. It reads the system's
/// store from disk: never on the thread of the screens.
#[must_use]
pub fn installed() -> Option<Vec<u8>> {
    #[cfg(target_os = "android")]
    return store::installed();
    #[cfg(not(target_os = "android"))]
    None
}

/// The configuration of every client this application makes for `server`:
/// it trusts the authorities [`installed`] now, so that one added a moment
/// ago is enough to try again.
///
/// # Errors
/// A client error when `server` is not a server's address.
pub fn config(server: &str) -> Result<ClientConfig, ClientError> {
    trusting(server, installed())
}

/// [`config`] with the authorities already read.
///
/// # Errors
/// A client error when `server` is not a server's address.
pub fn trusting(server: &str, authorities: Option<Vec<u8>>) -> Result<ClientConfig, ClientError> {
    let config = ClientConfig::new(server)?;
    Ok(match authorities {
        Some(pem) => config.extra_ca_pem(pem),
        None => config,
    })
}

/// Android's store of authorities, by its documented name.
#[cfg(target_os = "android")]
mod store {
    use crate::installer::with_context;
    use jni::errors::Result;
    use jni::objects::{JByteArray, JObject, JString, JValue};
    use jni::JNIEnv;

    pub(super) fn installed() -> Option<Vec<u8>> {
        with_context(|env, _| {
            let store = open(env)?;
            let aliases = aliases(env, &store)?;
            Ok(super::bundle(aliases, |alias| {
                let der = env.with_local_frame(8, |env| certificate(env, &store, alias));
                // What one entry throws must not reach the next.
                if env.exception_check().unwrap_or(false) {
                    let _ = env.exception_clear();
                }
                der.ok().flatten()
            }))
        })
        .flatten()
    }

    fn open<'local>(env: &mut JNIEnv<'local>) -> Result<JObject<'local>> {
        let name = env.new_string("AndroidCAStore")?;
        let store = env
            .call_static_method(
                "java/security/KeyStore",
                "getInstance",
                "(Ljava/lang/String;)Ljava/security/KeyStore;",
                &[JValue::Object(&name)],
            )?
            .l()?;
        env.call_method(
            &store,
            "load",
            "(Ljava/io/InputStream;[C)V",
            &[
                JValue::Object(&JObject::null()),
                JValue::Object(&JObject::null()),
            ],
        )?;
        Ok(store)
    }

    fn aliases(env: &mut JNIEnv<'_>, store: &JObject<'_>) -> Result<Vec<String>> {
        let entries = env
            .call_method(store, "aliases", "()Ljava/util/Enumeration;", &[])?
            .l()?;
        let mut aliases = Vec::new();
        while env
            .call_method(&entries, "hasMoreElements", "()Z", &[])?
            .z()?
        {
            // A phone has hundreds: each one's references end with it.
            aliases.push(env.with_local_frame(4, |env| {
                let alias = env
                    .call_method(&entries, "nextElement", "()Ljava/lang/Object;", &[])?
                    .l()?;
                let alias: String = env.get_string(&JString::from(alias))?.into();
                Ok::<_, jni::errors::Error>(alias)
            })?);
        }
        Ok(aliases)
    }

    fn certificate(
        env: &mut JNIEnv<'_>,
        store: &JObject<'_>,
        alias: &str,
    ) -> Result<Option<Vec<u8>>> {
        let alias = env.new_string(alias)?;
        let certificate = env
            .call_method(
                store,
                "getCertificate",
                "(Ljava/lang/String;)Ljava/security/cert/Certificate;",
                &[JValue::Object(&alias)],
            )?
            .l()?;
        // Removed since the names were read.
        if certificate.is_null() {
            return Ok(None);
        }
        let der = JByteArray::from(
            env.call_method(&certificate, "getEncoded", "()[B", &[])?
                .l()?,
        );
        env.convert_byte_array(&der).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authority(name: &str) -> Vec<u8> {
        let mut params = rcgen::CertificateParams::default();
        params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
        let key = rcgen::KeyPair::generate().unwrap();
        params.self_signed(&key).unwrap().der().to_vec()
    }

    #[test]
    fn only_what_the_person_added_is_read_and_one_bad_entry_loses_no_other() {
        let (one, two) = (authority("One"), authority("Two"));
        let aliases = [
            "system:0a1b2c3d.0",
            "user:1111aaaa.0",
            "user:unreadable.0",
            "user:damaged.0",
            "User:2222bbbb.0",
            "user:2222bbbb.0",
        ]
        .map(String::from);
        let mut read = Vec::new();
        let pem = bundle(aliases, |alias| {
            read.push(alias.to_owned());
            match alias {
                "user:1111aaaa.0" => Some(one.clone()),
                "user:2222bbbb.0" => Some(two.clone()),
                "user:damaged.0" => Some(b"not a certificate".to_vec()),
                _ => None,
            }
        })
        .unwrap();
        assert_eq!(
            read,
            [
                "user:1111aaaa.0",
                "user:unreadable.0",
                "user:damaged.0",
                "user:2222bbbb.0"
            ]
        );
        let expected = [&one, &two].map(|der| paapeos_core::exposure::certs::pem(der));
        assert_eq!(String::from_utf8(pem.clone()).unwrap(), expected.concat());
        let config = trusting("https://paapeos.example.org/", Some(pem)).unwrap();
        assert!(paapeos_client::Client::new(config).is_ok());
    }

    #[test]
    fn nothing_usable_gives_no_bundle() {
        assert_eq!(bundle([], |_| unreachable!()), None);
        assert_eq!(bundle(["user:1.0".to_owned()], |_| None), None);
        assert_eq!(bundle(["user:1.0".to_owned()], |_| Some(vec![0])), None);
        assert_eq!(installed(), None);
        assert!(config("javascript:alert(1)").is_err());
    }
}
