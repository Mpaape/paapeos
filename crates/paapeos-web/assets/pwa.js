// paapeOS: the only script a page loads; every page works the same without
// it, but for the page of a device invitation, which needs it to read the
// link. It does three small things:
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
//    paapeOS application (docs/adr/0041-android-client.md).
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
  var form = document.querySelector("form[data-enrol]");
  if (!form) {
    return;
  }
  var ticket = window.location.hash.replace(/^#/, "");
  if (window.history && window.history.replaceState) {
    // Off the address and the history entry, whatever the fragment held.
    window.history.replaceState(null, "", window.location.pathname);
  }
  if (!/^[0-9a-fA-F]{64}$/.test(ticket)) {
    return;
  }
  form.querySelector("input[name=ticket]").value = ticket;
  form.querySelector("button[type=submit]").disabled = false;
  var missing = document.querySelector("[data-enrol-missing]");
  if (missing) {
    missing.hidden = true;
  }
  // An address only Android understands, and only for the package it names:
  // the browser opens the application with it and asks no server for it. Its
  // fragment is the instruction to Android, so the ticket goes in the path.
  // The application takes servers over HTTPS only.
  var app = document.querySelector("[data-enrol-app]");
  if (app && /Android/.test(navigator.userAgent) && window.location.protocol === "https:") {
    app.querySelector("a").href =
      "intent://" + window.location.host + window.location.pathname + "/" + ticket +
      "#Intent;scheme=paapeos;package=" + app.getAttribute("data-enrol-app") + ";end";
    app.hidden = false;
  }
})();

(function () {
  var box = document.querySelector("[data-phone]");
  if (!box) {
    return;
  }
  var token = window.location.hash.replace(/^#/, "");
  if (window.history && window.history.replaceState) {
    window.history.replaceState(null, "", window.location.pathname);
  }
  // It goes between quotes in a shell line: only what a token holds.
  if (!/^paapeos_enrol_[A-Za-z0-9_-]{16,128}$/.test(token)) {
    return;
  }
  var code = box.querySelector("code");
  code.textContent = code.textContent.replace("<token>", token);
  box.querySelector("button").disabled = false;
  var missing = document.querySelector("[data-phone-missing]");
  if (missing) {
    missing.hidden = true;
  }
})();
