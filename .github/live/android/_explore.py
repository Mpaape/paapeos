import time
from _phone import *
from _phone import Walk
w = Walk()
print(adb("install", str(w.packages / "this.apk"), timeout=180))


def drawer():
    return find(look(), "paapeOS")


def home():
    key("KEYCODE_HOME")
    time.sleep(2)


time.sleep(5)
for name, command in (
    ("slow", "input swipe 540 1700 540 300 700"),
    ("slower", "input swipe 540 1600 540 200 1200"),
    ("quick", "input swipe 540 1700 540 300 300"),
    ("quicker", "input swipe 540 1700 540 300 100"),
    ("drag", "input draganddrop 540 1700 540 300 900"),
    ("touchscreen", "input touchscreen swipe 540 1400 540 200 500"),
    ("motions", "input motionevent DOWN 540 1700; for y in 1600 1450 1300 1100 900 700 500 350; do input motionevent MOVE 540 $y; done; input motionevent UP 540 300"),
    ("all-apps", "input keyevent 284"),
):
    for n in range(2):
        home()
        shell(command)
        time.sleep(2.5)
        print("##", name, n, "->", drawer(), flush=True)
    w.picture(name)
# The recent applications, by the same kinds of touch.
for name, milliseconds in (("300", 300), ("700", 700), ("150", 150), ("500", 500)):
    shell(f"monkey -p {PACKAGE} -c android.intent.category.LAUNCHER 1")
    time.sleep(6)
    key("KEYCODE_APP_SWITCH")
    time.sleep(3)
    for n in range(4):
        shell(f"input swipe 540 1100 540 100 {milliseconds}")
        time.sleep(2)
        pid = shell(f"pidof {PACKAGE}").strip()
        print("## recents", name, n, "pid", pid, flush=True)
        if not pid:
            break
    home()
