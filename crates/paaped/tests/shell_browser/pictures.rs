//! A picture that does not come, in a real browser: in its place stands a
//! cover with the name of its title, of the same shape and size, and never
//! the browser's sign of a broken picture.

use super::*;

/// What the shell asks for a picture.
const PICTURES: &str = "*/api/v1/media/*picture*";
/// Every picture of the figure is known to be lost, and its cover says the
/// title or, where the title stands beside it, that it is a picture.
const COVERED: &str = "(all => all.length >= 2 && all.every(c => { \
    const [image, words] = [c.querySelector('image'), c.querySelector('text,path')]; \
    return image.hasAttribute('data-lost') && getComputedStyle(image).visibility === 'hidden' \
        && words && getComputedStyle(words).visibility === 'visible'; \
    }))([...document.querySelectorAll('#wins .fig .cover')])";

/// How many covers say the name of a title that stands beside them or under
/// them as well.
const TWICE: &str = "[...document.querySelectorAll('#wins .ci.lost')].filter(cover => { \
    const name = cover.innerText.trim(), title = cover.closest('.card')?.querySelector('.ct'); \
    return name && title && title.getBoundingClientRect().width > 2 && title.innerText.trim() === name; \
    }).length";

/// Opens Media and goes to its covers, which a phone has under the figure: the
/// browser asks for a picture when somebody comes near it.
fn go_to_the_covers(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/shell"));
    home(browser);
    open_window(browser, "module:media");
    // The figure comes after the rest, and moves what is under it.
    browser.wait_for(
        "the figure and the covers",
        "document.querySelector('#wins .fig>svg') && document.querySelector('#wins .ci')",
    );
    browser.wait_for("the window at rest", AT_REST);
    browser.eval("document.querySelector('#wins .ci').scrollIntoView({ block: 'nearest' })");
}

/// The boxes of what `selector` finds, each as its width and height.
fn sizes(browser: &mut Browser, selector: &str) -> serde_json::Value {
    browser.eval(&format!(
        "[...document.querySelectorAll('{selector}')].map(e => e.getBoundingClientRect()).map(r => [Math.round(r.width), Math.round(r.height)])"
    ))
}

#[test]
fn a_picture_that_does_not_come_is_a_cover_with_its_name() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::with_pictures("served");
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    // A browser keeps a picture for a day, and would not ask for it again.
    browser.call(
        "Network.setCacheDisabled",
        serde_json::json!({ "cacheDisabled": true }),
    );
    browser.emulate(1440, 900, false, true);
    sign_in(browser, &lab.url, &lab.token);
    for (size, width, height, phone) in
        [("1440x900", 1440, 900, false), ("393x851", 393, 851, true)]
    {
        browser.emulate(width, height, phone, true);
        go_to_the_covers(browser, &lab.url);
        browser.wait_for(
            "the pictures",
            "document.querySelectorAll('#wins .fig .cover').length >= 2 \
             && [...document.querySelectorAll('#wins .ci')].some(i => i.complete && i.naturalWidth)",
        );
        browser.wait_for("the window at rest", AT_REST);
        // What lies under a picture that is there is not read over it.
        let under = "[...document.querySelectorAll('#wins .fig .cover :is(text,path)')].every(e => getComputedStyle(e).visibility === 'hidden')";
        assert_eq!(browser.eval(under), true, "{size}");
        let covers = sizes(browser, "#wins .ci");
        browser.nothing_went_wrong(&format!("{size}: the pictures"));

        // One that fails long after it was drawn.
        browser.eval(
            "(() => { const i = document.querySelector('#wins .fig image.pic'); i.was = i.getAttribute('href'); i.setAttribute('href', '/shell/no-such-picture'); })()",
        );
        let lost = "document.querySelector('#wins .fig image.pic').hasAttribute('data-lost')";
        browser.wait_for("the picture that is lost", lost);
        browser.only_this_went_wrong("a picture lost later", "no-such-picture");
        browser.eval(
            "(i => i.setAttribute('href', i.was))(document.querySelector('#wins .fig image.pic'))",
        );
        browser.wait_for("the picture again", &format!("!{lost}"));

        // None of them comes, from the start.
        browser.held = (422, r#"{"error":"its image proxy serves no pictures"}"#);
        browser.hold(&[PICTURES]);
        go_to_the_covers(browser, &lab.url);
        browser.wait_for("the covers of the figure", COVERED);
        browser.wait_for(
            "the covers under it",
            "[...document.querySelectorAll('#wins .ci.lost')].some(c => c.innerText.trim())",
        );
        browser.wait_for("the window at rest", AT_REST);
        assert_eq!(
            sizes(browser, "#wins .ci"),
            covers,
            "{size}: the same places"
        );
        browser.shot(&format!("{size}-media-without-pictures"));
        // Read again, the same drawing: the pictures are still not there.
        browser.eval(
            "(() => { const [win] = paapeosShell.window.W.values(), v = win.views[win.views.length - 1]; \
             v.at = 0; v.sig = ''; document.dispatchEvent(new Event('visibilitychange')); \
             return new Promise(done => setTimeout(done, 2500)); })()",
        );
        browser.wait_for("the covers after another reading", COVERED);
        // A cover says the name of its title only where nothing else does.
        // On the page of a title the still has its name under it.
        assert_eq!(browser.eval(TWICE), 0, "{size}: a name is read twice");
        browser.click("a title", "#wins button.card:has(.ci)");
        browser.wait_for(
            "the still without its picture",
            "document.querySelector('#wins .c-still .ci.lost')",
        );
        assert_eq!(
            browser.eval(TWICE),
            0,
            "{size}: a name is read twice on the page of a title"
        );
        let sign =
            "getComputedStyle(document.querySelector('#wins .c-still .ci.lost svg')).display";
        assert_ne!(browser.eval(sign), "none", "{size}: the still has no sign");
        if phone {
            // The title of the window ends before the time of its reading.
            let gap = browser.eval(
                "document.querySelector('#wins .on>.foot').getBoundingClientRect().left \
                 - document.querySelector('#wins .on .tb .tt').getBoundingClientRect().right",
            );
            assert!(
                gap.as_f64().is_some_and(|gap| gap >= 4.0),
                "{size}: the title runs into the time of the reading: {gap}"
            );
        }
        browser.hold(&[]);
        browser.only_this_went_wrong("pictures refused", "picture");
    }
}

/// A request manager that serves no pictures: what it has under way is drawn
/// with its cover all the same, the other pictures come, and Settings says
/// which option turns them on.
#[test]
fn a_manager_without_pictures_is_told_in_settings() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::with_pictures("refused");
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    browser.emulate(1440, 900, false, true);
    sign_in(browser, &lab.url, &lab.token);
    clear_windows(browser);
    browser.open(&format!("{}/shell", lab.url));
    home(browser);
    let services = r#"{"kind":"settings","part":"services"}"#;
    let told = |browser: &mut Browser| {
        ask(browser, "POST", "/api/v1/ui/open", services)
            .to_string()
            .contains("Enable Image Caching")
    };
    assert!(!told(browser), "nobody asked it for a picture yet");
    open_window(browser, "module:media");
    browser.wait_for(
        "the cover of what arrives",
        "document.querySelector('#wins .fig image.pic[data-lost]')",
    );
    browser.wait_for(
        "the pictures of the media server",
        "[...document.querySelectorAll('#wins .ci')].some(i => i.complete && i.naturalWidth)",
    );
    browser.shot("1440x900-media-manager-without-pictures");
    assert!(told(browser), "Settings says nothing of it");
    browser.only_this_went_wrong("the pictures it refuses", "/api/v1/media/requests/");
}
