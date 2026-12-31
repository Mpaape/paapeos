"""What a person does with the Android client, by touch and keyboard (phone.sh).

Touches and letters go in with `adb shell input`, as from a hand, and nothing
under the keyboard or under a bar is touched: a step that needs it fails. Where
to touch is read from the screen, of a package that nobody changed for it. The
launcher, the settings and the system's dialogs are read from the accessibility
tree (_Eyes.java). Web pages, the client's and the browser's, are not: that tree
has a page late, at times without its fields, and at times never. They answer
themselves what they show and where (_page.js), by the tools that the browser, and
the web view of a system image, open to whoever holds the telephone's `adb`.

`walk` takes the steps below in their order. `log FILE` prints of a logcat what
the client said, and what the system said of it. `between PORT SERVER DIRECTORY`
stands before the server for its version and the pictures of its shell: while
DIRECTORY has a file `newer`, the server hands out a newer client than any, and
while it has one `far`, the pictures take as long as on a slow network.
"""

import base64
import hashlib
import hmac
import json
import os
import re
import select
import shlex
import subprocess
import sys
import time
import tomllib
import urllib.request
from http.client import HTTPException
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.error import HTTPError

import websocket

PACKAGE = "org.paapeos.android"
LAUNCHER = "com.google.android.apps.nexuslauncher"
BROWSER = "com.android.chrome"
# Seconds that a picture takes on a slow network, and the version that no
# client has (`between`).
FAR, NEWER = 16, "99.0.0"
# Seconds without what is looked for, until it is looked for by a reader that is
# connected anew: to one that was there before, a browser may tell only a part of
# a page that came since.
ANEW = 8


class Failed(Exception):
    """A step did not come to what a person expects."""


class Gone(Exception):
    """There is no telephone any more: the emulator ended, which is no answer of the client's."""


# ------------------------------------------------------------- the telephone


def adb(*args, binary=False, timeout=60):
    done = subprocess.run(["adb", *args], capture_output=True, timeout=timeout)
    # Said by adb itself, and not by what it ran. It once passed for the
    # number of a process: "the client to end" then waited for a telephone
    # that had ended.
    if done.returncode and re.search(rb"^(adb|error): (no devices|device .*(not found|offline))", done.stderr, re.M):
        raise Gone(done.stderr.decode(errors="replace").strip())
    return done.stdout if binary else (done.stdout + done.stderr).decode(errors="replace")


def shell(command, timeout=60):
    return adb("shell", command, timeout=timeout).replace("\r", "")


class Node:
    """Something on the screen."""

    def __init__(self, told):
        self.text, self.name = told["text"], told["name"]
        self.kind = told["kind"].rsplit(".", 1)[-1]
        self.id, self.package, self.password = told["id"], told["package"], told["password"]
        self.cut = told.get("cut", False)
        self.left, self.top, self.right, self.bottom = told["box"]

    def says(self, text):
        """In any case: the system writes some of its buttons in capitals."""
        return text.casefold() in (self.text.casefold(), self.name.casefold())

    def __str__(self):
        return f"{self.kind} [{self.left},{self.top}][{self.right},{self.bottom}] {self.text or self.name!r}"


class Eyes:
    """The reader that stays on the telephone (_Eyes.java): a line for a look, a line for what is seen."""

    COMMAND = "CLASSPATH=/system/framework/uiautomator.jar:/data/local/tmp/eyes.jar exec app_process /data/local/tmp Eyes"

    def __init__(self):
        self.reader = None

    def close(self):
        """The next look is by a reader that is connected anew."""
        if self.reader:
            self.reader.kill()
            self.reader.wait()
        self.reader = None

    def look(self):
        """The package in front, and what is in sight. Nothing, when the reader has to be started again."""
        if self.reader is None or self.reader.poll() is not None:
            self.reader = subprocess.Popen(
                ["adb", "shell", "-T", self.COMMAND], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL
            )
        try:
            self.reader.stdin.write(b"\n")
            self.reader.stdin.flush()
            while select.select([self.reader.stdout], [], [], 30)[0]:
                line = self.reader.stdout.readline()
                if not line:
                    break
                if line.startswith(b"{"):
                    seen = json.loads(line)
                    return seen["front"], [Node(node) for node in seen["nodes"]]
        except (BrokenPipeError, json.JSONDecodeError):
            pass
        self.close()
        # An empty screen, or no telephone: `adb` tells which.
        shell("true")
        return "", []


class Page:
    """The client's own page, asked what it shows (_page.js)."""

    ASKED = (Path(__file__).parent / "_page.js").read_text()

    def __init__(self):
        self.tools = None

    def socket(self):
        return f"webview_devtools_remote_{shell(f'pidof {PACKAGE}').split()[0]}"

    def corner(self, page):
        """Where the page begins on the screen."""
        at = json.loads(page["description"])
        return at["screenX"], at["screenY"]

    def is_it(self, page):
        return page["type"] == "page"

    def look(self):
        """What is in sight. Nothing, while the client starts or one page gives way to another."""
        try:
            return self.ask()
        except (OSError, ValueError, LookupError, HTTPException, websocket.WebSocketException):
            self.tools = None
            return []

    def ask(self):
        if not self.tools:
            name = self.socket()
            adb("forward", "--remove-all")
            self.tools = int(adb("forward", "tcp:0", f"localabstract:{name}"))
        with urllib.request.urlopen(f"http://127.0.0.1:{self.tools}/json/list", timeout=5) as answer:
            page = [page for page in json.load(answer) if self.is_it(page)][0]
        x, y = self.corner(page)
        link = websocket.create_connection(page["webSocketDebuggerUrl"], timeout=5, suppress_origin=True)
        try:
            asked = {"expression": self.ASKED, "returnByValue": True}
            link.send(json.dumps({"id": 1, "method": "Runtime.evaluate", "params": asked}))
            answer = json.loads(link.recv())["result"]
        finally:
            link.close()
        if "exceptionDetails" in answer:
            raise Failed(f"_page.js: {answer['exceptionDetails']}")
        told = json.loads(answer["result"]["value"])
        for node in told:
            left, top, right, bottom = node["box"]
            node["box"] = left + x, top + y, right + x, bottom + y
        return [Node(node) for node in told]


