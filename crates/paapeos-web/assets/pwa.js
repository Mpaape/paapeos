// paapeOS: the only script a page loads; every page works the same without
// it, but for the page of a device invitation, which needs it to read the
// link. It does five small things:
//
// 1. Installs the service worker, so the interface can be installed as an
//    app and shows a page of its own when the server cannot be reached
//    (docs/adr/0005-installable-app-and-service-worker.md).
// 2. Shows the copy buttons next to things to copy, such as the command
//    that joins a machine to the pool. They are hidden in the markup and
//    shown here only when the browser can write to the clipboard; without
//    them the text is still there to select (docs/adr/0011-copy-buttons.md).
// 3. On the page a device invitation opens (/device/enrol), copies the
//    ticket from the link's fragment, which no server ever sees, into the
//    form, takes it off the address and enables the button
//    (docs/adr/0040-device-enrolment.md). It asks this server, with the
//    ticket in the body, whom the invitation is for (ADR 86); nothing is
//    spent until the button is pressed. On Android it also offers to hand the
//    ticket to the
//    paapeOS application (docs/adr/0041-android-client.md) and to download
//    the application (docs/adr/0059-updates-of-apps-and-programs.md). The
//    ticket stays in this tab's session storage until it is redeemed or
//    over, so that a reload does not lose it.
// 4. On the page a phone's enrolment code opens (/pool/phone), puts the
//    token of the link's fragment into the line to copy, takes it off the
//    address and enables the copy button. The token is never sent.
// 5. On the page shown while the server does not answer, asks it again every
//    few seconds and then loads the address asked for.
// 6. On a page reviewing a study deck, space shows the answer and 1 to 4
//    grade the card, while no field has the focus.
// 7. Shows the moments of the server in the reader's zone and language.
// 8. Writes the moments a page tells in the time zone of its reader; without
//    it they say that they are in UTC.
// 9. Counts a countdown on a classic page by the device's clock while the
//    page is open, and says when the time is up.
"use strict";
if ("serviceWorker" in navigator) {
  window.addEventListener("load", function () {
    navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(function () {
      // No worker (an old browser, plain HTTP): the pages work as before.
    });
  });
}

(function () {
  var how = { day: "numeric", month: "short", hour: "2-digit", minute: "2-digit" };
  Array.prototype.forEach.call(document.querySelectorAll("time[data-utc]"), function (told) {
    var at = new Date(told.dateTime);
    if (!isNaN(at)) {
      var here = at.toLocaleString(document.documentElement.lang || undefined, how);
      told.textContent = told.textContent.replace(told.getAttribute("data-utc"), here);
    }
  });
})();

(function () {
  // The asynchronous clipboard needs a secure context (HTTPS or localhost);
  // over plain HTTP on a home network, the older copy command still works.
  var modern = !!(navigator.clipboard && window.isSecureContext);
  var legacy = !!(document.queryCommandSupported && document.queryCommandSupported("copy"));
  if (!modern && !legacy) {
    return;
  }

  // Selects the text of an element, so that it can be copied by hand or by
  // the copy command.
  function select(element) {
    var range = document.createRange();
    range.selectNodeContents(element);
    var selection = window.getSelection();
    selection.removeAllRanges();
    selection.addRange(range);
  }

  function copy(element) {
    if (modern) {
      return navigator.clipboard.writeText(element.textContent);
    }
    return new Promise(function (resolve, reject) {
      select(element);
      var done = false;
      try {
        done = document.execCommand("copy");
      } catch (error) {
        done = false;
      }
      window.getSelection().removeAllRanges();
      if (done) {
        resolve();
      } else {
        reject(new Error("copy refused"));
      }
    });
  }

  Array.prototype.forEach.call(document.querySelectorAll("[data-copy]"), function (button) {
    button.hidden = false;
  });

  document.addEventListener("click", function (event) {
    var button = event.target.closest ? event.target.closest("[data-copy]") : null;
    var box = button ? button.closest(".code-box") : null;
    var source = box ? box.querySelector("code") : null;
    if (!source) {
      return;
    }
    var label = button.querySelector("span");
    copy(source).then(
      function () {
        if (!label || button.classList.contains("done")) {
          return;
        }
        var before = label.textContent;
        label.textContent = button.getAttribute("data-done") || before;
        button.classList.add("done");
        window.setTimeout(function () {
          label.textContent = before;
          button.classList.remove("done");
        }, 2000);
      },
      function () {
        // The browser refused: leave the text selected to copy by hand.
        select(source);
      }
    );
  });
})();

