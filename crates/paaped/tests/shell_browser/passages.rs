//! What a person does changes the page, whatever the browser draws and
//! whoever holds the focus (ADR 88): the passage from one screen to the next
//! is a picture of the change, never its condition.

use super::*;

/// The screen called `title` is there with its figure, however it came.
#[track_caller]
fn stands_there(browser: &mut Browser, title: &str) {
    browser.wait_for(
        title,
        &format!("document.querySelector('#wins .fr .cab')?.textContent === '{title}' && document.querySelector('#wins .fr .fig>svg')"),
    );
}

const PART: &str = "document.querySelectorAll('.fr .alvos [role]')[1].focus()";

/// The answers of the server to a place that is opened are held while
/// `motion.hold` is set, and given by `ANSWERS`.
const HELD: &str =
    "(() => { const ask = window.fetch; motion.late = []; window.fetch = (path, how) => \
     path === '/api/v1/ui/open' && motion.hold \
     ? new Promise(done => motion.late.push(() => done(ask(path, how)))) : ask(path, how); })()";
const ANSWERS: &str = "motion.hold = false; motion.late.splice(0).forEach(answer => answer()); \
     new Promise(done => setTimeout(done, 500))";
/// A screen is being read in the window, and nothing moves.
const READ: &str =
    "motion.late.length && document.querySelector('#wins .waits') && !motion.running";

/// A browser that takes no picture of the page never calls what the passage
/// was given, whether it goes on drawing frames or stands still. Opening, the
/// next thing and the way back happen all the same, once each, also when the
/// browser calls it after all, as it does for a passage that is skipped.
#[test]
fn a_passage_the_browser_never_draws_loses_nothing() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    browser.emulate(1440, 900, false, true);
    sign_in(browser, &lab.url, &lab.token);
    arrange_by_hand(browser, &lab.url);
    for (draws, called_when_skipped) in [(true, false), (true, true), (false, true)] {
        open_moving_figure(browser, &lab.url, false);
        if !draws {
            browser.eval("window.requestAnimationFrame = () => 0");
        }
        browser.eval(&format!(
            "document.startViewTransition = change => {{ const never = new Promise(() => {{ }}); \
             return {{ ready: never, finished: never, updateCallbackDone: never, \
             skipTransition: () => {{ if ({called_when_skipped}) change(); }} }}; }}"
        ));
        browser.eval(PART);
        browser.enter();
        stands_there(browser, "beta");
        browser.key("PageDown", 34, 0);
        stands_there(browser, "gama");
        browser.key("Escape", 27, 0);
        stands_there(browser, "Máquinas");
        // One key is one level: nothing comes of it a second time.
        browser.eval("new Promise(done => setTimeout(done, 2500))");
        stands_there(browser, "Máquinas");
        assert_eq!(
            browser.eval("document.querySelector('.vt')"),
            serde_json::Value::Null
        );
        browser.key("Escape", 27, 0);
        browser.wait_for("the home", "!document.querySelector('#wins>*')");
    }
    browser.nothing_went_wrong("a passage that is never drawn");
}

/// What the home shows by itself, the address of a server with one device,
/// waits for an answer of the server. A window opened meanwhile is not
/// covered by it, and no key meant for the window ends in it.
#[test]
fn what_comes_by_itself_covers_no_window_and_takes_no_key_of_it() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    browser.emulate(1440, 900, false, true);
    sign_in(browser, &lab.url, &lab.token);
    arrange_by_hand(browser, &lab.url);
    // The answer that brings the panel is held until it is let go.
    let held = browser.call(
        "Page.addScriptToEvaluateOnNewDocument",
        serde_json::json!({ "source":
            "(() => { const ask = window.fetch; window.offers = []; window.fetch = (path, how) => \
             path === '/api/v1/device/offer' && how.method === 'POST' && offers \
             ? new Promise(done => offers.push(() => done(ask(path, how)))) : ask(path, how); })()" }),
    );
    browser.eval("localStorage.removeItem('paapeos.shell.single')");
    clear_windows(browser);
    browser.open(&format!("{}/shell", lab.url));
    home(browser);
    // Asked for while the home is free, and answered over a window.
    browser.wait_for("the panel being asked for", "offers.length");
    moving_figure(browser, false);
    browser.eval("offers.splice(0).forEach(go => go()); offers = null; new Promise(done => setTimeout(done, 1500))");
    let came = browser.eval("!!document.querySelector('#layers .dv-add')");
    browser.eval(PART);
    browser.enter();
    shows(browser, "beta");
    browser.key("Escape", 27, 0);
    shows(browser, "Máquinas");
    assert_eq!(came, false, "the panel came over a window");
    // The request of another device comes over a window: it takes no focus,
    // and so none of its keys.
    browser.eval("paapeosShell.layer('dv', document.createElement('p'), null, { still: true })");
    browser.key("Escape", 27, 0);
    browser.wait_for("the home", "!document.querySelector('#wins>*')");
    assert_eq!(browser.eval("paapeosShell.layered()"), true, "it is there");
    // With no window it has the key.
    browser.key("Escape", 27, 0);
    browser.wait_for("nothing over the home", "!paapeosShell.layered()");
    browser.call(
        "Page.removeScriptToEvaluateOnNewDocument",
        serde_json::json!({ "identifier": held["identifier"] }),
    );
    browser.nothing_went_wrong("what comes by itself");
}

