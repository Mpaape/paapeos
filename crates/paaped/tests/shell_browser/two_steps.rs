//! The two-step verification of a user (ADR 90) in a real browser: offered
//! after signing in, turned on, asked after the password, turned off; and
//! turned on for an application, which opens at the end.

use super::*;

const PASSWORD: &str = "a long walk home";
const TITLE: &str = "Verificação em duas etapas";
/// The application that asks for a code.
const VAULT: &str = "https://cofre.home.example.org";

/// Writes in a field as a keyboard does, in the place of what is there.
fn write_in(browser: &mut Browser, field: &str, text: &str) {
    browser.wait_for(
        "the field",
        &format!("document.readyState === 'complete' && document.querySelector('{field}')"),
    );
    browser.eval(&format!(
        "(() => {{ const f = document.querySelector('{field}'); f.focus(); f.select(); }})()"
    ));
    browser.type_text(text);
}

/// Types the name and the password on the page of signing in.
fn types_the_password(browser: &mut Browser) {
    write_in(browser, "input[name=name]", "ana");
    write_in(browser, "#password", PASSWORD);
    browser.click("Sign in", ".acts .button.primary");
}

/// Whoever is on the page signs out and is forgotten, then types the name and
/// the password again.
fn signs_in_anew(browser: &mut Browser, base: &str) {
    clear_windows(browser);
    browser.open(&format!("{base}/sessions"));
    browser.click("forgetting", "form[action='/logout'] button[name=forget]");
    browser.wait_for("the sign-in page", "location.pathname === '/login'");
    types_the_password(browser);
}

/// The same, up to the page that asks for a code.
fn signs_in_until_the_code(browser: &mut Browser, base: &str) {
    signs_in_anew(browser, base);
    browser.wait_for(
        "the code asked",
        "location.pathname === '/login/code' && !location.search \
         && document.readyState === 'complete' && document.querySelector('#code')",
    );
    let who = browser.eval("fetch('/api/v1/whoami').then(a => a.json()).then(a => !!a.name)");
    assert_eq!(who, false, "nobody is signed in before the code");
    // The browser says that it gave up the application's icon, when a page is
    // left while it is read: this one is left as fast as it can be.
    browser
        .problems
        .retain(|problem| !(problem.contains("from the Manifest") && problem.contains("/login?")));
    browser.only_this_went_wrong("who is nobody yet", "/api/v1/whoami");
}

/// An authenticator app that took the key of the page.
struct Authenticator(totp_rs::Totp);

impl Authenticator {
    /// Takes the key that the page hands over.
    fn taking_the_key(browser: &mut Browser) -> Authenticator {
        let address = "document.querySelector('a[href^=\"otpauth:\"]').href";
        let address = browser.eval(address);
        let app = totp_rs::Totp::from_url(address.as_str().unwrap());
        Authenticator(app.expect("an authenticator's"))
    }

    /// The code that it shows `later` seconds from now.
    fn shows(&self, later: u64) -> String {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        self.0.generate(now.unwrap().as_secs() + later).to_string()
    }

    /// Six digits that are none of its codes about now.
    fn never_shows(&self) -> &'static str {
        let near = [self.shows(0), self.shows(30)];
        let wrong = ["000000", "111111", "222222"];
        wrong
            .into_iter()
            .find(|code| near.iter().all(|shown| shown != code))
            .unwrap()
    }
}

/// One size of screen, and what is looked at on every page there.
#[derive(Clone, Copy)]
struct Size {
    width: u32,
    height: u32,
    phone: bool,
}

const PHONE: Size = Size {
    width: 393,
    height: 851,
    phone: true,
};
const SHORT_PHONE: Size = Size {
    width: 360,
    height: 640,
    phone: true,
};
const COMPUTER: Size = Size {
    width: 1440,
    height: 900,
    phone: false,
};

impl Size {
    fn emulate(self, browser: &mut Browser) {
        browser.emulate(self.width, self.height, self.phone, true);
    }

    /// The page with this `title`, whole: nothing sticks out, and what is
    /// `pressed` next is in sight.
    fn looks(self, browser: &mut Browser, name: &str, title: &str, pressed: &str) {
        browser.wait_for(
            name,
            &format!(
                "document.querySelector('h1')?.textContent === '{title}' \
                 && document.readyState === 'complete' \
                 && !document.querySelector('.panel').getAnimations().length"
            ),
        );
        assert_eq!(sticking_out(browser), "", "{name} at {}", self.width);
        if self.phone {
            in_sight(browser, name, pressed, (self.width, self.height));
        }
        browser.shot(&format!("{}x{}-two-steps-{name}", self.width, self.height));
    }
}