class BrowserPage(Page):
    """The page at `address` in the browser, which stands under the browser's own bar."""

    def __init__(self, address):
        super().__init__()
        self.address = address

    def socket(self):
        return "chrome_devtools_remote"

    def corner(self, page):
        buttons = [node for node in EYES.look()[1] if node.package == BROWSER and node.kind == "ImageButton"]
        return 0, min(buttons, key=lambda node: node.top).bottom

    def is_it(self, page):
        return page["type"] == "page" and page["url"].split("://")[-1].startswith(self.address)


EYES = Eyes()
PAGE = Page()


def look():
    """What is on the screen now; empty while one page gives way to another."""
    nodes = EYES.look()[1]
    if any(node.package == PACKAGE for node in nodes):
        nodes = [node for node in nodes if node.package != PACKAGE] + PAGE.look()
    return nodes


def front():
    """The package that the person has before them."""
    return EYES.look()[0]


def edges():
    """Where the screen of an application begins and ends, under the upper bar and over the keyboard or the lower bar."""
    top, bottom = 0, 1 << 30
    for kind, y0, y1 in re.findall(
        r"InsetsSource id=\S+ type=(statusBars|navigationBars|ime) frame=\[-?\d+,(-?\d+)\]\[-?\d+,(-?\d+)\].* visible=true",
        shell("dumpsys window displays"),
    ):
        if kind == "statusBars":
            top = max(top, int(y1))
        elif int(y1) > int(y0):
            bottom = min(bottom, int(y0))
    return top, bottom


def keyboard():
    return "mInputShown=true" in shell("dumpsys input_method")


def until(what, test, seconds=60, every=0.3):
    """The first answer of `test` that is something, or a failure that says what the screen held."""
    ends = time.monotonic() + seconds
    anew = time.monotonic() + ANEW
    while True:
        answer = test()
        if answer:
            return answer
        if time.monotonic() > ends:
            raise Failed(f"{what}: not within {seconds} seconds")
        if time.monotonic() > anew:
            EYES.close()
            anew = time.monotonic() + ANEW
        time.sleep(every)


def find(nodes, *texts, kind=None):
    for node in nodes:
        if (kind is None or node.kind == kind) and any(node.says(text) for text in texts):
            return node
    return None


def see(*texts, kind=None, seconds=60):
    """Waits for one of `texts`, and gives it."""
    return until(f"to see {' or '.join(texts)}", lambda: find(look(), *texts, kind=kind), seconds)


def still(test):
    """What `test` finds, once it stands where it stood a moment ago."""
    last = None

    def again():
        nonlocal last
        now, before = test(), last
        last = now
        return now if now and before and (now.left, now.top) == (before.left, before.top) else None

    return again


def tap(node, covered=False):
    """Touches the middle of `node`, which must be clear of the bars and of the keyboard."""
    if not covered:
        inside(node)
    shell(f"input tap {(node.left + node.right) // 2} {(node.top + node.bottom) // 2}")


def inside(*nodes):
    top, bottom = edges()
    for node in nodes:
        if node.cut or node.top < top or node.bottom > bottom or min(node.bottom - node.top, node.right - node.left) < 8:
            raise Failed(f"{node} is not whole between the bars and the keyboard ({top} to {bottom})")


def named(nodes, identifier):
    """The one an application of the system names so."""
    return next((node for node in nodes if node.id.rsplit("/", 1)[-1] == identifier), None)


def fields(nodes):
    return [node for node in nodes if node.kind == "EditText"]


def write(text):
    shell(f"input text {shlex.quote(text)}")


def fill(find_field, text):
    """Touches a field, waits for the keyboard and types, a few letters at a time. The field stays in sight.

    Letters that come faster than a hand sends them are lost at times, on Android 16 above all: what
    stands in the field is read after each piece, and a piece that is not whole is typed again.
    """

    def stands():
        return settled(lambda: (now := find_field()) and now.text)

    def erase(letters):
        shell("; ".join(["input keyevent KEYCODE_MOVE_END"] + ["input keyevent KEYCODE_DEL"] * letters))

    tap(until("the field", still(find_field)))
    until("the keyboard", keyboard, 40)
    until("the field over the keyboard", still(lambda: seen(find_field())), 40)
    if before := stands():
        erase(len(before))
    done = 0
    ends = time.monotonic() + 90
    while done < len(text):
        if time.monotonic() > ends:
            raise Failed(f"{done} letters of {len(text)} are in the field after a minute and a half")
        wanted = text[: done + 8]
        write(wanted[done:])
        now = stands()
        # A password is told as so many dots.
        if now in (wanted, "•" * len(wanted)):
            done = len(wanted)
        elif now[:done] in (text[:done], "•" * done):
            erase(len(now) - done)
        else:
            erase(len(now))
            done = 0
    return find_field()


