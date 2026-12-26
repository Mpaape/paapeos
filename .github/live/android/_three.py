"""On a scratch branch only: an older client told of the newer one before anybody signs in, and updated over it."""
import sys
import _phone
from _phone import *

w = Walk()


def said(text):
    print(f"## {text}", flush=True)


def there():
    print("\n".join(f"   {node}" for node in look() if node.text or node.name or node.kind == "EditText"), flush=True)


def offered():
    """The line and its button, above the form and whole."""
    line = until("the newer version", lambda: next((n for n in look() if n.kind == "Button" and w.version in n.text), None), 60)
    inside(line)
    if not line.text.startswith(f"Versão {w.version} disponível"):
        raise Failed(f"it says {line.text!r}")
    return line


def in_browser(wanted):
    def shown():
        nodes = look()
        asks = named(nodes, "signin_fre_dismiss_button") or named(nodes, "negative_button")
        if asks:
            tap(asks)
            time.sleep(3)
            return None
        return front() == BROWSER and find(nodes, *wanted)

    return until(f"the browser with {wanted}", shown, 120, every=1)


def probe():
    print(adb("install", str(w.packages / "old.apk"), timeout=180).strip())
    said("installed: " + re.search(r"versionCode=\d+", shell(f"dumpsys package {PACKAGE}")).group() + " " + re.search(r"versionName=\S+", shell(f"dumpsys package {PACKAGE}")).group())
    w.open_from_the_launcher()
    until("the question of the server", w.address)
    if any(w.version in n.text for n in look()):
        raise Failed("a newer version before any server was given")
    for scale in ("window_animation_scale", "transition_animation_scale", "animator_duration_scale"):
        shell(f"settings put global {scale} 0")
    w.type_address()
    page = until("the name and the password", w.sign_in)
    line = offered()
    if not line.bottom <= page[0].top:
        raise Failed(f"{line} is not above {page[0]}")
    inside(*page)
    said(f"the page of signing in: {line}")
    there()
    w.picture("newer-on-the-page-of-signing-in")
    tap(see(w.t("client.other_server"), kind="Button"))
    page = until("the question of the server", w.address)
    line = offered()
    inside(*page)
    said(f"the page of the server: {line}")
    w.picture("newer-on-the-page-of-the-server")
    tap(line)
    until("the browser", lambda: front() == BROWSER, 60)
    time.sleep(8)
    in_browser([w.t("install.open_app")])
    said("Atualizar opens the server's page in the browser")
    w.picture("the-page-of-the-download")
    # Wide and narrow: nothing is cut.
    shell("wm size 720x1280; wm density 320")
    time.sleep(4)
    w.put_away()
    w.open_from_the_launcher()
    page = until("the name and the password", w.sign_in)
    line = offered()
    inside(*page)
    w.picture("newer-on-the-smallest-screen")
    fill(lambda: (page := w.sign_in()) and page[0], "ana")
    until("the button over the keyboard", lambda: (page := w.sign_in()) and seen(page[2]), 20)
    w.picture("newer-on-the-smallest-screen-with-the-keyboard")
    shell("wm size reset; wm density reset")
    time.sleep(4)
    w.put_away()
    w.open_from_the_launcher()
    until("the name and the password", w.sign_in)
    w.type_password("ana", "not-this-one")
    see(w.t("auth.wrong_password"))
    offered()
    w.picture("newer-after-a-wrong-password")
    fill(lambda: (page := w.sign_in()) and page[1], w.secret("ana"))
    tap(until("the button over the keyboard", lambda: (page := w.sign_in()) and seen(page[2]), 20))
    said(f"signed in with the older one: the home after {w.home():.0f} s")
    print(adb("install", "-r", str(w.packages / "this.apk"), timeout=180).strip())
    said("installed over it: " + re.search(r"versionCode=\d+", shell(f"dumpsys package {PACKAGE}")).group() + " " + re.search(r"versionName=\S+", shell(f"dumpsys package {PACKAGE}")).group())
    w.open_from_the_launcher()
    said(f"the session is kept: the home after {w.home():.0f} s, nobody asked for anything")
    w.picture("updated-home")
    w.way_out()
    see(w.t("desktop.signout.title"))
    tap(see(w.t("shell.sign_out"), kind="Button"))
    field, _ = until("the question of the server", w.address)
    said(f"the server's address is kept: {field.text!r}")
    if field.text != w.server or any("disponível" in n.text for n in look()):
        raise Failed("the address is gone, or a newer version is told to the newest")
    w.picture("updated-page-of-the-server")


try:
    probe()
except Failed as error:
    w.picture("FAILED")
    print(f"in front: {front()}")
    for node in EYES.look()[1] + PAGE.look():
        if node.text or node.name or node.kind == "EditText":
            print(f"   {node.package} {node}")
    sys.exit(f"::error::{error}")
