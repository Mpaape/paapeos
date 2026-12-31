//! A click on a service that is stopped: it says so before anything opens.

use super::{ask, clear_windows, home, sign_in, Browser, Lab};

#[test]
fn a_stopped_service_says_so_before_it_is_opened() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    // Its programs answer inside a cluster alone, so to the server they are
    // stopped.
    let lab = Lab::with_places();
    let mut browser = Browser::start(&chromium);
    let base = &lab.url;
    sign_in(&mut browser, base, &lab.token);
    for (width, height, phone) in [(1440, 900, false), (393, 851, true)] {
        browser.emulate(width, height, phone, true);
        clear_windows(&mut browser);
        browser.open(&format!("{base}/shell"));
        home(&mut browser);
        // The page has a deadline: what was read before is what it draws.
        for list in ["services", "apps"] {
            let read = ask(&mut browser, "GET", &format!("/api/v1/{list}"), "");
            assert!(!read.is_null(), "{width}: the {list}");
        }
        clear_windows(&mut browser);
        browser.open(&format!("{base}/shell"));
        home(&mut browser);
        browser.eval("window.opened = 0; window.open = () => { window.opened += 1; }");
        browser.click("All apps", "#dock [data-sys='launcher']");
        browser.wait_for("the launcher", "document.querySelector('.lpw .tools')");
        browser.click("the folder of the tools", ".lpw .tools");
        browser.wait_for(
            "the stopped program",
            "document.querySelector('.lpw .folder a[data-name=Wiki][data-stopped]')?.offsetParent",
        );
        browser.click("the stopped program", ".lpw .folder a[data-name=Wiki]");
        browser.wait_for(
            "that it is stopped",
            "document.querySelector('.hb.stop .note')?.textContent && document.querySelector('.hb.stop a.btn')?.href.startsWith('https://wiki.homelab.example')",
        );
        assert_eq!(browser.eval("window.opened"), 0, "{width}: a tab opened");
        browser.shot(&format!("{width}-stopped"));
        browser.key("Escape", 27, 0);
        browser.wait_for("the sheet gone", "!document.querySelector('.hb.stop')");
        // Where the history says since when, the sheet does too.
        browser.eval(
            "(() => { const one = document.querySelector('#launcher').content.querySelector('a[data-name=Wiki]').cloneNode(true); \
               one.dataset.stopped = String(Math.floor(Date.now() / 1000) - 7300); window.paapeosShell.activate(one, null); })()",
        );
        browser.wait_for(
            "since when",
            "/^It stopped 2 .*ago\\.$/.test(document.querySelector('.hb.stop .note')?.textContent)",
        );
        browser.shot(&format!("{width}-stopped-since"));
        browser.nothing_went_wrong(&format!("{width}: a stopped service"));
    }
}
