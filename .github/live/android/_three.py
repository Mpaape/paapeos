"""On a scratch branch only: what Back does with a list opened early, and what comes up when the client starts asleep."""
import json, sys, time, urllib.request
import websocket
import _phone
from _phone import *

STATE = """JSON.stringify({page: location.href.slice(0, 40), ready: document.readyState, behind: history.length, step: JSON.stringify(history.state),
  painted: Math.round((performance.getEntriesByName("first-contentful-paint")[0] || {startTime: 0}).startTime),
  loaded: Math.round((performance.getEntriesByType("navigation")[0] || {loadEventEnd: 0}).loadEventEnd), now: Math.round(performance.now())})"""


def ask():
    page = PAGE
    try:
        if not page.tools:
            process = shell(f"pidof {PACKAGE}").split()[0]
            adb("forward", "--remove-all")
            page.tools = int(adb("forward", "tcp:0", f"localabstract:webview_devtools_remote_{process}"))
        with urllib.request.urlopen(f"http://127.0.0.1:{page.tools}/json/list", timeout=5) as answer:
            at = [p for p in json.load(answer) if p["type"] == "page"][0]
        link = websocket.create_connection(at["webSocketDebuggerUrl"], timeout=5, suppress_origin=True)
        try:
            link.send(json.dumps({"id": 1, "method": "Runtime.evaluate", "params": {"expression": STATE, "returnByValue": True}}))
            return json.loads(json.loads(link.recv())["result"]["result"]["value"])
        finally:
            link.close()
    except Exception:
        page.tools = None
        return None


w = Walk()


def said(text):
    print(f"## {text}", flush=True)


def probe():
    print(adb("install", str(w.packages / "this.apk"), timeout=180).strip())
    w.open_from_the_launcher()
    until("the question of the server", w.address)
    for scale in ("window_animation_scale", "transition_animation_scale", "animator_duration_scale"):
        shell(f"settings put global {scale} 0")
    w.type_address()
    until("the name and the password", w.sign_in)
    w.type_password("ana", w.secret("ana"))
    said(f"the home after {w.home():.0f} s")
    w.picture("home")

    stuck = 0
    for n in range(1, 5):
        w.open_slowly()
        try:
            w.home(20)
            said(f"the server first, {n}: the home; {ask()}")
        except Failed:
            stuck += 1
            said(f"the server first, {n}: NO HOME; {ask()}")
            w.picture(f"server-first-{n}")
    said(f"the server answered before the window was there: without the home {stuck} times of 4")

    lost = opened = 0
    w.far.touch()
    for n in range(1, 7):
        shell(f"am force-stop {PACKAGE}")
        time.sleep(1)
        shell(f"monkey -p {PACKAGE} -c android.intent.category.LAUNCHER 1")
        tap(until("the list of applications", w.all_applications, 60, every=0))
        before = ask()
        time.sleep(FAR + 4)
        if not find(look(), w.t("shell.by_function")):
            said(f"{n}: the list did not open; {before}")
            continue
        opened += 1
        after = ask()
        w.back()
        time.sleep(2)
        left = front() != PACKAGE
        lost += left
        said(f"{n}: touched at {before}; whole at {after}; back {'LEFT THE APPLICATION' if left else 'closed the list' if not find(look(), w.t('shell.by_function')) else 'DID NOTHING'}")
    w.far.unlink()
    said(f"a list opened early: back left the application {lost} times of {opened}")

    w.put_away()
    w.open_from_the_launcher()
    w.home()
    w.back()
    until("the launcher", lambda: front() == LAUNCHER, 20)
    said("back on the home leaves the application")
    w.open_from_the_launcher()
    w.home(20)
    w.way_out()
    see(w.t("desktop.signout.title"))
    w.back()
    w.home(30)
    said("back on a page of the client's over the shell returns to the shell")
    w.way_out()
    see(w.t("desktop.signout.title"))
    tap(see(w.t("shell.sign_out"), kind="Button"))
    until("the question of the server", w.address)
    w.back()
    until("the launcher", lambda: front() == LAUNCHER, 20)
    said("signed out, back leaves the application")


try:
    probe()
except Failed as error:
    w.picture("FAILED")
    print(f"in front: {front()}")
    for node in EYES.look()[1] + PAGE.look():
        if node.text or node.name or node.kind == "EditText":
            print(f"   {node.package} {node}")
    sys.exit(f"::error::{error}")