(function () {
  // The ticket of an invitation, kept for this tab while the application is
  // downloaded and installed. It leaves the tab only in the body of a
  // request to this server, and on Android in the address the application
  // reads. The server says whether it is still good, and for whom.
  var KEY = "paapeos.invitation";
  // As long as an invitation can last.
  var LASTS = 24 * 60 * 60 * 1000;

  function read() {
    try {
      return JSON.parse(window.sessionStorage.getItem(KEY));
    } catch (error) {
      return null;
    }
  }

  function write(held) {
    try {
      if (held) {
        window.sessionStorage.setItem(KEY, JSON.stringify(held));
      } else {
        window.sessionStorage.removeItem(KEY);
      }
    } catch (error) {
      // No storage: the ticket is good until the page is left.
    }
  }

  // What this tab holds, from what it kept, what its address brought and
  // the time: a ticket with when it was first seen here, that one is over
  // (without it, but with the name it was for), or nothing.
  function holds(kept, brought, now) {
    var shape = /^[0-9a-fA-F]{64}$/;
    if (shape.test(brought) && !(kept && kept.ticket === brought)) {
      return { ticket: brought, seen: now };
    }
    if (kept && kept.over) {
      return kept;
    }
    if (!kept || !shape.test(kept.ticket) || typeof kept.seen !== "number") {
      return null;
    }
    return now - kept.seen < LASTS
      ? { ticket: kept.ticket, seen: Math.min(kept.seen, now), name: kept.name }
      : { over: true, name: kept.name };
  }

  var page = document.querySelector("template[data-enrolment]");
  if (!page) {
    // The button was pressed and led to another page: it was redeemed.
    var before = read();
    if (before && before.sent && window.location.pathname.indexOf("/device/enrol") !== 0) {
      write(null);
    }
    return;
  }

  function each(selector, change) {
    Array.prototype.forEach.call(document.querySelectorAll(selector), change);
  }

  function hide(selector, hidden) {
    each(selector, function (element) {
      element.hidden = hidden;
    });
  }

  var brought = window.location.hash.replace(/^#/, "");
  var path = page.getAttribute("data-enrolment-path");
  if (window.history && window.history.replaceState) {
    // Off the address and the history entry, whatever the fragment held; a
    // reload then asks for the page again, and sends no form twice.
    window.history.replaceState(null, "", path);
  }
  // Another invitation opened in this tab changes the fragment alone.
  window.addEventListener("hashchange", function () {
    window.location.reload();
  });
  var held = holds(read(), brought, Date.now());

  // The page of an invitation that is over, with the name it was for: the
  // button asks for access with it.
  function over() {
    write({ over: true, name: held && held.name });
    window.location.replace(path + "?over=1");
  }

  if (page.getAttribute("data-enrolment") === "gone") {
    if (brought && held && held.ticket) {
      write(held);
      window.location.reload();
      return;
    }
    write({ over: true, name: held && held.name });
    each("input[name=name]", function (input) {
      if (!input.value && held && held.name) {
        input.value = held.name;
      }
    });
    return;
  }
  if (held && held.over) {
    over();
    return;
  }
  write(held);
  if (!held) {
    return;
  }

  each("input[name=ticket]", function (input) {
    input.value = held.ticket;
  });
  each("form[data-enrol] button, form[data-enrol-get] button", function (button) {
    button.disabled = false;
  });
  hide("[data-enrol-missing]", true);
  hide("[data-enrol-live]", false);

  // The application takes servers over HTTPS only.
  var android = /Android/.test(navigator.userAgent) && window.location.protocol === "https:";
  if (android) {
    hide("[data-enrol-get]", false);
    hide("[data-enrol-apps]", true);
    if (/x86|i686/.test(navigator.platform || "")) {
      each("input[name=platform]", function (input) {
        input.value = "android-x86_64";
      });
    }
    // An address only Android understands, and only for the package it names:
    // the browser opens the application with it and asks no server for it. Its
    // fragment is the instruction to Android, so the ticket goes in the path.
    each("[data-enrol-app]", function (link) {
      link.href =
        "intent://" + window.location.host + path + "/" + held.ticket +
        "#Intent;scheme=paapeos;package=" + link.getAttribute("data-enrol-app") + ";end";
      link.hidden = false;
    });
  }

  function named(name) {
    var title = page.getAttribute("data-enrolment-title").replace("{name}", name);
    each(".panel h1", function (heading) {
      heading.textContent = title;
    });
    document.title = title + " · paapeOS";
  }
  if (held.name) {
    named(held.name);
  }
  // Whom it is for, asked with the ticket in the body: never in an address.
  window
    .fetch(page.getAttribute("data-enrolment-name"), {
      method: "POST",
      credentials: "same-origin",
      cache: "no-store",
      headers: { "content-type": "application/x-www-form-urlencoded" },
      body: "ticket=" + held.ticket,
    })
    .then(function (answer) {
      if (answer.status === 410) {
        over();
        return null;
      }
      return answer.ok ? answer.json() : null;
    })
    .then(function (said) {
      if (said && said.name) {
        held.name = said.name;
        write(held);
        named(said.name);
      }
    })
    .catch(function () {
      // No answer: the button says the rest.
    });

  each("form[data-enrol]", function (form) {
    form.addEventListener("submit", function () {
      // Kept in `held` too: the name may still be on its way, and is written
      // with the rest when it comes.
      held.sent = true;
      write(held);
    });
  });
})();

(function () {
  // The token of a phone that joins the pool, kept for this tab as long as it
  // lasts, so that a reload or another language does not lose it. It leaves
  // the tab only in the line the person copies.
  var KEY = "paapeos.enrolment";
  var LASTS = 15 * 60 * 1000;
  // It goes between quotes in a shell line: only what a token holds.
  var shape = /^paapeos_enrol_[A-Za-z0-9_-]{16,128}$/;

  function read() {
    try {
      return JSON.parse(window.sessionStorage.getItem(KEY));
    } catch (error) {
      return null;
    }
  }

  function write(held) {
    try {
      if (held) {
        window.sessionStorage.setItem(KEY, JSON.stringify(held));
      } else {
        window.sessionStorage.removeItem(KEY);
      }
    } catch (error) {
      // No storage: the token is good until the page is left.
    }
  }

  var box = document.querySelector("[data-phone]");
  var held = read();
  if (box) {
    var token = window.location.hash.replace(/^#/, "");
    if (window.history && window.history.replaceState) {
      window.history.replaceState(null, "", window.location.pathname);
    }
    if (shape.test(token) && !(held && held.token === token)) {
      held = { token: token, seen: Date.now() };
    }
  }
  var left = held && shape.test(held.token) ? held.seen + LASTS - Date.now() : 0;
  // Also when the clock went back, or what was kept says no time.
  if (!(left > 0 && left <= LASTS)) {
    held = null;
  }
  write(held);
  if (!box) {
    return;
  }

  // Another code opened in this tab changes the fragment alone.
  window.addEventListener("hashchange", function () {
    window.location.reload();
  });
  if (!held) {
    return;
  }
  var code = box.querySelector("code");
  var line = code.textContent;
  var missing = document.querySelector("[data-phone-missing]");

  function show(token) {
    code.textContent = token ? line.replace("<token>", token) : line;
    box.querySelector("button").disabled = !token;
    if (missing) {
      missing.hidden = !!token;
    }
  }

  show(held.token);
  window.setTimeout(function () {
    write(null);
    show("");
  }, left);
})();

(function () {
  // The page the service worker shows while the server does not answer: it
  // asks by itself, and loads the address it stands at once the server is
  // back. Opened at its own address, it only says what it is.
  if (!document.querySelector("[data-restarting]") || window.location.pathname === "/offline") {
    return;
  }
  function ask() {
    window
      .fetch("/healthz", { cache: "no-store" })
      .then(function (answer) {
        if (answer.ok && answer.headers.has("x-paapeos")) {
          window.location.reload();
          return;
        }
        window.setTimeout(ask, 3000);
      })
      .catch(function () {
        window.setTimeout(ask, 3000);
      });
  }
  window.setTimeout(ask, 3000);
})();

(function () {
  // A study review: space shows the answer and 1 to 4 grade the card, while
  // no field has the focus.
  if (!/^\/study\/decks\/[^/]+\/review\/?$/.test(window.location.pathname)) {
    return;
  }
  var grades = { "1": "again", "2": "hard", "3": "good", "4": "easy" };

  function editing() {
    var field = document.activeElement;
    return !!field && (/^(input|textarea|select)$/i.test(field.tagName || "") || !!field.isContentEditable);
  }

  function gradeButton(grade) {
    var inputs = document.querySelectorAll('input[name="command"]');
    for (var at = 0; at < inputs.length; at++) {
      var command;
      try {
        command = JSON.parse(inputs[at].value);
      } catch (error) {
        continue;
      }
      if (command && command.action === "call" && command.id === "study_review" &&
          command.arguments && command.arguments.grade === grade) {
        var form = inputs[at].form || inputs[at].closest("form");
        var button = form ? form.querySelector('button[type="submit"]') : null;
        if (button) {
          return button;
        }
      }
    }
    return null;
  }

  function showAnswer() {
    var links = document.querySelectorAll('a[href*="/review?card="]');
    for (var at = 0; at < links.length; at++) {
      if (links[at].closest("main")) {
        return links[at];
      }
    }
    return null;
  }

  document.addEventListener("keydown", function (event) {
    if (editing() || event.ctrlKey || event.metaKey || event.altKey) {
      return;
    }
    var grade = grades[event.key];
    if (grade) {
      var button = gradeButton(grade);
      if (button) {
        event.preventDefault();
        button.click();
      }
      return;
    }
    if (event.key !== " " && event.key !== "Spacebar") {
      return;
    }
    var link = showAnswer();
    if (link) {
      event.preventDefault();
      link.click();
    }
  });
})();

(function () {
  // A countdown on a classic page: its figures count down by this device's
  // clock from the moment it ends, as in the shell and the television.
  var boxes = document.querySelectorAll("section.shelf.countdown[data-ends-at]");
  if (!boxes.length) {
    return;
  }
  function pad(value) {
    return (value < 10 ? "0" : "") + value;
  }
  function figures(seconds) {
    var hours = Math.floor(seconds / 3600);
    var minutes = Math.floor(seconds % 3600 / 60);
    var rest = seconds % 60;
    return hours ? hours + ":" + pad(minutes) + ":" + pad(rest) : minutes + ":" + pad(rest);
  }
  function tell(box) {
    var end = Date.parse(box.getAttribute("data-ends-at"));
    if (isNaN(end)) {
      return;
    }
    var total = Math.max(1, Number(box.getAttribute("data-seconds")) || 1);
    var left = Math.min(total, Math.max(0, Math.ceil((end - Date.now()) / 1000)));
    var fig = box.querySelector(".countdown-figures");
    if (fig) {
      var text = figures(left);
      if (fig.textContent !== text) {
        fig.textContent = text;
      }
    }
    var done = box.querySelector(".countdown-done");
    if (done) {
      if (end <= Date.now()) {
        if (!done.textContent) {
          done.textContent = box.getAttribute("data-done") || "";
        }
        done.hidden = false;
      } else {
        done.hidden = true;
      }
    }
  }
  function all() {
    Array.prototype.forEach.call(boxes, tell);
  }
  all();
  window.setInterval(all, 250);
  document.addEventListener("visibilitychange", function () {
    if (!document.hidden) {
      all();
    }
  });
})();

(function () {
  var L = document.documentElement.lang || navigator.language || "en", R = /(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}) UTC\b/g;
  var T = new Intl.DateTimeFormat(L, {hour:"2-digit",minute:"2-digit"}), D = new Intl.DateTimeFormat(L, {day:"numeric",month:"short"}), F = new Intl.DateTimeFormat(L, {year:"numeric",month:"long",day:"numeric",hour:"2-digit",minute:"2-digit"}), A = new Intl.RelativeTimeFormat(L, {style:"short"}), Y = new Intl.RelativeTimeFormat(L, {style:"short",numeric:"auto"});
  function say(d, n) { var s = n - d.getTime(); return s >= 0 && s < 36e5 ? A.format(-Math.max(1, Math.floor(s / 6e4)), "minute") : d.toDateString() === new Date(n).toDateString() ? Y.format(0, "day") + " " + T.format(d) : D.format(d) + " " + T.format(d); }
  function stamp(e) {
    var p = e.parentElement, v = [];
    if (!p || p.closest("script,style,textarea,pre,code")) return;
    var o = e.nodeValue.replace(R, function (a, y, m, d, h, i) {
      var t = new Date(Date.UTC(+y, +m - 1, +d, +h, +i)), n = Date.now();
      if (t.toISOString().slice(0, 16) != y + "-" + m + "-" + d + "T" + h + ":" + i) return a;
      v.push(F.format(t)); return say(t, n);
    });
    if (!v.length) return;
    e.nodeValue = o;
    var w = p.getAttribute("title"); p.setAttribute("title", w ? w + " \u00b7 " + v.join(" \u00b7 ") : v.join(" \u00b7 "));
  }
  function walk(r) { for (var w = document.createTreeWalker(r, 4), n; (n = w.nextNode());) stamp(n); }
  function start() {
    var b = document.body || document.documentElement; walk(b);
    new MutationObserver(function (l) { l.forEach(function (x) { if (x.type === "characterData") stamp(x.target); else x.addedNodes.forEach(function (n) { if (n.nodeType === 3) stamp(n); else if (n.nodeType === 1) walk(n); }); }); }).observe(b, {childList:true,subtree:true,characterData:true});
  }
  if (document.readyState !== "loading") start(); else document.addEventListener("DOMContentLoaded", start);
})();