/// What is seen of the elements that `selector` finds.
fn seen(browser: &mut Browser, selector: &str) -> serde_json::Value {
    browser.eval(&format!(
        "[...document.querySelectorAll(\"{selector}\")].filter(e => e.getClientRects().length).map(e => e.innerText.trim())"
    ))
}

/// The page of the key, on every size: the way that this device can use, a
/// telephone with no authenticator app, coming back from one that is there,
/// and a wrong code; then the right one.
fn walk_the_key(browser: &mut Browser, size: Size) -> Authenticator {
    let title = "Aplicativo de autenticação";
    browser.wait_for("the key", "document.querySelector('.digits.drawn')");
    let pressed = if size.phone {
        "a.opens"
    } else {
        ".beside form .button"
    };
    size.looks(browser, "key", title, pressed);
    assert_eq!(
        browser.eval(
            "[...document.querySelectorAll('a.opens, .beside > .on-computer')].map(e => !!e.getClientRects().length)"
        ),
        serde_json::json!([!size.phone, size.phone]),
        "the way that this device can use"
    );
    if size.phone {
        // Nothing here takes the key: the page says which kind is needed.
        browser.click("Open", "a.opens");
        browser.wait_for("no app", "document.querySelector('.sample')");
        size.looks(browser, "no-app", title, ".acts .button");
        browser
            .problems
            .retain(|problem| !(problem.contains("otpauth") || problem.contains("ERR_ABORTED")));
        browser.click("I have installed one", ".acts a.button:not([data-seen])");
        browser.wait_for("the key again", "document.querySelector('.digits.drawn')");
        browser.click("the QR code", ".last a[href*='app=elsewhere']");
        browser.wait_for("it", "document.querySelector('.well .qr svg')");
        size.looks(browser, "elsewhere", title, ".digits");
        browser.click("Back", ".last a.on-phone");
        browser.wait_for("the key again", "document.querySelector('a.opens')");
        browser.wait_for("its places", "document.querySelector('.digits.drawn')");
    }
    let app = Authenticator::taking_the_key(browser);
    if size.phone {
        // It is there, and they come back from it: the cursor waits for the
        // code, and handing the key over is no longer the first thing to do.
        browser.eval(
            "(() => { const is = hidden => { Object.defineProperty(document, 'hidden', { value: hidden, configurable: true }); \
             document.dispatchEvent(new Event('visibilitychange')); }; \
             const opens = document.querySelector('a.opens'); \
             opens.addEventListener('click', e => e.preventDefault(), { once: true }); opens.click(); is(true); is(false); })()",
        );
        let there = browser.eval(
            "[document.activeElement.id, document.querySelector('a.opens').classList.contains('primary')]",
        );
        assert_eq!(there, serde_json::json!(["code", false]));
        // What is left of the screen above the keyboard holds all of it.
        browser.emulate(size.width, size.height.max(780) - 292, true, true);
        let whole = browser.eval(
            "['h1', 'a.opens', '.digits'].map(s => document.querySelector(s).getBoundingClientRect()) \
             .every(r => r.top >= 0 && r.bottom <= innerHeight)",
        );
        assert_eq!(whole, true, "above the keyboard at {}", size.width);
        size.emulate(browser);
    }
    browser.nothing_went_wrong("the key");
    // A wrong code: the page is the same one, its field empty, the cursor in
    // it, so that a telephone keeps its keyboard.
    browser.eval("window.still = true");
    write_in(browser, "#code", app.never_shows());
    browser.wait_for("what is wrong", "document.querySelector('.digits.bad')");
    let there = browser.eval(
        "[window.still === true, document.activeElement.id, document.querySelector('#code').value]",
    );
    assert_eq!(there, serde_json::json!([true, "code", ""]));
    size.looks(browser, "code-wrong", title, ".digits");
    browser.only_this_went_wrong("a wrong code", "/second-factor");
    if size.phone {
        // Under the QR code, with the keyboard open: what is wrong is seen
        // together with the field.
        browser.click("the QR code", ".last a[href*='app=elsewhere']");
        browser.wait_for("it", "document.querySelector('.well .qr svg')");
        browser.wait_for("its places", "document.querySelector('.digits.drawn')");
        browser.emulate(size.width, size.height.max(780) - 292, true, true);
        write_in(browser, "#code", app.never_shows());
        browser.wait_for("what is wrong", "document.querySelector('.digits.bad')");
        browser.wait_for(
            &format!(
                "what is wrong and the field, both in sight at {}",
                size.width
            ),
            "['.problem', '.digits'].map(s => document.querySelector(s).getBoundingClientRect()) \
             .every(r => r.height > 0 && r.top >= 0 && r.bottom <= innerHeight)",
        );
        browser.shot(&format!("{}-two-steps-elsewhere-wrong", size.width));
        size.emulate(browser);
        browser.only_this_went_wrong("a wrong code under the QR code", "/second-factor");
    }
    // The right one, pasted as an app writes it: the sixth digit sends it.
    let code = app.shows(0);
    write_in(browser, "#code", &format!("{} {}", &code[..3], &code[3..]));
    browser.wait_for("the recovery codes", "document.querySelector('ul.kept')");
    app
}

