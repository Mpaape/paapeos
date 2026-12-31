// paapeOS service worker, version {version}.
//
// It keeps a copy of the offline page, the stylesheets, its picture and the
// icons, and shows the offline page when a page cannot be loaded: no answer
// came, or a proxy answered in the server's place while it restarts. It never
// keeps pages or data: they always come from the server, which marks them
// no-store. Nor the theme, which is each person's.
// See docs/adr/0005-installable-app-and-service-worker.md.
"use strict";

const CACHE = "paapeos-{version}";
const FILES = [
  "/offline",
  "/assets/app.css?v={version}",
  "/assets/gate.css?v={version}",
  "/assets/gate.js?v={version}",
  "/assets/archivo.woff2",
  "/assets/icon.svg?v={version}",
  "/assets/pwa.js?v={version}",
  "/assets/icon-192.png",
  "/shell/wallpapers/night-city.webp",
];

self.addEventListener("install", function (event) {
  event.waitUntil(
    caches
      .open(CACHE)
      .then(function (cache) {
        return cache.addAll(FILES);
      })
      .then(function () {
        return self.skipWaiting();
      })
  );
});

self.addEventListener("activate", function (event) {
  event.waitUntil(
    caches
      .keys()
      .then(function (keys) {
        return Promise.all(
          keys
            .filter(function (key) {
              return key.indexOf("paapeos-") === 0 && key !== CACHE;
            })
            .map(function (key) {
              return caches.delete(key);
            })
        );
      })
      .then(function () {
        return self.clients.claim();
      })
  );
});

self.addEventListener("fetch", function (event) {
  const request = event.request;
  if (request.method !== "GET") {
    return;
  }
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) {
    return;
  }
  if (request.mode === "navigate") {
    const kept = function () {
      return caches.open(CACHE).then(function (cache) {
        return cache.match("/offline");
      });
    };
    event.respondWith(
      fetch(request).then(function (answer) {
        // A proxy's "bad gateway", "unavailable" or "too slow", not the
        // server's own words, which say so in a header.
        const away = answer.status >= 502 && answer.status <= 504 && !answer.headers.has("x-paapeos");
        return away ? kept().then(function (page) { return page || answer; }) : answer;
      }, kept)
    );
    return;
  }
  if (url.pathname.indexOf("/assets/") === 0 || url.pathname === "/shell/wallpapers/night-city.webp") {
    event.respondWith(
      caches.open(CACHE).then(function (cache) {
        return cache.match(request).then(function (hit) {
          return hit || fetch(request);
        });
      })
    );
  }
});
