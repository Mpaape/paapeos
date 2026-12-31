//! What the client's own pages look like: the page of signing in that the
//! server shows in a browser (ADR 86), with its stylesheet, its picture and
//! its type inside the page, since there may be no server to ask for them.
//!
//! What a page of signing in sends back, beyond the desktop client's
//! messages, is a [`Message`].

use paapeos_core::presentation::i18n::Lang;
use paapeos_desktop::page::{base64, escape, SCRIPT};
use serde::Deserialize;
use std::fmt::Write as _;
use std::sync::LazyLock;

/// The server's stylesheet of the same pages: one place for their measures.
const STYLE: &str = include_str!("../../paapeos-web/assets/gate.css");
/// Its script, of which these pages use the hour, the time left and the rain.
const GATE: &str = include_str!("../../paapeos-web/assets/gate.js");
const CITY: &[u8] = include_bytes!("../../paapeos-web/assets/night-city.webp");
/// Archivo (SIL OFL 1.1), as the television packs it.
const TYPE: &[u8] = include_bytes!("../../paapeos-tv/app/archivo.woff2");

/// Where the stylesheet asks the server for the picture and for the type.
const CITY_AT: &str = "/shell/wallpapers/night-city.webp";
const TYPE_AT: &str = "/assets/archivo.woff2";

/// What these pages have beyond the server's: a labelled line, and the pages
/// shared with the desktop client, which are plain headings, paragraphs and
/// buttons (`.shared`). Only the picture goes on behind the telephone's upper
/// bar: the panel, which stands at the lower edge, ends below it however long
/// the page is. A page of steps reaches so high that it would cut the hour in
/// two, and so does any over the keyboard of a small telephone: there the
/// picture has none.
const MORE: &str = "\
.gate{padding-top:48px}\
@media (max-width:899px){body:has(.shared ol) .sky p{display:none}}\
@media (max-width:899px) and (max-height:360px){.sky p.day,.sky p.hour{display:none}}\
.gate .offer{position:static;display:flex;margin:8px 24px auto}\
@media (max-width:379px){.gate .offer b{font-size:15px;letter-spacing:-.01em}}\
@media (min-width:900px){.gate .offer{width:432px;margin:0 0 24px}}\
.gate .last button{text-align:left}\
.moon.code.letters{font-size:calc(42 * var(--s))}\
.zone p b{white-space:nowrap}\
.zone:has(.time){padding-bottom:24px}\
.acts .problem{align-items:center;min-height:56px;margin-top:0;padding-block:8px;overflow-wrap:anywhere}\
.note .wrong{color:#ffd9e0;font-weight:600}\
.fields{--zone:180px}\
@media (max-width:899px) and (max-height:731px){.fields .wordmark,.fields .column::before{display:none}}\
.labelled{display:flex;gap:12px;margin-top:8px;line-height:24px}\
.note .labelled{margin:0;font-size:14px;line-height:20px}\
.zone p+.labelled{margin-top:0}.zone .labelled+.problem{margin-top:8px}\
.labelled span{color:var(--muted)}.labelled b{min-width:0;overflow-wrap:anywhere}\
.zone .problem{color:#ffd9e0;text-wrap:wrap;overflow-wrap:anywhere}\
.zone a{color:#6beaff}\
.shared{padding-bottom:calc(24px + env(safe-area-inset-bottom))}\
.shared p,.shared ol,.shared dl,.shared label{margin-top:8px;color:var(--muted);overflow-wrap:anywhere}\
.shared a{color:#6beaff}\
.shared .problem{display:block;color:#ffd9e0}\
.shared button,.shared .go a{display:flex;align-items:center;justify-content:center;width:100%;min-height:56px;margin-top:12px;padding:4px 16px;border-radius:8px;background:var(--accent);color:var(--on-accent);font-size:17px;line-height:24px;font-weight:700;text-align:center;text-decoration:none}\
.shared button.plain,.shared .go~button{background:var(--fill-strong);color:var(--text)}\
.shared ol{padding-left:24px}.shared li{margin-top:8px}\
.shared dl{display:grid;grid-template-columns:auto 1fr;gap:4px 16px}.shared dt{font-weight:600}.shared dd{margin:0;color:var(--text)}\
.shared form{margin-top:16px}.shared label{display:block;font-size:14px;line-height:20px;font-weight:600}\
.shared textarea{display:block;width:100%;margin-top:8px;padding:12px 16px;border:0;border-radius:8px;background:rgba(240,244,255,.07);box-shadow:inset 0 0 0 1.5px var(--edge-line);color:var(--text);font:inherit}\
.shared .small,.shared details{font-size:14px;line-height:20px}\
.shared progress{width:100%;margin-top:16px;accent-color:var(--focus)}";