def settled(test):
    """What `test` gives once it no longer changes."""
    last = test()
    same = time.monotonic()
    while time.monotonic() - same < 1:
        now = test()
        if now != last:
            last, same = now, time.monotonic()
        time.sleep(0.2)
    return last or ""


def seen(node):
    """`node` when it is whole in sight, or nothing."""
    try:
        if node:
            inside(node)
            return node
    except Failed:
        pass
    return None


def key(name):
    shell(f"input keyevent {name}")


def upright():
    return "mCurrentRotation=ROTATION_0" in shell("dumpsys window displays")


def screen():
    """How wide and how tall the screen is now, as it is held."""
    width, height = map(int, re.findall(r"(\d+)x(\d+)", shell("wm size"))[-1])
    return (width, height) if upright() else (height, width)


def swipe(x0, y0, x1, y1, milliseconds):
    """A flick, between two places told as parts of the screen."""
    width, height = screen()
    shell(f"input swipe {x0 * width:.0f} {y0 * height:.0f} {x1 * width:.0f} {y1 * height:.0f} {milliseconds}")


def drag(x0, y0, x1, y1, steps=8):
    """A finger that goes and is lifted, between two places told as parts of the screen.

    Each step is sent by itself: the launcher misses most of what `swipe` sends.
    """
    width, height = screen()
    x0, y0, x1, y1 = round(x0 * width), round(y0 * height), round(x1 * width), round(y1 * height)
    along = [(x0 + (x1 - x0) * n // steps, y0 + (y1 - y0) * n // steps) for n in range(steps + 1)]
    moves = [("DOWN", along[0]), *(("MOVE", point) for point in along[1:]), ("UP", along[-1])]
    shell("; ".join(f"input motionevent {kind} {x} {y}" for kind, (x, y) in moves))


# ----------------------------------------------------- the authenticator app


class Authenticator:
    """The application that a person adds the key to: six digits, new every thirty seconds (RFC 6238)."""

    def __init__(self, key):
        self.key = base64.b32decode(key)
        self.used = 0

    def at(self, step):
        digest = hmac.new(self.key, step.to_bytes(8, "big"), hashlib.sha1).digest()
        start = digest[-1] & 15
        return f"{(int.from_bytes(digest[start : start + 4], 'big') & 0x7FFFFFFF) % 1_000_000:06}"

    def shows(self):
        """A code that was not used yet, with most of its time ahead: each is good once."""
        while (step := int(time.time()) // 30) <= self.used or time.time() % 30 > 10:
            time.sleep(0.5)
        self.used = step
        return self.at(step)

    def another(self):
        """Six digits that it shows at no time near this one."""
        now = int(time.time()) // 30
        near = {self.at(step) for step in range(now - 5, now + 20)}
        return next(code for code in ("482913", "482914", "482915") if code not in near)


# ------------------------------------------------------- the client, by hand


class Walk:
    def __init__(self):
        self.out = Path(os.environ["PHONE_OUT"])
        self.server = os.environ["PHONE_SERVER"]
        self.packages = Path(os.environ["PHONE_PACKAGES"])
        self.far, self.newer = (Path(os.environ["PHONE_SECRETS"]) / name for name in ("far", "newer"))
        self.version, self.before = os.environ["PHONE_VERSION"], os.environ["PHONE_BEFORE"]
        with open(os.environ["PHONE_TEXTS"], "rb") as texts:
            self.texts = tomllib.load(texts)
        self.began = time.monotonic()
        self.pictures = 0
        # Of Ana, once she turned the two steps on.
        self.authenticator, self.recovery = None, []

    def t(self, key):
        return self.texts[key]

    def secret(self, person):
        return (Path(os.environ["PHONE_SECRETS"]) / person).read_text().strip()

    def picture(self, name):
        self.pictures += 1
        path = self.out / f"{self.pictures:02}-{name}.png"
        # A runner draws late: the page is there before its picture is.
        last = None
        for _ in range(5):
            shot = adb("exec-out", "screencap", "-p", binary=True)
            if shot == last:
                break
            last = shot
            time.sleep(0.7)
        path.write_bytes(shot)

    def tell(self, text):
        print(f"   {text}", flush=True)

    # What is on the screen.

    def all_applications(self):
        """The button of the home that opens their list, when it can be touched."""
        return seen(find(look(), self.t("shell.all_apps"), kind="Button"))

    def list_open(self, nodes=None):
        """The field that the list of applications is searched with: the home has only a button."""
        return find(look() if nodes is None else nodes, self.t("shell.search_placeholder"), kind="EditText")

    def home(self, seconds=90):
        """The home, and that nothing of its bar is under the system's."""
        began = time.monotonic()
        until("the home", self.all_applications, seconds)
        took = time.monotonic() - began
        if took > 0.5:
            # It has just come: a runner, which draws without a graphics card,
            # takes seconds more to show it.
            time.sleep(2)
        inside(*(node for node in look() if node.id in ("b-health", "b-bell", "clock")))
        return took

    def address(self):
        """The field and the button of the page that asks for the server."""
        nodes = look()
        button = find(nodes, self.t("client.continue"), kind="Button")
        return (fields(nodes)[0], button) if button and fields(nodes) else None

    def sign_in(self):
        """The fields and the button of the page that asks who comes."""
        nodes = look()
        button = find(nodes, self.t("auth.title"), kind="Button")
        found = fields(nodes)
        return (*found, button) if button and len(found) == 2 else None

    def code_page(self):
        """The field and the button of the page that asks for a code after the password."""
        nodes = look()
        button = find(nodes, self.t("auth.title"), kind="Button")
        found = fields(nodes)
        return (*found, button) if button and len(found) == 1 and find(nodes, self.t("second.title")) else None

    def offer(self):
        """What is asked once after signing in: whether the two steps are turned on. Its two answers."""
        nodes = look()
        answers = [find(nodes, self.t(key), kind="Button") for key in ("second.offer.now", "second.offer.later")]
        return answers if all(answers) else None

    # What the hand does.

    def home_after_the_offer(self, name):
        """The first sign-in of a person: they are asked once about the two steps, and leave them for later."""
        inside(*until("the offer of the two steps", self.offer, 90))
        self.picture(name)
        tap(until("the offer to stand still", still(lambda: (page := self.offer()) and page[1]), 20))
        return self.home()

    def type_code(self, field, code):
        """Types a code of the authenticator. The page sends it by itself at the last digit."""
        fill(field, code[:-1])
        write(code[-1])

    def sign_in_with_a_code(self):
        self.type_code(lambda: (page := self.code_page()) and page[0], self.authenticator.shows())

    def open_slowly(self):
        """Opened, with its window made only after the server answered.

        A telephone takes some tenths of a second to make a web view, and a server near it less to
        answer. Here the thread that makes it is kept on a processor that others hold meanwhile.
        """
        self.put_away()
        shell(f"""
            for n in 1 2 3; do taskset 1 nice -n -20 sh -c 'while :; do :; done' & done
            am start -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n {PACKAGE}/.WryActivity > /dev/null
            until pid=$(pidof {PACKAGE}); do :; done
            until grep -q tokio /proc/$pid/task/*/comm; do :; done
            taskset -p 1 $pid > /dev/null
            sleep 6
            taskset -p ff $pid > /dev/null
            kill $(jobs -p)
        """)

    def open_from_the_launcher(self):
        """By its icon, in the list of applications."""
        key("KEYCODE_HOME")
        until("the launcher", lambda: front() == LAUNCHER, 20)
        icon = still(self.icon)

        def opened():
            if front() == LAUNCHER and (found := icon()):
                tap(found)
                time.sleep(3)
            return front() == PACKAGE

        until("the client, by its icon among the applications", opened, 90)

    @staticmethod
    def icon():
        """On the launcher's first page once it was used, else in the list that a finger draws up."""
        found = next((n for n in look() if n.package == LAUNCHER and n.kind == "TextView" and n.says("paapeOS")), None)
        if not found:
            drag(0.5, 0.7, 0.5, 0.12)
            time.sleep(1)
        return found

    @staticmethod
    def put_away():
        """Off the recent applications, by what the launcher calls when a finger swipes a card off.

        Not by the finger: the launcher of Android 16 lets a card that `input` draws fall back.
        """
        if task := re.search(rf"taskId=(\d+): {re.escape(PACKAGE)}/", shell("am stack list")):
            shell(f"am stack remove {task.group(1)}")
        until("the client to end", lambda: not shell(f"pidof {PACKAGE}").strip(), 20)

    def browse(self, scheme, path, wanted):
        """A page of the server's in the browser, until it shows `wanted`. One never opened before asks first."""
        shell(f"am start -a android.intent.action.VIEW -d {scheme}{self.server}{path} {BROWSER}")
        page = BrowserPage(self.server + path)

        def shown():
            nodes = look()
            asks = named(nodes, "signin_fre_dismiss_button") or named(nodes, "negative_button")
            if asks:
                tap(asks)
                time.sleep(3)
                return None
            return find(page.look(), wanted) if front() == BROWSER else None

        return until(f"the browser's page with {wanted}", shown, 120, every=1)

    def way_out(self):
        """The settings of the shell, the person's own page, Sign out of this device."""
        self.the_persons_page()
        self.reach(self.t("shell.client.sign_out"))

    def the_persons_page(self):
        """The settings of the shell, and in them what is the person's own."""
        tap(until("the list of applications", self.all_applications, 20))
        until("the list of applications to open", self.list_open, 20)
        self.reach(self.t("shell.settings"))

        def person():
            nodes = look()
            own = seen(find(nodes, "Ana", "Bo", kind="Button"))
            beside = find(nodes, self.t("shell.appearance"), kind="Button")
            if not own and beside:
                # The first of a row that goes sideways.
                height = (beside.top + beside.bottom) / 2 / screen()[1]
                drag(0.28, height, 0.83, height)
            return own

        tap(until("the person's own page in the settings", still(person), 45))

    def reach(self, *texts, seconds=45):
        """Touches what may be further down."""

        def there():
            nodes = look()
            node = seen(find(nodes, *texts))
            if not node and nodes:
                swipe(0.5, 0.73, 0.5, 0.38, 400)
                time.sleep(1)
            return node

        tap(until(f"to reach {texts[0]}", still(there), seconds))

    def leave(self):
        """Signed out, back at the question of the server."""
        self.way_out()
        see(self.t("desktop.signout.title"))
        tap(see(self.t("shell.sign_out"), kind="Button"))
        until("the question of the server", self.address)

    def back(self):
        """The gesture of going back, from the left edge."""
        drag(0.001, 0.5, 0.65, 0.5, steps=5)
        time.sleep(1)

    def type_password(self, person, password, press=True):
        """The name and the password, with the button in sight at each. A password is not read back."""
        fill(lambda: (page := self.sign_in()) and page[0], person)
        until("the button over the keyboard", lambda: (page := self.sign_in()) and seen(page[2]), 20)
        fill(lambda: (page := self.sign_in()) and page[1], password)
        button = until("the button over the keyboard", lambda: (page := self.sign_in()) and seen(page[2]), 20)
        if press:
            tap(button)

    def type_address(self):
        fill(lambda: (page := self.address()) and page[0], self.server)
        tap(until("the button over the keyboard", lambda: (page := self.address()) and seen(page[1]), 20))


    def sign_in_whatever_it_asks(self):
        """Into a client of another release, whose words are its own: by what it asks for.

        One that is older than what the server hands out asks, once it is in, whether to update.
        """
        asked = set()
        ends = time.monotonic() + 180
        while time.monotonic() < ends:
            nodes = look()
            if find(nodes, self.t("shell.all_apps"), kind="Button"):
                return
            into = fields(nodes)
            code = next((m.group() for n in nodes if (m := re.fullmatch(r"[A-Z0-9]{4}-[A-Z0-9]{4}", n.text))), None)
            if len(into) == 1 and "address" not in asked:
                asked.add("address")
                tap(into[0], covered=True)
                until("the keyboard", keyboard, 20)
                write(self.server)
                key("KEYCODE_ENTER")
            elif len(into) == 2 and "password" not in asked:
                asked.add("password")
                self.type_password("ana", self.secret("ana"))
            elif len(into) == 1 and "password" in asked and "digits" not in asked:
                if find(nodes, self.t("second.title")):
                    asked.add("digits")
                    self.sign_in_with_a_code()
            elif later := find(nodes, self.t("android.update.later"), kind="Button"):
                tap(later)
            elif code and "code" not in asked:
                asked.add("code")
                self.approve(code)
            time.sleep(1)
        raise Failed(f"{self.before} did not sign in")

    @staticmethod
    def approve(code):
        """On the server itself."""
        done = subprocess.run(
            [os.environ["PHONE_PAAPED"], "approve", code, "--user", "ana"], capture_output=True, text=True, timeout=60
        )
        if done.returncode:
            raise Failed(f"paaped approve: {done.stdout}{done.stderr}")


# "Search for CA certificate" ends here, in the settings of Android 15 to 17.
SETTINGS_TO_AN_AUTHORITY = (
    ("Mais segurança e privacidade", "Mais configurações de segurança e privacidade"),
    ("Criptografia e credenciais",),
    ("Instalar um certificado",),
    ("Certificado de CA", "Certificado CA"),
)
STEPS = []


def step(name):
    def keep(run):
        STEPS.append((name, run))
        return run

    return keep


@step("first start")
def first_start(w):
    said = adb("install", str(w.packages / "this.apk"), timeout=180)
    if "Success" not in said:
        raise Failed(f"Android did not install the package: {said.strip()}")
    w.open_from_the_launcher()
    field, button = until("the question of the server", w.address)
    inside(field, button, find(look(), w.t("programs.certificate")))
    w.picture("first-start")
    # As a person can ask in the settings. A runner draws without a graphics
    # card: with the rain on, the telephone is never idle, and is not read.
    for scale in ("window_animation_scale", "transition_animation_scale", "animator_duration_scale"):
        shell(f"settings put global {scale} 0")


@step("the address, with a certificate this telephone does not know")
def unknown_certificate(w):
    fill(lambda: (page := w.address()) and page[0], w.server)
    w.picture("address-typed")
    tap(until("the button over the keyboard", lambda: (page := w.address()) and seen(page[1]), 20))
    inside(see(w.t("android.untrusted.title")))
    w.picture("certificate-unknown")


@step("the server's authority, by the steps of the guide")
def authority(w):
    """docs/how-to/install-android-client.md, "A server with an authority of your own"."""
    download = w.browse("http://", "/", w.t("trust.download_certificate"))
    w.picture("certificate-page")
    tap(download)

    def kept():
        # Of a file that came over http the browser asks whether to keep it.
        if keep := find(look(), "Manter", kind="Button"):
            tap(keep)
            time.sleep(3)
        return "paapeos-ca.crt" in shell("ls /sdcard/Download")

    until("the certificate among the downloads", kept, 60)

    # Where the search of the settings leads: that of a telephone started a
    # minute ago finds nothing yet.
    shell("am start -a android.settings.SECURITY_SETTINGS")
    for name in SETTINGS_TO_AN_AUTHORITY:
        w.reach(*name)
    see(w.t("trust.android.private_yes"))
    w.picture("certificate-warning")
    w.reach(w.t("trust.android.private_yes"))
    tap(see("paapeos-ca.crt"))
    until("the authority on the telephone", lambda: shell("ls /data/misc/user/0/cacerts-added").strip().endswith(".0"), 30)

    # "Go back to the app and press Try again. It needs no restart."
    w.open_from_the_launcher()
    w.reach(w.t("desktop.problem.retry"))
    until("the name and the password", w.sign_in)
    w.picture("sign-in")


@step("a wrong password")
def wrong_password(w):
    w.type_password("ana", "not-this-one", press=False)
    w.picture("password-typed")
    tap(w.sign_in()[2])
    see(w.t("auth.wrong_password"))
    until("the name kept", lambda: (page := w.sign_in()) and page[0].text == "ana", 20)
    w.picture("password-wrong")


@step("the right password")
def right_password(w):
    fill(lambda: (page := w.sign_in()) and page[1], w.secret("ana"))
    tap(until("the button over the keyboard", lambda: (page := w.sign_in()) and seen(page[2]), 20))
    w.tell(f"the home after {w.home_after_the_offer('two-steps-offered'):.0f} s")
    w.picture("home")


@step("closed, and opened again")
def opened_again(w):
    w.put_away()
    w.open_from_the_launcher()
    w.tell(f"the home after {w.home():.0f} s, nobody asked for anything")
    w.picture("opened-again")


@step("opened, with a server that answers before the window is there")
def answered_first(w):
    """What comes to the screen is the home, and not the page that waits for it."""
    w.open_slowly()
    w.tell(f"the home after {w.home(30):.0f} s")


@step("the gesture of going back")
def going_back(w):
    # From a list of the shell's to the home behind it.
    tap(w.all_applications())
    until("the list of applications to open", w.list_open, 20)
    w.back()
    until("the list to close", lambda: (nodes := look()) and not w.list_open(nodes), 20)
    w.home(20)
    # From the home there is nothing to go back to: the application is left.
    w.back()
    until("the launcher", lambda: front() == LAUNCHER, 20)
    w.open_from_the_launcher()
    w.tell(f"left from the home, and there again after {w.home(20):.0f} s")
    # From a page of the client's, to the shell behind it.
    w.way_out()
    see(w.t("desktop.signout.title"))
    w.picture("sign-out-asked")
    w.back()
    w.home(30)
    w.back()
    until("the launcher", lambda: front() == LAUNCHER, 20)
    w.open_from_the_launcher()
    w.home(20)


@step("a list opened while the home is still arriving")
def early(w):
    """Its picture is the last to come. Back undoes what was opened before it, and leaves nothing else."""
    w.far.touch()
    w.put_away()
    w.open_from_the_launcher()

    def opened():
        # The first touches may come before the page takes any.
        if w.list_open():
            return True
        if button := w.all_applications():
            tap(button)
            time.sleep(1)
        return False

    until("the list of applications to open", opened, 60)
    time.sleep(FAR)
    w.back()
    until("the list to close", lambda: (nodes := look()) and not w.list_open(nodes), 20)
    if front() != PACKAGE:
        raise Failed("Back left the application, and not the list alone")
    w.home(20)
    w.far.unlink()


@step("the gesture of the home")
def going_home(w):
    swipe(0.5, 0.999, 0.5, 0.47, 120)
    until("the launcher", lambda: front() == LAUNCHER, 20)
    w.open_from_the_launcher()
    w.home(20)


@step("turned on its side")
def turned(w):
    shell("settings put system accelerometer_rotation 0; settings put system user_rotation 1")
    until("the telephone on its side", lambda: not upright(), 20)
    w.home(20)
    w.picture("on-its-side")
    shell("settings put system user_rotation 0")
    until("the telephone upright", upright, 20)
    w.home(20)


@step("the dark theme and the light one")
def themes(w):
    for theme, answer in (("dark", "yes"), ("light", "no")):
        shell(f"cmd uimode night {answer}")
        time.sleep(3)
        w.home(20)
        w.picture(f"theme-{theme}")


@step("without a network, and with it again")
def network(w):
    shell("cmd connectivity airplane-mode enable")
    w.put_away()
    w.open_from_the_launcher()
    see(w.t("failure.unreachable.title"))
    w.picture("no-network")
    shell("cmd connectivity airplane-mode disable")
    w.tell(f"the home {w.home():.0f} s after the network came back, nobody pressed anything")
    # With the shell open: it says so, and goes on by itself.
    said = w.t("shell.no_data_since").split("{")[0]
    shell("cmd connectivity airplane-mode enable")
    until("the shell to say so", lambda: next((n for n in look() if n.text.startswith(said)), None), 90)
    w.picture("no-network-in-the-shell")
    shell("cmd connectivity airplane-mode disable")
    until("the shell to go on", lambda: (nodes := look()) and not any(n.text.startswith(said) for n in nodes), 90)
    w.home(20)


@step("the two steps, turned on from the settings")
def two_steps(w):
    """Ana has no authenticator app on this telephone: she reads the key, and types it in another device's."""
    w.the_persons_page()
    w.reach(w.t("second.title"))

    def the_kind_of_application():
        """Nothing on this telephone takes the key: the client asks Android before anybody presses, and the page says so."""
        nodes = look()
        if says := find(nodes, w.t("second.none.lead")):
            return says
        if begins := find(nodes, w.t("second.offer.now"), kind="Button"):
            tap(begins)
            time.sleep(2)
        elif find(nodes, w.t("second.password.lead")) and fields(nodes):
            # Typed too long ago to count here.
            fill(lambda: next(iter(fields(look())), None), w.secret("ana"))
            tap(until("the button over the keyboard", lambda: seen(find(look(), w.t("device.continue"), kind="Button")), 20))
            time.sleep(2)
        return None

    until("the page that says which kind of application is needed", the_kind_of_application, 90)
    w.picture("two-steps-no-application")
    w.reach(w.t("second.app.elsewhere"))

    def key_of_the_page():
        told = [n for n in look() if re.fullmatch("[A-Z2-7]{4}", n.text)]
        told = "".join(n.text for n in sorted(told, key=lambda n: (n.top, n.left)))
        return told if len(told) == 32 else None

    w.authenticator = Authenticator(until("the key", key_of_the_page, 30))
    w.picture("two-steps-key")

    def digits():
        """Further down than the key."""
        field = seen(next(iter(fields(look())), None))
        if not field and not keyboard():
            swipe(0.5, 0.73, 0.5, 0.47, 400)
            time.sleep(1)
        return field

    until("the field of the digits", still(digits), 45)
    w.type_code(lambda: next(iter(fields(look())), None), w.authenticator.another())
    see(w.t("second.wrong"))
    w.picture("two-steps-wrong-code")
    w.type_code(lambda: next(iter(fields(look())), None), w.authenticator.shows())
    see(w.t("second.codes.on"))
    w.recovery = until(
        "the recovery codes", lambda: [n.text for n in look() if re.fullmatch("[A-Za-z]{4}-[A-Za-z]{4}", n.text)], 20
    )
    w.picture("recovery-codes")
    w.reach(w.t("second.done"))
    w.home(30)


@step("signed out, and in again by the link of the server's page")
def signed_out(w):
    w.way_out()
    see(w.t("desktop.signout.title"))
    tap(see(w.t("shell.sign_out"), kind="Button"))
    field, _ = until("the question of the server", w.address)
    if field.text != w.server:
        raise Failed(f"the address is not kept: {field.text!r}")
    w.picture("signed-out")

    opens = w.browse("https://", "/get/android", w.t("install.open_app"))
    w.picture("link-on-the-page")
    tap(opens)
    until("the client", lambda: front() == PACKAGE, 30)
    # A page may hold such a link, so the person goes on by their own hand.
    _, button = until("the address the link brought", w.address)
    w.picture("link-opened")
    tap(button)
    until("the name and the password", w.sign_in)
    w.type_password("bo", w.secret("bo"))
    w.home_after_the_offer("two-steps-offered-to-a-member")
    w.picture("home-of-a-member")
    w.leave()


@step("a newer version, told before anybody signs in")
def newer(w):
    says = w.t("android.newer").replace("{version}", NEWER)

    def offered(page):
        """The line above the form, and nothing of the form in its way."""
        line = until(says, lambda: next((n for n in look() if n.kind == "Button" and n.text.startswith(says)), None), 20)
        inside(line, *page)
        if line.bottom > page[0].top:
            raise Failed(f"{line} is not above {page[0]}")
        return line

    w.newer.touch()
    tap(until("the question of the server", w.address)[1])
    offered(until("the name and the password", w.sign_in))
    w.picture("newer-version")
    tap(see(w.t("client.other_server"), kind="Button"))
    tap(offered(until("the question of the server", w.address)))
    # There the server hands out the package of its own release, which before
    # that release is nowhere yet.
    until("the browser", lambda: front() == BROWSER, 60)
    w.newer.unlink()
    w.put_away()
    w.open_from_the_launcher()
    tap(until("the name and the password", w.sign_in) and see(w.t("client.other_server"), kind="Button"))


@step("with another device, and another application in front meanwhile")
def another_device(w):
    until("the question of the server", w.address)
    w.type_address()
    until("the name and the password", w.sign_in)
    fill(lambda: (page := w.sign_in()) and page[0], "ana")
    key("KEYCODE_BACK")
    until("the keyboard to go", lambda: not keyboard(), 20)
    tap(see(w.t("auth.with_device")))
    told = re.compile(re.escape(w.t("wait.tell")).replace(re.escape("{code}"), r"([\d ]+)"))
    code = until("the code", lambda: next((m.group(1) for n in look() if (m := told.fullmatch(n.text))), None))
    w.picture("code")
    shell("am start -a android.settings.SETTINGS")
    until("another application", lambda: front() != PACKAGE, 20)
    time.sleep(15)
    w.approve(code)
    time.sleep(15)
    w.open_from_the_launcher()
    took = w.home(30)
    w.tell(f"in {took:.0f} s after coming back, approved a quarter of a minute before")
    if took > 15:
        raise Failed(f"{took:.0f} s from coming back to the home")
    w.picture("let-in-by-another-device")
    w.leave()


@step("a password and a code, and a password and a recovery code")
def with_a_code(w):
    def asked():
        """Up to the page of the code."""
        tap(until("the question of the server", w.address)[1])
        until("the name and the password", w.sign_in)
        w.type_password("ana", w.secret("ana"))
        until("the page of the code", w.code_page)

    asked()
    inside(*w.code_page())
    w.picture("code-asked")
    w.type_code(lambda: (page := w.code_page()) and page[0], w.authenticator.another())
    see(w.t("second.wrong"))
    w.picture("code-wrong")
    w.sign_in_with_a_code()
    w.tell(f"the home after {w.home():.0f} s, and no second offer")
    w.leave()

    asked()
    w.reach(w.t("second.use_recovery"))
    see(w.t("second.recovery_code"))
    fill(lambda: (page := w.code_page()) and page[0], w.recovery.pop())
    w.picture("recovery-code-typed")
    tap(until("the button over the keyboard", lambda: (page := w.code_page()) and seen(page[1]), 20))
    w.home()
    w.leave()


@step("the keyboard on the smallest screen")
def smallest(w):
    shell("wm size 720x1280; wm density 320")
    time.sleep(4)
    w.put_away()
    w.open_from_the_launcher()
    # It knows its server, and asks who comes.
    tap(until("the name and the password", w.sign_in) and see(w.t("client.other_server"), kind="Button"))
    until("the question of the server", w.address)
    fill(lambda: (page := w.address()) and page[0], w.server)
    page = until("the field and the button", lambda: (page := w.address()) and all(map(seen, page)) and page, 20)
    w.picture("smallest-address")
    tap(page[1])
    until("the name and the password", w.sign_in)
    w.type_password("ana", "not-this-one", press=False)
    w.picture("smallest-password")
    tap(w.sign_in()[2])
    see(w.t("auth.wrong_password"))
    key("KEYCODE_BACK") if keyboard() else None
    inside(*until("the whole page", w.sign_in, 20), find(look(), w.t("auth.with_device")), find(look(), w.t("client.other_server")))
    w.picture("smallest-wrong")
    fill(lambda: (page := w.sign_in()) and page[1], w.secret("ana"))
    until("what is wrong, the field and the button", lambda: (page := w.sign_in()) and all(map(seen, page[1:])), 20)
    w.picture("smallest-wrong-keyboard")
    tap(w.sign_in()[2])
    until("the page of the code", w.code_page)
    fill(lambda: (page := w.code_page()) and page[0], "1")
    w.picture("smallest-code-keyboard")
    w.sign_in_with_a_code()
    w.home()
    w.picture("smallest-home")
    shell("wm size reset; wm density reset")


@step("installed over the release before it")
def updated(w):
    print(adb("uninstall", PACKAGE).strip())
    said = adb("install", str(w.packages / "before.apk"), timeout=180)
    if "Success" not in said:
        raise Failed(f"Android did not install {w.before}: {said.strip()}")
    w.open_from_the_launcher()
    w.sign_in_whatever_it_asks()
    w.picture("release-before")
    said = adb("install", "-r", str(w.packages / "this.apk"), timeout=180)
    if "Success" not in said:
        raise Failed(f"Android did not put {w.version} over {w.before}: {said.strip()}")
    has = re.search(r"versionName=(\S+)", shell(f"dumpsys package {PACKAGE}")).group(1)
    if has != w.version:
        raise Failed(f"the telephone has {has}, not {w.version}")
    w.open_from_the_launcher()
    w.tell(f"{w.version} over {w.before}: the home after {w.home():.0f} s, nobody asked for anything")
    w.picture("updated")


# ----------------------------------------------------------------- the runs


def walk():
    w = Walk()
    for number, (name, run) in enumerate(STEPS, 1):
        began = time.monotonic()
        print(f"-- {number} of {len(STEPS)}: {name}", flush=True)
        try:
            try:
                run(w)
            except (Failed, subprocess.TimeoutExpired) as error:
                w.picture("FAILED")
                screen = "\n".join(f"      {node}" for node in look() if node.text or node.name or node.kind == "EditText")
                print(f"   in front: {front()}; on the screen:\n{screen}", flush=True)
                sys.exit(f"::error::phone: step {number}, {name}: {error}")
        except Gone as error:
            print(f"::error::phone: step {number}, {name}: the emulator itself ended, not the client: {error}", flush=True)
            sys.exit(1)
        print(f"   {time.monotonic() - began:.0f} s", flush=True)


def between(port, server, directory):
    class Between(BaseHTTPRequestHandler):
        def do_GET(self):
            asked = urllib.request.Request(f"http://127.0.0.1:{server}{self.path}", headers=dict(self.headers))
            try:
                answer = urllib.request.urlopen(asked, timeout=30)
            except HTTPError as other:
                # What the reader has already, or what is not there.
                answer = other
            with answer:
                body = answer.read()
                if self.path != "/api/v1/version":
                    time.sleep(FAR if Path(directory, "far").exists() else 0)
                elif Path(directory, "newer").exists():
                    body = json.dumps(json.loads(body) | {"android": NEWER}).encode()
                self.send_response(answer.status)
                for name in ("content-type", "cache-control", "etag"):
                    if name in answer.headers:
                        self.send_header(name, answer.headers[name])
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    ThreadingHTTPServer(("127.0.0.1", int(port)), Between).serve_forever()


def log(path):
    """The lines of the client's own account, and those of the system that name it."""
    uids = set()
    lines = Path(path).read_text(errors="replace").splitlines()
    for line in lines:
        found = re.search(rf"Start proc \d+:{re.escape(PACKAGE)}/u0a(\d+)", line)
        if found:
            uids.add(str(10000 + int(found.group(1))))
    for line in lines:
        columns = line.split(maxsplit=3)
        if PACKAGE in line or (len(columns) > 2 and columns[2] in uids):
            print(line)


if __name__ == "__main__":
    {"walk": walk, "log": log, "between": between}[sys.argv[1]](*sys.argv[2:])