/// While the next screen is read, what held the focus is gone from the page
/// and nothing holds it. Escape gives that screen up, and its late answer
/// takes nobody back to it.
#[test]
fn escape_is_heard_while_the_next_screen_is_read() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    browser.emulate(1440, 900, false, true);
    sign_in(browser, &lab.url, &lab.token);
    arrange_by_hand(browser, &lab.url);
    open_moving_figure(browser, &lab.url, false);
    browser.eval(HELD);
    let (waits, answers) = (READ, ANSWERS);
    let nobody = "document.activeElement === document.body";
    // Something that came by itself stands over the window, as the request of
    // another device does: with the focus nowhere, the key is still the
    // window's.
    browser.eval("paapeosShell.layer('dv', document.createElement('p'), null, { still: true })");

    browser.eval("motion.hold = true");
    browser.eval(PART);
    browser.enter();
    browser.wait_for("the screen being read", waits);
    assert_eq!(browser.eval(nobody), true, "nothing holds the focus");
    browser.key("Escape", 27, 0);
    shows(browser, "Máquinas");
    browser.eval(answers);
    shows(browser, "Máquinas");
    assert_eq!(browser.eval("paapeosShell.layered()"), true, "it is there");
    browser.eval("paapeosShell.closeLayer(false)");

    // The same on the way to the next thing of its kind.
    browser.eval(PART);
    browser.enter();
    shows(browser, "beta");
    browser.eval("motion.hold = true");
    browser.key("PageDown", 34, 0);
    browser.wait_for("the next one being read", waits);
    browser.key("Escape", 27, 0);
    shows(browser, "beta");
    browser.eval(answers);
    shows(browser, "beta");
    browser.key("Escape", 27, 0);
    shows(browser, "Máquinas");
    browser.nothing_went_wrong("a key while a screen is read");
}

/// On a slow machine the browser takes the picture of a passage long after
/// it was asked for. A key that comes before it is decided from where the
/// passage leads, and not from the page as it still stands: Escape gives up
/// the screen that was asked for, and does not close the window under it.
#[test]
fn a_key_that_comes_before_the_passage_is_drawn_finds_what_was_done() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    browser.emulate(1440, 900, false, true);
    sign_in(browser, &lab.url, &lab.token);
    arrange_by_hand(browser, &lab.url);
    open_moving_figure(browser, &lab.url, false);
    browser.eval(HELD);
    // No picture is taken and no frame is drawn: what was asked for would
    // wait two seconds.
    browser.eval("window.requestAnimationFrame = () => 0");
    browser.eval(
        "document.startViewTransition = () => { const never = new Promise(() => { }); \
         return { ready: never, finished: never, updateCallbackDone: never, skipTransition: () => { } }; }",
    );
    let windows = "document.querySelectorAll('#wins>*').length";

    browser.eval("motion.hold = true");
    browser.eval(PART);
    browser.enter();
    browser.key("Escape", 27, 0);
    // The screen was asked for before the key was heard, and the key gave it up.
    assert_eq!(
        browser.eval("motion.late.length"),
        1,
        "the screen was asked for"
    );
    stands_there(browser, "Máquinas");
    assert_eq!(browser.eval(windows), 1, "the window is still there");
    // Neither its answer nor the two seconds bring anything more.
    browser.eval(ANSWERS);
    browser.eval("new Promise(done => setTimeout(done, 2500))");
    stands_there(browser, "Máquinas");
    assert_eq!(browser.eval(windows), 1, "the window is still there");

    // Two keys in a row are two levels: the screen, then the window.
    browser.eval(PART);
    browser.enter();
    stands_there(browser, "beta");
    browser.key("Escape", 27, 0);
    browser.key("Escape", 27, 0);
    browser.wait_for("the home", "!document.querySelector('#wins>*')");
    browser.nothing_went_wrong("a key before the passage is drawn");
}

/// On a phone the way back is the browser's. While the next screen is read it
/// gives that screen up, as Escape does, and the window keeps its step: the
/// next way back leaves the window, and no sooner.
#[test]
fn the_way_back_of_a_phone_gives_up_a_screen_that_is_being_read() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let mut browser = Browser::start(&chromium);
    let browser = &mut browser;
    browser.emulate(390, 844, true, true);
    sign_in(browser, &lab.url, &lab.token);
    arrange_by_hand(browser, &lab.url);
    open_moving_figure(browser, &lab.url, true);
    browser.eval(HELD);
    let steps = "(history.state && history.state.shell) || 0";
    let open = browser.eval(steps);

    browser.eval("motion.hold = true");
    browser.eval(PART);
    browser.enter();
    browser.wait_for("the screen being read", READ);
    browser.eval("history.back()");
    shows(browser, "Máquinas");
    browser.eval(ANSWERS);
    shows(browser, "Máquinas");
    browser.wait_for("the step of the window", &format!("({steps}) === {open}"));

    // The same from a screen of the next level, on the way to the one beside it.
    browser.eval(PART);
    browser.enter();
    shows(browser, "beta");
    let deep = browser.eval(steps);
    browser.eval("motion.hold = true");
    browser.key("PageDown", 34, 0);
    browser.wait_for("the next one being read", READ);
    browser.eval("history.back()");
    shows(browser, "beta");
    browser.eval(ANSWERS);
    shows(browser, "beta");
    browser.wait_for("the step of that screen", &format!("({steps}) === {deep}"));

    // And back from there, a level at a time.
    browser.eval("history.back()");
    shows(browser, "Máquinas");
    browser.eval("history.back()");
    browser.wait_for("the home", "!document.querySelector('#wins>*')");
    browser.nothing_went_wrong("the way back while a screen is read");
}
