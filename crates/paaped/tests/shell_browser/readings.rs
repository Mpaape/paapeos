//! A place shown from an earlier reading, in a real browser: the server
//! answers at once from what it read last and says its age, and the window
//! asks again soon, until the new reading is there.

use super::*;

/// How many times the screen of the figure was asked for.
const ASKS: &str = "motion.asks";

/// Waits until the screen was asked for `more` times more, which it is every
/// three seconds while it is shown from an earlier reading, and every thirty
/// otherwise.
#[track_caller]
fn asked_again_soon(browser: &mut Browser, more: u64, when: &str) {
    let from = browser.eval(ASKS).as_u64().expect("a number");
    let started = Instant::now();
    browser.wait_for(when, &format!("{ASKS} >= {}", from + more));
    let took = started.elapsed();
    assert!(took < Duration::from_secs(20), "{when}: {took:?}");
}

/// The answer of the server carries the age of its reading. The window asks
/// for the new one every three seconds, in front or behind another window,
/// and no longer once it is there: what says that it is being read again does
/// not go on saying it.
#[test]
fn a_screen_from_an_earlier_reading_is_asked_for_again_until_the_new_one_is_there() {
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
    // The reading is twelve minutes old, and the server says so.
    browser.eval(
        "(() => { const ask = window.fetch; motion.aged = 720; motion.asks = 0; window.fetch = (path, how) => \
         path !== '/api/v1/ui/media' ? ask(path, how) : ask(path, how).then(answer => { motion.asks++; \
         return motion.aged ? new Response(answer.body, { headers: { age: String(motion.aged) } }) : answer; }); })()",
    );
    browser.eval("motion.read(40)");
    browser.wait_for("the reading with its age", &format!("{ASKS} >= 1"));
    asked_again_soon(browser, 2, "the window in front");

    // Another window comes in front of it.
    open_window(browser, "module:storage");
    browser.wait_for(
        "the other window in front",
        "document.querySelectorAll('#wins>*').length === 2 && !document.querySelector('#wins .waits')",
    );
    asked_again_soon(browser, 2, "the window behind another");

    // The new reading is there: it is asked for at the pace of any window.
    browser.eval("motion.aged = 0");
    asked_again_soon(browser, 1, "the new reading");
    let then = browser.eval(ASKS);
    browser.eval("new Promise(done => setTimeout(done, 7000))");
    assert_eq!(browser.eval(ASKS), then, "it is asked for no more");
    browser.nothing_went_wrong("a screen from an earlier reading");
}
