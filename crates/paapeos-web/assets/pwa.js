// paapeOS: installs the service worker, so the interface can be installed
// as an app and shows a page of its own when the server cannot be reached.
// The only script a page loads; every page works the same without it.
// See docs/adr/0005-installable-app-and-service-worker.md.
"use strict";
if ("serviceWorker" in navigator) {
  window.addEventListener("load", function () {
    navigator.serviceWorker.register("/sw.js", { scope: "/" }).catch(function () {
      // No worker (an old browser, plain HTTP): the pages work as before.
    });
  });
}
