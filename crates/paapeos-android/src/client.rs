//! The client's rules: how the app reaches a server, independent of any front
//! end.

use paapeos_client::{ClientConfig, ClientError};
use paapeos_core::presentation::i18n::Lang;

/// A configuration for the server at `url`, in the person's language.
///
/// The server address is the one thing the app does not take from the server:
/// it is set when the app is installed, never typed into a token.
///
/// # Errors
///
/// [`ClientError::Config`] when `url` is not an `http` or `https` address.
pub fn config(url: &str, lang: Lang) -> Result<ClientConfig, ClientError> {
    Ok(ClientConfig::new(url)?.with_lang(lang).named("android"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_http_address_is_accepted() {
        assert!(config("https://paapeos.example.org", Lang::En).is_ok());
    }

    #[test]
    fn a_non_http_address_is_refused() {
        assert!(config("not a url", Lang::En).is_err());
        assert!(config("ftp://paapeos.example.org", Lang::En).is_err());
    }

    #[test]
    fn the_address_always_ends_in_a_slash() {
        let config = config("https://paapeos.example.org/paapeos", Lang::En).unwrap();
        assert_eq!(
            config.base().as_str(),
            "https://paapeos.example.org/paapeos/"
        );
    }
}
