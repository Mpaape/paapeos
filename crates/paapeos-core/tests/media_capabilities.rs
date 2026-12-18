//! Discovery of services on the media screen.

use paapeos_core::{model::Module, service::Capability};

#[test]
fn media_managers_are_discoverable_in_the_media_module() {
    for slug in ["indexers", "subtitles"] {
        let capability = Capability::ALL.iter().find(|c| c.slug() == slug);
        assert_eq!(
            capability.map(|c| c.modules()),
            Some([Module::Media].as_slice()),
            "{slug}"
        );
    }
}
