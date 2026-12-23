//! What the client asks Android to start: a description that knows nothing
//! of Android, and the one place that hands it over.

use paapeos_client::Url;

/// The directory of downloaded files among the application's own: the only one
/// there that `file_paths.xml` lets another application read from, one file at
/// a time, when it is handed over.
pub const DOWNLOADS: &str = "downloads";

/// Which application an [`Intent`] is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Whichever one the system chooses.
    System,
    /// The application with this package id, and no other.
    Package(&'static str),
    /// One activity of one application.
    Activity {
        /// The application's package id.
        package: &'static str,
        /// The activity's full class name.
        class: &'static str,
    },
}

/// Something to start on the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Intent {
    /// Who is to answer it.
    pub target: Target,
    /// The address to view (`ACTION_VIEW`), if there is one.
    pub address: Option<Url>,
    /// Named texts for the activity.
    pub extras: Vec<(&'static str, String)>,
}

impl Intent {
    /// Views `address` in `target`, as a link of a page does.
    ///
    /// # Examples
    ///
    /// ```
    /// use paapeos_android::intent::{Intent, Target};
    ///
    /// let address = paapeos_client::Url::parse("https://example.org/")?;
    /// let intent = Intent::view(address.clone(), Target::System);
    /// assert_eq!(intent.address, Some(address));
    /// assert!(intent.extras.is_empty());
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn view(address: Url, target: Target) -> Intent {
        Intent {
            target,
            address: Some(address),
            extras: Vec::new(),
        }
    }
}

/// Why nothing was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotStarted {
    /// No application on the device answers the intent.
    Missing,
    /// Android refused it for another reason.
    Failed,
}

#[cfg(target_os = "android")]
pub(crate) use android::start;

#[cfg(target_os = "android")]
mod android {
    use super::{Intent, NotStarted, Target};
    use jni::errors::Result;
    use jni::objects::{JObject, JValue};
    use jni::JNIEnv;

    /// `Intent.FLAG_ACTIVITY_NEW_TASK`: another application gets its own
    /// place among the recent ones, not one inside this client's.
    const NEW_TASK: i32 = 0x1000_0000;

    /// Starts `intent` from `activity`, on the thread of the screens. An
    /// exception Android throws ends here.
    pub(crate) fn start(
        env: &mut JNIEnv<'_>,
        activity: &JObject<'_>,
        intent: &Intent,
    ) -> std::result::Result<(), NotStarted> {
        if env
            .with_local_frame(32, |env| launch(env, activity, intent))
            .is_ok()
        {
            return Ok(());
        }
        let thrown = env.exception_occurred();
        let _ = env.exception_clear();
        let missing = thrown.is_ok_and(|thrown| {
            !thrown.is_null()
                && env
                    .is_instance_of(&thrown, "android/content/ActivityNotFoundException")
                    .unwrap_or(false)
        });
        Err(if missing {
            NotStarted::Missing
        } else {
            NotStarted::Failed
        })
    }

    fn launch(env: &mut JNIEnv<'_>, activity: &JObject<'_>, intent: &Intent) -> Result<()> {
        let object = env.new_object("android/content/Intent", "()V", &[])?;
        if let Some(address) = &intent.address {
            text(env, &object, "setAction", "android.intent.action.VIEW")?;
            text(
                env,
                &object,
                "addCategory",
                "android.intent.category.BROWSABLE",
            )?;
            let address = env.new_string(address.as_str())?;
            let uri = env
                .call_static_method(
                    "android/net/Uri",
                    "parse",
                    "(Ljava/lang/String;)Landroid/net/Uri;",
                    &[JValue::Object(&address)],
                )?
                .l()?;
            env.call_method(
                &object,
                "setData",
                "(Landroid/net/Uri;)Landroid/content/Intent;",
                &[JValue::Object(&uri)],
            )?;
        }
        match intent.target {
            Target::System => {}
            Target::Package(package) => text(env, &object, "setPackage", package)?,
            Target::Activity { package, class } => {
                pair(env, &object, "setClassName", package, class)?;
            }
        }
        if intent.target != Target::System {
            env.call_method(
                &object,
                "addFlags",
                "(I)Landroid/content/Intent;",
                &[JValue::Int(NEW_TASK)],
            )?;
        }
        for (name, value) in &intent.extras {
            pair(env, &object, "putExtra", name, value)?;
        }
        env.call_method(
            activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&object)],
        )?;
        Ok(())
    }

    /// Calls a method of `Intent` that takes one text.
    fn text(env: &mut JNIEnv<'_>, intent: &JObject<'_>, method: &str, value: &str) -> Result<()> {
        let value = env.new_string(value)?;
        env.call_method(
            intent,
            method,
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&value)],
        )?;
        Ok(())
    }

    /// Calls a method of `Intent` that takes two texts.
    fn pair(
        env: &mut JNIEnv<'_>,
        intent: &JObject<'_>,
        method: &str,
        first: &str,
        second: &str,
    ) -> Result<()> {
        // A frame of its own: there may be any number of extras.
        env.with_local_frame(4, |env| {
            let first = env.new_string(first)?;
            let second = env.new_string(second)?;
            env.call_method(
                intent,
                method,
                "(Ljava/lang/String;Ljava/lang/String;)Landroid/content/Intent;",
                &[JValue::Object(&first), JValue::Object(&second)],
            )?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_downloads_are_shared_from_the_applications_files() {
        let shared = include_str!("../../../packaging/android/src/main/res/xml/file_paths.xml");
        let paths: Vec<&str> = shared
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("<files-path "))
            .collect();
        let name = super::DOWNLOADS;
        let entry = format!("<files-path name=\"{name}\" path=\"{name}/\" />");
        assert_eq!(paths, [entry]);
        assert!(!shared.contains("<root-path"));
    }

    #[test]
    fn the_manifest_names_every_application_the_client_starts() {
        // Without its <queries>, Android hides an application from this one.
        let manifest = include_str!("../../../packaging/android/src/main/AndroidManifest.xml");
        let queries = manifest.split("</queries>").next().unwrap();
        for package in crate::video::PACKAGES
            .into_iter()
            .chain([crate::streaming::PACKAGE])
        {
            let entry = format!("<package android:name=\"{package}\" />");
            assert!(queries.contains(&entry), "{package}");
        }
    }
}
