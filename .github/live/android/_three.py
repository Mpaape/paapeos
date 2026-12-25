"""The three faults of 0.16.0, on the package that repairs them. The authority is put in the telephone as root here."""
import os, subprocess, sys
import _phone
from _phone import *
from _phone import Walk

w = Walk()


def said(what):
    print(f"## SEEN: {what}", flush=True)


def sign_in_page():
    return until("the name and the password", w.sign_in, 90)


try:
    print(shell("dumpsys package com.google.android.webview | grep -m1 versionName").strip(), "edges", edges(), flush=True)
    print(adb("install", str(w.packages / "this.apk"), timeout=180).strip())
    w.open_from_the_launcher()
    until("the question of the server", w.address)
    for scale in ("window_animation_scale", "transition_animation_scale", "animator_duration_scale"):
        shell(f"settings put global {scale} 0")
    time.sleep(2)
    fill(lambda: (page := w.address()) and page[0], w.server)
    page = until("the field and the button over the keyboard", lambda: (page := w.address()) and all(map(seen, page)) and page, 20)
    said(f"the keyboard begins at {edges()[1]}; field {page[0]}; button {page[1]}")
    w.picture("1-address-with-the-keyboard")
    tap(page[1])
    sign_in_page()
    w.picture("2-sign-in")
    w.type_password("ana", "not-this-one", press=False)
    page = w.sign_in()
    inside(*page[1:])
    said(f"the keyboard begins at {edges()[1]}; password {page[1]}; button {page[2]}")
    w.picture("3-password-with-the-keyboard")
    tap(page[2])
    see(w.t("auth.wrong_password"))
    w.picture("4-wrong")
    fill(lambda: (page := w.sign_in()) and page[1], w.secret("ana"))
    tap(until("the button", lambda: (page := w.sign_in()) and seen(page[2]), 20))
    w.home()
    top = edges()[0]
    said(f"the upper bar ends at {top}; under it: " + "; ".join(str(n) for n in look() if n.id in ("clock", "b-health", "b-bell")))
    w.picture("5-home")
    w.back()
    until("the launcher", lambda: front() == LAUNCHER, 20)
    said("back on the home leaves the application")
    w.picture("6-back-on-the-home")
    w.open_from_the_launcher()
    said(f"opened again: the home after {w.home(40):.0f} s")
    tap(find(look(), w.t("shell.all_apps")))
    see(w.t("shell.by_function"))
    w.picture("7-list")
    w.back()
    until("the list to close", lambda: (nodes := look()) and not find(nodes, w.t("shell.by_function")), 20)
    w.home(20)
    said("back in the shell closes what is open in it")
    tap(find(look(), w.t("shell.all_apps")))
    w.reach(w.t("shell.settings"))
    time.sleep(3)
    w.picture("8-settings")
    for n in look():
        if n.text or n.name:
            print("   settings:", n, n.id, flush=True)
    w.way_out_from_the_settings()
    see(w.t("desktop.signout.title"))
    w.picture("8-question")
    w.back()
    w.home(30)
    said("back on a page of the client's over the shell returns to the shell")
    w.put_away()
    w.open_from_the_launcher()
    said(f"swiped off the recent ones and opened again: the home after {w.home():.0f} s")
    w.back()
    until("the launcher", lambda: front() == LAUNCHER, 20)
    said("back on the home leaves the application, after it was opened again too")
    for n in range(4):
        shell(f"am force-stop {PACKAGE}")
        w.open_from_the_launcher()
        icon = until("the home", lambda: find(look(), w.t("shell.all_apps")), 60, every=0)
        tap(icon)
        see(w.t("shell.by_function"), seconds=20)
        w.back()
        until("the list to close", lambda: (nodes := look()) and not find(nodes, w.t("shell.by_function")), 20)
        if front() != PACKAGE:
            raise Failed(f"back on a list opened at once left the application, time {n + 1}")
        w.home(20)
        said(f"a list opened as soon as the home is there: back closes it, time {n + 1}")
    w.back()
    until("the launcher", lambda: front() == LAUNCHER, 20)
    said("and back on the home leaves the application")
except Exception as error:
    w.picture("FAILED")
    print("in front:", front(), "edges:", edges(), "unread:", _phone.UNREAD)
    for n in look():
        if n.text or n.name:
            print("  ", n, flush=True)
    sys.exit(f"::error::{error!r}")
