// The pages of signing in and of letting a device in (ADR 86). Each works
// without this script: it writes the hour on the moon, asks by itself where
// the page says so, looks whether a waiting request was answered, copies and
// shares, and draws the rain unless the reader asked for less motion.
"use strict";
(function () {
  var root = document.documentElement;
  var all = function (selector) { return Array.prototype.slice.call(document.querySelectorAll(selector)); };

  // The hour, as this device has it.
  var hour = document.querySelector("[data-hour]");
  var day = document.querySelector("[data-day]");
  function tick() {
    var now = new Date();
    if (hour) { hour.textContent = now.toLocaleTimeString(root.lang, { hour: "2-digit", minute: "2-digit" }); }
    if (day) { day.textContent = now.toLocaleDateString(root.lang, { weekday: "long", day: "numeric", month: "long" }); }
  }
  if (hour) { tick(); window.setInterval(tick, 5000); }

  // A page that asks by itself: the same button, pressed once.
  var asks = document.querySelector("form[data-ask]");
  if (asks) { asks.submit(); return; }

  // The codes wake a second after the page is drawn.
  all("[data-wakes]").forEach(function (button) {
    button.disabled = true;
    window.setTimeout(function () { button.disabled = false; }, 1000);
  });

  // What the page holds to send or to copy.
  var modern = !!(navigator.clipboard && window.isSecureContext);
  function copy(text) {
    if (modern) { return navigator.clipboard.writeText(text); }
    return new Promise(function (resolve, reject) {
      var box = document.createElement("textarea");
      box.value = text;
      box.setAttribute("readonly", "");
      document.body.appendChild(box);
      box.select();
      var done = false;
      try { done = document.execCommand("copy"); } catch (error) { done = false; }
      box.remove();
      if (done) { resolve(); } else { reject(new Error("copy refused")); }
    });
  }
  function copied(button) {
    var label = button.querySelector("span");
    var before = label.textContent;
    if (before === button.dataset.done) { return; }
    label.textContent = button.dataset.done;
    window.setTimeout(function () { label.textContent = before; }, 2000);
  }
  all("[data-send]").forEach(function (button) {
    var shares = button.dataset.how === "share" && typeof navigator.share === "function";
    button.hidden = false;
    button.addEventListener("click", function () {
      var text = button.dataset.send;
      if (!shares) { copy(text).then(function () { copied(button); }, function () {}); return; }
      navigator.share(/^https?:/.test(text) ? { url: text } : { text: text }).catch(function (error) {
        // Closing the sheet is an answer; anything else is no sheet at all.
        if (error && error.name !== "AbortError") { copy(text).then(function () { copied(button); }, function () {}); }
      });
    });
  });
  all("[data-unscripted]").forEach(function (part) { part.hidden = true; });

  // The time left, and whether somebody answered.
  var bar = document.querySelector("progress[data-left]");
  if (bar) {
    var ends = Date.now() + bar.value * 1000;
    window.setInterval(function () { bar.value = Math.max(0, (ends - Date.now()) / 1000); }, 1000);
  }
  var waits = document.querySelector("[data-waits]");
  if (waits) {
    var look = function () {
      window.setTimeout(function () {
        if (document.hidden) { look(); return; }
        fetch("/login/device/state", { credentials: "same-origin", cache: "no-store" })
          .then(function (answer) { return answer.ok ? answer.json() : null; })
          .then(function (now) {
            if (now && now.state !== waits.dataset.waits) { window.location.reload(); } else { look(); }
          }, look);
      }, 2000);
    };
    look();
  }

  // The rain.
  var sky = document.querySelector(".sky");
  if (!sky || !window.matchMedia || window.matchMedia("(prefers-reduced-motion: reduce)").matches) { return; }
  var canvas = document.createElement("canvas");
  var pen = canvas.getContext("2d");
  if (!pen) { return; }
  sky.appendChild(canvas);
  var drops = [];
  function size() {
    canvas.width = sky.clientWidth;
    canvas.height = sky.clientHeight;
    drops = [];
    for (var n = Math.round(canvas.width * canvas.height / 9000); n > 0; n--) {
      drops.push([Math.random() * canvas.width, Math.random() * canvas.height, 8 + Math.random() * 14, 5 + Math.random() * 6]);
    }
  }
  var last = 0;
  function fall(now) {
    window.requestAnimationFrame(fall);
    if (now - last < 33 || document.hidden) { return; }
    last = now;
    pen.clearRect(0, 0, canvas.width, canvas.height);
    pen.strokeStyle = "rgba(180, 214, 255, .5)";
    pen.beginPath();
    drops.forEach(function (drop) {
      pen.moveTo(drop[0], drop[1]);
      pen.lineTo(drop[0] - drop[2] * .16, drop[1] + drop[2]);
      drop[1] += drop[3];
      drop[0] -= drop[3] * .16;
      if (drop[1] > canvas.height) { drop[1] = -drop[2]; drop[0] = Math.random() * canvas.width * 1.1; }
    });
    pen.stroke();
  }
  size();
  window.addEventListener("resize", size);
  window.requestAnimationFrame(fall);
})();