/// What makes the pages of signing in send a [`Message`]. Beside a password,
/// the name goes with the button of the other device.
const SENDS: &str = "\
(function(){var send=function(m){window.ipc.postMessage(JSON.stringify(m));};\
var n=document.getElementById('name'),who=document.getElementById('who'),\
d=document.querySelector('[data-device]'),name=function(){send({kind:'name',value:n.value});};\
if(who){who.addEventListener('submit',function(e){e.preventDefault();name();});}\
if(d){d.addEventListener('click',function(){if(n.reportValidity()){name();}});}\
var c=document.querySelector('[data-certificate]');if(c){c.addEventListener('click',function(){\
send({kind:'certificate',value:document.getElementById('url').value});});}})();";

/// What keeps the phone's keyboard from covering what is needed: while a
/// field is written in, the button that sends it is on the screen too.
const KEYBOARD: &str = "\
(function(){var main=document.querySelector('.button.primary'),shows=function(){\
var at=document.activeElement;if(!main||!at||at.tagName!=='INPUT'){return;}\
main.scrollIntoView({block:'nearest'});at.scrollIntoView({block:'nearest'});};\
document.addEventListener('focusin',shows);\
if(window.visualViewport){window.visualViewport.addEventListener('resize',shows);}})();";

/// The stylesheet with the picture and the type in it.
static DRESSED: LazyLock<String> = LazyLock::new(|| {
    let city = format!("data:image/webp;base64,{}", base64(CITY));
    let letters = format!("data:font/woff2;base64,{}", base64(TYPE));
    STYLE.replace(CITY_AT, &city).replace(TYPE_AT, &letters) + MORE
});

/// What a page of signing in asks of the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    /// Ask to be let in, for the person who calls themselves this.
    Name(String),
    /// Stop waiting, or leave what is over: back to the name.
    NameAgain,
    /// How to install the certificate of the server at this address.
    Certificate(String),
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Wire {
    Name { value: String },
    NameAgain,
    Certificate { value: String },
}

/// The message a page of signing in sent, or `None` for anything else.
#[must_use]
pub fn read_message(text: &str) -> Option<Message> {
    Some(match serde_json::from_str::<Wire>(text).ok()? {
        Wire::Name { value } => Message::Name(value),
        Wire::NameAgain => Message::NameAgain,
        Wire::Certificate { value } => Message::Certificate(value),
    })
}

/// What the moon says.
#[derive(Debug, Clone, Copy)]
pub enum Moon<'a> {
    /// The hour of the phone, which the script writes.
    Hour,
    /// Nothing: where the hour would be, a newer version of the client is
    /// offered, as the server's page offers the client to a phone.
    Newer {
        /// Which one, as text.
        says: &'a str,
        /// What its button says.
        act: &'a str,
        /// Where that leads, in the browser.
        page: &'a str,
    },
    /// A code, and its name for who hears the page.
    Code(&'a str, &'a str),
}

/// A panel of the pages of signing in, its parts already markup: the title,
/// the zone, two places for controls and the last line keep their places
/// from one page to the next.
#[derive(Debug, Clone, Copy)]
pub struct Panel<'a> {
    /// The title.
    pub title: &'a str,
    /// Under it.
    pub zone: &'a str,
    /// The controls, one below the other.
    pub acts: &'a str,
    /// The last line. Empty, it keeps its place.
    pub last: &'a str,
}

impl Panel<'_> {
    fn html(&self) -> String {
        format!(
            "<section class=\"panel\"><h1>{}</h1><div class=\"zone\">{}</div>\
             <div class=\"acts\">{}</div><div class=\"last\">{}</div></section>",
            self.title, self.zone, self.acts, self.last
        )
    }
}

/// The whole page of `panel`.
#[must_use]
pub fn panel(lang: Lang, moon: Moon<'_>, panel: &Panel<'_>) -> String {
    page(lang, "base", moon, &panel.html())
}

