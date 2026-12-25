"""How the screen is read again on Android 16 once the keyboard closed by a touch."""
import os, sys
import _phone
from _phone import *
from _phone import Walk
w = Walk()


def raw(*flags):
    said = adb("exec-out", "uiautomator dump " + " ".join(flags) + " /dev/tty")
    print(f"#### dump {flags}: {len(said)} bytes: {said[:160]!r}", flush=True)
    return said


def plain():
    said = raw()
    return "null root" not in said and "<?xml" in said


adb("install", str(w.packages / "this.apk"), timeout=180)
w.open_from_the_launcher()
until("the question of the server", w.address)
for scale in ("window_animation_scale", "transition_animation_scale", "animator_duration_scale"):
    shell(f"settings put global {scale} 0")
for name, heal in (
    ("nothing", None),
    ("the shade", "cmd statusbar expand-notifications; sleep 1; cmd statusbar collapse"),
    ("a touch on the picture", "input tap 540 500"),
    ("a hover", "input motionevent HOVER_ENTER 540 500; input motionevent HOVER_EXIT 540 500"),
    ("shift", "input keyevent KEYCODE_SHIFT_LEFT"),
    ("the shade by service call", "service call statusbar 1; sleep 1; service call statusbar 2"),
):
    shell(f"am force-stop {PACKAGE}; pm clear {PACKAGE}")
    w.open_from_the_launcher()
    until("the question of the server", w.address, 90)
    tap(w.address()[0])
    until("the keyboard", keyboard, 30)
    write("x.example.org")
    page = until("the button", lambda: (p := w.address()) and seen(p[1]) and p, 30)
    tap(page[1])
    time.sleep(12)
    print(f"## {name}: before: plain={plain()} keyboard={keyboard()}", flush=True)
    if heal is None:
        print(raw("--windows")[:9000], flush=True)
        for n in range(4):
            time.sleep(5)
            print(f"## {name}: later {n}: plain={plain()}", flush=True)
        w.picture("nothing")
        continue
    print(shell(heal), flush=True)
    time.sleep(2)
    print(f"## {name}: after: plain={plain()}", flush=True)
    w.picture(name.replace(" ", "-"))
