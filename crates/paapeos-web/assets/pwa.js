// paapeOS: the only script a page loads; every page works the same without
// it, but for the page of a device invitation, which needs it to read the
// link. It does four small things:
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
//    (docs/adr/0040-device-enrolment.md). Nothing is sent until the button
//    is pressed. On Android it also offers to hand the ticket to the
//    paapeOS application (docs/adr/0041-android-client.md) and to download
//    the application (docs/adr/0059-updates-of-apps-and-programs.md). The
//    ticket stays in this tab's session storage until it is redeemed or
//    ten minutes have passed, so that a reload does not lose it.
// 4. On the page a phone's enrolment code opens (/pool/phone), puts the
//    token of the link's fragment into the line to copy, takes it off the
//    address and enables the copy button. The token is never sent.
"use strict";
if ("serviceWorker" in navigator) {
  window.addEventListener("load", function () {
    navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(function () {
      // No worker (an old browser, plain HTTP): the pages work as before.
    });
  });
}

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
  // downloaded and installed. It leaves the tab only in the body of the
  // page's forms, and on Android in the address the application reads.
  var KEY = "paapeos.invitation";
  var LASTS = 10 * 60 * 1000;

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
  // the time: a ticket and when it was first seen here, that one is over
  // (without it), or nothing.
  function holds(kept, brought, now) {
    var shape = /^[0-9a-fA-F]{64}$/;
    if (shape.test(brought) && !(kept && kept.ticket === brought)) {
      return { ticket: brought, seen: now };
    }
    if (kept && kept.over) {
      return { over: true };
    }
    if (!kept || !shape.test(kept.ticket) || typeof kept.seen !== "number") {
      return null;
    }
    return now - kept.seen < LASTS
      ? { ticket: kept.ticket, seen: Math.min(kept.seen, now) }
      : { over: true };
  }

  var page = document.querySelector("[data-enrolment]");
  if (!page) {
    // The button was pressed and led to another page: it was redeemed.
    var before = read();
    if (before && before.sent && window.location.pathname.indexOf("/device/enrol") !== 0) {
      write(null);
    }
    return;
  }

  function each(selector, change) {
    Array.prototype.forEach.call(page.querySelectorAll(selector), change);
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
  var held =
    page.getAttribute("data-enrolment") === "gone"
      ? { over: true }
      : holds(read(), brought, Date.now());
  write(held);

  // The application takes servers over HTTPS only. A new iPad says it is a
  // Mac, and no Mac has a touch screen.
  var agent = navigator.userAgent;
  var android = /Android/.test(agent) && window.location.protocol === "https:";
  var iphone = /iPhone|iPod/.test(agent);
  var apple = iphone || /iPad/.test(agent) || (/Macintosh/.test(agent) && navigator.maxTouchPoints > 1);
  if (android || iphone) {
    each("[data-enrol-phone]", function (heading) {
      heading.textContent = heading.getAttribute("data-enrol-phone");
    });
  }

  function show() {
    held = holds(held, "", Date.now());
    var ticket = (held && held.ticket) || "";
    each("input[name=ticket]", function (input) {
      input.value = ticket;
    });
    each("button[type=submit]", function (button) {
      if (ticket) {
        button.disabled = false;
      } else {
        button.disabled = true;
      }
    });
    hide("[data-enrol-missing]", !!held);
    hide("[data-enrol-over]", !(held && held.over));
    hide("[data-enrol-live]", !!(held && held.over));
    hide("[data-enrol-again]", !ticket);
    hide("[data-enrol-get]", !(ticket && android));
    hide("[data-enrol-apple]", !(ticket && apple));
    hide("[data-enrol-or]", !(ticket && (android || apple)));
    each("[data-enrol-live] form[data-enrol] button", function (button) {
      // One filled button: on Android it is the one of the application.
      button.className = ticket && android ? "button" : "button primary";
    });
    each("[data-enrol-left]", function (left) {
      if (ticket) {
        var minutes = Math.ceil((held.seen + LASTS - Date.now()) / 60000);
        left.textContent = left
          .getAttribute(minutes > 1 ? "data-enrol-left" : "data-enrol-left-one")
          .replace("{minutes}", minutes);
      }
    });
    // An address only Android understands, and only for the package it names:
    // the browser opens the application with it and asks no server for it. Its
    // fragment is the instruction to Android, so the ticket goes in the path.
    each("[data-enrol-app]", function (app) {
      var link = app.querySelector("a");
      if (ticket && android) {
        link.href =
          "intent://" + window.location.host + path + "/" + ticket +
          "#Intent;scheme=paapeos;package=" + app.getAttribute("data-enrol-app") + ";end";
      } else {
        link.removeAttribute("href");
      }
      app.hidden = !(ticket && android);
    });
    if (!ticket) {
      write(held);
      window.clearInterval(clock);
    }
  }

  var clock = window.setInterval(show, 5000);
  show();

  each("form[data-enrol]", function (form) {
    form.addEventListener("submit", function () {
      if (held && held.ticket) {
        write({ ticket: held.ticket, seen: held.seen, sent: true });
      }
    });
  });
  // Another invitation opened in this tab changes the fragment alone.
  window.addEventListener("hashchange", function () {
    window.location.reload();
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