/// The whole page of a `panel` with two fields under a line.
#[must_use]
pub fn fields(lang: Lang, moon: Moon<'_>, panel: &Panel<'_>) -> String {
    page(lang, "fields", moon, &panel.html())
}

/// The whole page of a body shared with the desktop client.
#[must_use]
pub fn shared(lang: Lang, moon: Moon<'_>, body: &str) -> String {
    let body = format!("<section class=\"panel shared\">{body}</section>");
    page(lang, "form", moon, &body)
}

/// `frame` is the stylesheet's name for the height of the panel, on which the
/// size of the picture depends.
fn page(lang: Lang, frame: &str, moon: Moon<'_>, column: &str) -> String {
    let offer = match moon {
        Moon::Newer { says, act, page } => format!(
            "<a class=\"offer\" href=\"{}\"><span><b>{}</b></span><i>{}</i></a>",
            escape(page),
            escape(says),
            escape(act)
        ),
        Moon::Hour | Moon::Code(..) => String::new(),
    };
    let moon = match moon {
        Moon::Newer { .. } => String::new(),
        Moon::Hour => "<p class=\"day\" data-day></p>\
                       <p class=\"moon hour\" data-hour aria-hidden=\"true\"></p>"
            .to_owned(),
        Moon::Code(code, name) => {
            // Two digits, six in two groups, or the letters of a server
            // older than the digits.
            let long = match code.chars().count() {
                0..=2 => "",
                3..=7 => " long",
                _ => " long letters",
            };
            format!(
                "<p class=\"moon code{long}\" role=\"img\" aria-label=\"{}\">{}</p>",
                escape(name),
                escape(code)
            )
        }
    };
    let mut out = String::with_capacity(DRESSED.len() + 16 * 1024);
    let _ = write!(
        out,
        "<!doctype html><html lang=\"{}\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1, viewport-fit=cover\">\
         <title>paapeOS</title><style>{}</style></head>\
         <body class=\"{frame}\"><div class=\"sky\">{moon}</div><main class=\"gate\">{offer}<div class=\"column\">\
         <p class=\"wordmark\">paapeOS</p>{column}</div></main>\
         <script>{SCRIPT}</script><script>{SENDS}</script><script>{KEYBOARD}</script>\
         <script>{GATE}</script></body></html>",
        lang.code(),
        *DRESSED
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_holds_everything_it_shows() {
        let shown = shared(Lang::Pt, Moon::Hour, "<h1>x</h1>");
        assert!(shown.contains("data:image/webp;base64,UklGR"));
        assert!(shown.contains("data:font/woff2;base64,d09GMg"));
        // Nothing is left to ask a server for.
        for part in ["url(/", CITY_AT, TYPE_AT, "src=\"/", "href=\"/"] {
            assert!(!shown.contains(part), "{part}");
        }
        assert!(shown.starts_with("<!doctype html><html lang=\"pt\">"));
        // Small enough to hand to the web view whole.
        assert!(shown.len() < 600 * 1024, "{}", shown.len());
    }

    /// These pages mark with `data-send` the buttons that send a message, and
    /// the server's script the ones that copy: it must leave ours alone, or
    /// Cancel would put `name_again` in the clipboard.
    #[test]
    fn the_script_of_the_server_does_not_copy_what_a_button_sends() {
        let taken: Vec<&str> = GATE.split("all(\"[data-send]").skip(1).collect();
        assert!(!taken.is_empty());
        for rest in taken {
            assert!(rest.starts_with("[data-done]\")"), "{}", &rest[..40]);
        }
        assert!(!SCRIPT.contains("data-done") && !SENDS.contains("data-done"));
    }

    #[test]
    fn only_the_messages_of_these_pages_are_read() {
        for (text, message) in [
            (
                r#"{"kind":"name","value":"Bo"}"#,
                Message::Name("Bo".into()),
            ),
            (r#"{"kind":"name_again"}"#, Message::NameAgain),
            (
                r#"{"kind":"certificate","value":"example.org"}"#,
                Message::Certificate("example.org".into()),
            ),
        ] {
            assert_eq!(read_message(text), Some(message));
        }
        for other in [
            "",
            r#"{"kind":"retry"}"#,
            r#"{"kind":"name"}"#,
            r#"{"kind":"name","value":"Bo","role":"operator"}"#,
        ] {
            assert_eq!(read_message(other), None, "{other}");
        }
    }
}