/// The recovery codes, kept by one button; `done` is then the first one.
fn walk_the_codes(browser: &mut Browser, size: Size, done: &str) -> Vec<String> {
    size.looks(
        browser,
        "recovery-codes",
        "Códigos de recuperação",
        ".acts > .button",
    );
    let codes = seen(browser, "ul.kept li");
    let codes: Vec<String> = serde_json::from_value(codes).unwrap();
    assert_eq!(codes.len(), 10, "{codes:?}");
    let keep = if size.phone {
        "Guardar os códigos"
    } else {
        "Salvar em arquivo"
    };
    let buttons = seen(browser, ".acts > *, .last > *");
    assert_eq!(buttons, serde_json::json!([keep, done, "Copiar"]));
    // The sheet of the telephone, which has nobody to press it here.
    browser.eval(
        "Object.defineProperty(navigator, 'share', { value: what => { window.shared = what.text; return Promise.resolve(); }, configurable: true })",
    );
    browser.eval(
        "[...document.querySelectorAll('.acts .button.primary')].find(b => b.getClientRects().length).click()",
    );
    browser.wait_for("kept", "document.querySelector('.kept-now')");
    if size.phone {
        assert_eq!(browser.eval("window.shared"), codes.join("\n"));
    }
    let now = seen(browser, ".acts > .button");
    assert_eq!(now, serde_json::json!(["Guardados", done]));
    let first = seen(browser, ".acts > .button.primary");
    assert_eq!(first, serde_json::json!([done]));
    browser.nothing_went_wrong("the recovery codes");
    codes
}

/// From beginning to end, in Portuguese, on the shortest phone, on another
/// and on a computer.
#[test]
fn a_second_factor_is_offered_once_turned_on_asked_for_and_turned_off() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    let lab = Lab::start(None);
    let base = &lab.url;
    let mut browser = Browser::start(&chromium);
    browser.speak("pt-BR");
    // Remembered, as every way in but the token's asks for.
    sign_in(&mut browser, base, &lab.members[0]);
    clear_windows(&mut browser);
    browser.open(&format!("{base}/password"));
    write_in(&mut browser, "#password", PASSWORD);
    browser.click("Save", ".acts .button.primary");
    // The way in goes on with the question, once.
    let offered = "location.pathname === '/second-factor' && document.querySelector('.pair')";
    browser.wait_for("the offer", offered);
    for size in [SHORT_PHONE, PHONE, COMPUTER] {
        size.emulate(&mut browser);
        size.looks(&mut browser, "offer", TITLE, ".acts .button");
    }
    browser.nothing_went_wrong("the offer");
    browser.click("Later", ".acts button[value=later]");
    browser.wait_for("the home", "location.pathname === '/shell'");
    // Whoever has a password finds the page in the search, in the control
    // centre and in Settings, where the offer said it is. The menu is short
    // and leaves it to them.
    browser.wait_for(
        "the home",
        "document.querySelector('#shell-data') && document.querySelector('#control') \
         && document.querySelector('#settings')",
    );
    let leads = browser.eval(
        "[JSON.parse(document.querySelector('#shell-data').textContent).actions \
           .filter(a => a.id === 'second-factor').map(a => a.name).join(), \
          ...[['#control', '[data-act=\"second-factor\"]'], ['#settings', 'a[href=\"/second-factor\"]'], ['#menu', '[href=\"/second-factor\"]']] \
           .map(([id, way]) => document.querySelector(id).content.querySelector(way)?.textContent || 'none')].join(' / ')",
    );
    assert_eq!(
        leads,
        format!("{TITLE} / Ativar duas etapas / {TITLE} / none")
    );
    for size in [SHORT_PHONE, PHONE, COMPUTER] {
        size.emulate(&mut browser);
        walk(&mut browser, base, size);
    }
}

