// paapeOS: the only script a page loads; every page works the same without
// it. It does two small things:
//
// 1. Installs the service worker, so the interface can be installed as an
//    app and shows a page of its own when the server cannot be reached
//    (docs/adr/0005-installable-app-and-service-worker.md).
// 2. Shows the copy buttons next to things to copy, such as the command
//    that joins a machine to the pool. They are hidden in the markup and
//    shown here only when the browser can write to the clipboard; without
//    them the text is still there to select (docs/adr/0011-copy-buttons.md).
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
