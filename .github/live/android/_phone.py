"""First look: walks the application by touch and keyboard."""
import os, re, subprocess, sys, time
import xml.etree.ElementTree as ET

OUT = os.environ["PHONE_OUT"]
APK = os.environ["PHONE_APK"]
SERVER = os.environ["PHONE_SERVER"]
PASSWORD = os.environ["PHONE_PASSWORD"]
PACKAGE = "org.paapeos.android"
BEGAN = time.time()
count = 0


def adb(*args, binary=False, timeout=60):
    done = subprocess.run(["adb", *args], capture_output=True, timeout=timeout)
    return done.stdout if binary else done.stdout.decode(errors="replace") + done.stderr.decode(errors="replace")


def said(text):
    print(f"-- {time.time() - BEGAN:.0f}s {text}", flush=True)


def shot(name):
    global count
    count += 1
    path = f"{OUT}/{count:02}-{name}"
    open(path + ".png", "wb").write(adb("exec-out", "screencap", "-p", binary=True))
    return path


def dump():
    at = time.time()
    text = adb("exec-out", "uiautomator", "dump", "/dev/tty")
    took = time.time() - at
    start, end = text.find("<?xml"), text.rfind("</hierarchy>")
    if start < 0 or end < 0:
        said(f"no hierarchy after {took:.1f}s: {text.strip()[:200]}")
        return []
    nodes = []
    for node in ET.fromstring(text[start:end + 12]).iter("node"):
        box = list(map(int, re.findall(r"-?\d+", node.get("bounds"))))
        nodes.append(dict(node.attrib, box=box))
    said(f"dump of {len(nodes)} nodes in {took:.1f}s")
    return nodes


def words(nodes):
    out = []
    for node in nodes:
        text = node["text"] or node["content-desc"]
        if text or "EditText" in node["class"]:
            out.append(f"{node['class'].split('.')[-1]}\t{node['bounds']}\t{text!r}\tdesc={node['content-desc']!r} id={node['resource-id']!r} focused={node['focused']} pkg={node['package']}")
    return out


def look(name):
    path = shot(name)
    nodes = dump()
    listed = "\n".join(words(nodes))
    open(path + ".txt", "w").write(listed)
    print(listed, flush=True)
    return nodes


def find(nodes, *texts, kind=None):
    for node in nodes:
        said_by = (node["text"], node["content-desc"], node.get("hint", ""))
        if kind and kind not in node["class"]:
            continue
        if any(text in said_by for text in texts):
            return node
    return None


def until(seconds, *texts, kind=None):
    end = time.time() + seconds
    while True:
        nodes = dump()
        found = find(nodes, *texts, kind=kind)
        if found:
            return found, nodes
        if time.time() > end:
            print("\n".join(words(nodes)), flush=True)
            shot("not-found")
            sys.exit(f"::error::not on the screen within {seconds}s: {texts}")


def tap(node):
    left, top, right, bottom = node["box"]
    adb("shell", "input", "tap", str((left + right) // 2), str((top + bottom) // 2))


def write(text):
    adb("shell", "input", "text", text)


for n in range(5):
    answer = adb("install", APK, timeout=180)
    print(answer)
    if "Success" in answer:
        break
    time.sleep(5)
adb("shell", "settings", "put", "secure", "show_ime_with_hard_keyboard", "1")
said("installed")
adb("shell", "am", "start", "-W", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-n", f"{PACKAGE}/.WryActivity")
time.sleep(1)
shot("starting")
found, nodes = until(60, "Continuar")
look("first-start")


def keyboard():
    return "mInputShown=true" in adb("shell", "dumpsys", "input_method")


def hide():
    if keyboard():
        adb("shell", "input", "keyevent", "4")
        time.sleep(1)


def fields(nodes):
    return [node for node in nodes if "EditText" in node["class"]]


print(adb("shell", "dumpsys", "window", "displays")[:6000])
tap(fields(nodes)[0])
time.sleep(2)
look("address-keyboard")
print(adb("shell", "dumpsys", "window") .split("mInsetsState")[0][-10:])
print("\n".join(line for line in adb("shell", "dumpsys", "window").splitlines() if "InsetsSource" in line or "ITYPE" in line)[:3000])
write(SERVER)
time.sleep(1)
look("address-typed")
adb("shell", "input", "keyevent", "66")
found, nodes = until(60, "Entrar com outro dispositivo")
hide()
nodes = look("password-page")
tap(fields(nodes)[0])
time.sleep(2)
look("name-keyboard")
write("ana")
hide()
nodes = dump()
tap(fields(nodes)[1])
time.sleep(2)
look("password-keyboard")
write("not-this-one")
adb("shell", "input", "keyevent", "66")
found, nodes = until(30, "Nome ou senha incorretos.")
hide()
nodes = look("wrong-password")
tap(fields(nodes)[1])
time.sleep(1)
write(PASSWORD)
adb("shell", "input", "keyevent", "66")


def home(what, seconds=150):
    """How long until the home is on the screen."""
    began = time.time()
    while time.time() - began < seconds:
        nodes = dump()
        if find(nodes, "Todos os apps"):
            print(f"## {what}: home after {time.time() - began:.0f}s", flush=True)
            look("home")
            return True
        print(f"## {what}: {time.time() - began:.0f}s: {[n['text'] for n in nodes if n['text']][:6]}", flush=True)
    print(f"## {what}: NO HOME after {seconds}s", flush=True)
    look("no-home")
    return False


home("signed in")
for n in range(4):
    adb("shell", "am", "force-stop", PACKAGE)
    time.sleep(2)
    print(adb("shell", "date", "+%H:%M:%S.%N"), flush=True)
    adb("shell", "am", "start", "-W", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-n", f"{PACKAGE}/.WryActivity")
    if not home(f"opened again {n + 1}"):
        adb("shell", "input", "tap", "540", "800")
        home(f"opened again {n + 1}, after a touch", 30)
adb("shell", "input", "keyevent", "3")
time.sleep(3)
adb("shell", "am", "start", "-W", "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER", "-n", f"{PACKAGE}/.WryActivity")
home("back from the launcher", 60)
adb("shell", "input", "swipe", "2", "1200", "600", "1200", "120")
time.sleep(4)
look("back-gesture")