/// The tile of the control centre: what it says, and whether it is lit.
fn tile(browser: &mut Browser) -> serde_json::Value {
    home(browser);
    browser.click("the control centre", "#b-control");
    browser.wait_for(
        "it",
        "document.querySelector('.cc [data-act=second-factor]')",
    );
    browser.eval(
        "(t => [t.innerText.trim().replace(/\\s+/g, ' '), t.getAttribute('aria-pressed') === 'true'])(document.querySelector('.cc [data-act=second-factor]'))",
    )
}

fn walk(browser: &mut Browser, base: &str, size: Size) {
    // Asked once: signing in again leads home. The tile leads to the key, and
    // the password that was typed to sign in is not asked again.
    signs_in_anew(browser, base);
    browser.wait_for("the home", "location.pathname === '/shell'");
    let off = tile(browser);
    assert_eq!(off, serde_json::json!(["Ativar duas etapas", false]));
    browser.click("the tile", ".cc [data-act=second-factor]");
    let app = walk_the_key(browser, size);
    let recovery = walk_the_codes(browser, size, "Concluir");
    if size.width == SHORT_PHONE.width {
        // A browser that kept this page, for whoever goes back to it, shows
        // the codes to nobody: it asks for the page again, which says only
        // that it is on.
        browser.eval(
            "void setTimeout(() => window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true })), 0)",
        );
        browser.wait_for(
            "the page asked for again",
            "document.readyState === 'complete' && !document.querySelector('ul.kept') \
             && document.querySelector('#second-factor-form input[name=step][value=off]')",
        );
        clear_windows(browser);
        browser.open(&format!("{base}/shell"));
    } else {
        browser.click("Done", "[data-ends]");
        browser.wait_for("the home", "location.pathname === '/shell'");
    }
    let on = tile(browser);
    assert_eq!(on, serde_json::json!(["Duas etapas", true]));
    browser.nothing_went_wrong("turning it on");

    signs_in_until_the_code(browser, base);
    size.looks(browser, "code", TITLE, ".acts .button.primary");
    write_in(browser, "#code", "BCDF-GHJK");
    browser.click("Sign in", ".acts .button.primary");
    browser.wait_for("what is wrong", "document.querySelector('.problem')");
    size.looks(browser, "sign-in-wrong", TITLE, ".acts .button.primary");
    browser.only_this_went_wrong("a wrong code", "/login/code");
    // The one before was used: this is the next.
    write_in(browser, "#code", &app.shows(30));
    browser.wait_for("signed in", "!location.pathname.startsWith('/login')");
    browser.nothing_went_wrong("signing in with a code");

    signs_in_until_the_code(browser, base);
    browser.click("the recovery codes", ".acts a.button");
    browser.wait_for("their page", "location.search === '?with=recovery'");
    size.looks(browser, "recovery", TITLE, ".acts .button.primary");
    write_in(browser, "#code", &recovery[0].to_lowercase());
    browser.click("Sign in", ".acts .button.primary");
    browser.wait_for("signed in", "!location.pathname.startsWith('/login')");

    clear_windows(browser);
    browser.open(&format!("{base}/second-factor"));
    size.looks(browser, "on", TITLE, ".acts .button");
    let said = browser.eval("document.querySelector('.zone').innerText");
    let said = said.as_str().unwrap_or_default().to_owned();
    assert!(
        said.contains("Códigos de recuperação restantes: 9."),
        "{said}"
    );
    write_in(browser, "#password", PASSWORD);
    write_in(browser, "#code", &recovery[1]);
    browser.click("Turn off", "button[form='second-factor-form']");
    browser.wait_for("the devices", "location.pathname === '/sessions'");
    browser.nothing_went_wrong("turning it off");

    // What was typed to sign in with a code does not count here: the password
    // is asked in the same place, and leads to the key.
    browser.click("the way there", "a[href='/second-factor']");
    size.looks(browser, "password", TITLE, ".acts .button.primary");
    write_in(browser, "#password", PASSWORD);
    browser.click("go on", ".acts .button.primary");
    browser.wait_for("the key", "document.querySelector('.digits.drawn')");
    browser.nothing_went_wrong("the password again");
}

