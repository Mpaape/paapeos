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
fields = [node for node in nodes if "EditText" in node["class"]]
tap(fields[0])
time.sleep(2)
look("address-keyboard")
write(SERVER)
time.sleep(1)
nodes = look("address-typed")
tap(find(nodes, "Continuar"))
found, nodes = until(60, "Senha", "Entrar com outro dispositivo")
nodes = look("password-page")
fields = [node for node in nodes if "EditText" in node["class"]]
tap(fields[0])
time.sleep(1)
write("ana")
tap(fields[1])
time.sleep(2)
nodes = look("password-keyboard")
write("not-this-one")
adb("shell", "input", "keyevent", "66")
found, nodes = until(30, "Nome ou senha incorretos.")
nodes = look("wrong-password")
fields = [node for node in nodes if "EditText" in node["class"]]
tap(fields[1])
time.sleep(1)
write(PASSWORD)
nodes = look("right-password")
adb("shell", "input", "keyevent", "66")
for n in range(6):
    time.sleep(3)
    look("after")