/// A server that an application signs its people in with (ADR 85), and Ana,
/// who has a password and no second factor.
fn with_an_application() -> WithAccounts {
    let dir = test_dir::TestDir::new("paapeos-two-steps-");
    let secret = dir.path().join("cofre");
    std::fs::write(&secret, "0123456789abcdef".repeat(3)).expect("the secret");
    let secret = toml::Value::String(secret.display().to_string());
    let server = WithAccounts::run(dir, |port, state| {
        format!(
            "[server]\nlisten = \"127.0.0.1:{port}\"\npublic_url = \"{PUBLIC}\"\nshell = true\n\
             [state]\npath = {state}\n[auth]\nmode = \"token\"\n\
             [[apps]]\nname = \"Cofre\"\nurl = \"{VAULT}\"\n\
             [people.ana]\nrole = \"operator\"\ndisplay = \"Ana\"\n\
             [access.links.cofre]\nhousehold = \"open\"\n\
             [openid_provider.clients.cofre]\nname = \"Cofre\"\nsecret_file = {secret}\n\
             redirect_uris = [\"{VAULT}/back\"]\nlink = \"cofre\"\n"
        )
    });
    let mut command = Command::new(env!("CARGO_BIN_EXE_paaped"));
    command.arg("--config").arg(server.config());
    let mut given = command
        .args(["password", "--user", "ana"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("the server's command");
    let mut input = given.stdin.take().expect("its input");
    writeln!(input, "{PASSWORD}").expect("the password");
    drop(input);
    assert!(given.wait().expect("it ends").success());
    server
}

/// The application for a telephone, whose person has just signed in: its first
/// page is the offer, with the shell behind it.
fn an_application_opens_on_the_offer(browser: &mut Browser) {
    let there = browser.eval(&format!(
        "(async () => {{ \
         const ask = {{ name: 'ana', password: '{PASSWORD}', device: 'paapeOS Android' }}; \
         const given = await fetch('/api/v1/session/password', {{ method: 'POST', credentials: 'omit', \
           headers: {{ 'content-type': 'application/json' }}, body: JSON.stringify(ask) }}); \
         const headers = {{ authorization: 'Bearer ' + (await given.json()).access_token }}; \
         const opens = async path => {{ const page = await fetch(path, {{ credentials: 'omit', headers }}); \
           const to = new URL(page.url); return to.pathname + to.search; }}; \
         return [await opens('/shell?entered=1'), await opens('/shell')]; }})()"
    ));
    assert_eq!(
        there,
        serde_json::json!(["/second-factor?why=offer&next=/shell", "/shell"])
    );
}

/// It began in another application, which asks for a code: whoever has none
/// turns it on there, and the application opens at the end with no second one.
#[test]
fn a_second_factor_turned_on_for_an_application_ends_in_it() {
    let Ok(chromium) = std::env::var("PAAPEOS_SHELL_CHROMIUM") else {
        eprintln!("skipped: PAAPEOS_SHELL_CHROMIUM is not set");
        return;
    };
    for size in [PHONE, COMPUTER] {
        let server = with_an_application();
        let base = &server.url;
        let mut browser = Browser::start(&chromium);
        browser.speak("pt-BR");
        size.emulate(&mut browser);
        browser.held = (200, "arrived");
        browser.hold(&["https://cofre.home.example.org/*"]);
        clear_windows(&mut browser);
        browser.open(&format!(
            "{base}/openid/authorize?response_type=code&client_id=cofre&redirect_uri={VAULT}/back\
             &scope=openid&state=s1&nonce=n1&code_challenge={}&code_challenge_method=S256",
            "A".repeat(43)
        ));
        browser.wait_for("the sign-in page", "location.pathname === '/login'");
        if size.phone {
            an_application_opens_on_the_offer(&mut browser);
        }
        types_the_password(&mut browser);
        browser.wait_for(
            "what it asks",
            "document.querySelector('button[value=begin]')",
        );
        size.looks(&mut browser, "asked", TITLE, ".acts .button");
        let who = seen(&mut browser, ".row span");
        assert_eq!(who, serde_json::json!(["Cofre\npede um código para abrir"]));
        browser.only_this_went_wrong("the application asks", "/openid/authorize");
        browser.click("Turn on now", "button[value=begin]");
        walk_the_key(&mut browser, size);
        walk_the_codes(&mut browser, size, "Continuar para Cofre");
        browser.click("Continue", "[data-ends]");
        browser.wait_for(
            "the application",
            "location.host === 'cofre.home.example.org' && location.pathname === '/back' \
             && new URLSearchParams(location.search).get('state') === 's1' \
             && !!new URLSearchParams(location.search).get('code')",
        );
        browser.hold(&[]);
        browser.leave();
    }
}
