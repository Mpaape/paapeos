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
    // The digits alone, as large as the moon lets them be.
    var twelve = new Intl.DateTimeFormat(root.lang, { hour: "numeric" }).resolvedOptions().hour12;
    hour.textContent = new Intl.DateTimeFormat(root.lang, { hour: twelve ? "numeric" : "2-digit", minute: "2-digit" }).formatToParts(now)
      .map(function (part) { return part.type === "dayPeriod" ? "" : part.value; }).join("").trim();
    // In Portuguese the days of the week are long: "quarta" says "quarta-feira".
    if (day) { day.textContent = now.toLocaleDateString(root.lang, { weekday: "long", day: "numeric", month: "long" }).replace("-feira", ""); }
  }
  if (hour) { tick(); window.setInterval(tick, 5000); }

  // On a page that stays whole above the keyboard, the city does not shrink
  // with what is left of the screen; turned on its side, it does.
  if (document.body.classList.contains("wide")) {
    var wide = 0;
    var keep = function () {
      if (window.innerWidth === wide) { return; }
      wide = window.innerWidth;
      root.style.setProperty("--sky-h", window.innerHeight + "px");
    };
    keep();
    window.addEventListener("resize", keep);
  }

  // A page that asks by itself: the same button, pressed once.
  var asks = document.querySelector("form[data-ask]");
  if (asks) { asks.submit(); return; }

  // A form is sent once: a second tap would be another answer, or another
  // administrator. A page shown again from the browser's memory starts anew.
  var sent = false;
  document.addEventListener("submit", function (event) {
    if (sent) { event.preventDefault(); return; }
    sent = true;
    if (event.target.hasAttribute("data-stays") && window.fetch && window.DOMParser) { event.preventDefault(); stay(event.target); }
  });
  window.addEventListener("pageshow", function (event) {
    sent = false;
    // A key or the recovery codes are shown once: a browser that kept the page
    // as it was, for whoever goes back to it, asks the server for it again.
    if (event.persisted && document.querySelector("[data-once]")) { window.location.reload(); }
  });

  // What the page holds to send or to copy.
  var modern = !!(navigator.clipboard && window.isSecureContext);
  // What the application that holds this page does for it, where the page
  // alone cannot: its script says so before this one (paapeos-android).
  var helps = window.paapeosClient || [];
  function does(what) { return helps.indexOf(what) >= 0; }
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
  function say(button, words, seconds) {
    var label = button.querySelector("span");
    if (label.dataset.said) { return; }
    var before = label.textContent;
    label.dataset.said = "1";
    label.textContent = words;
    window.setTimeout(function () { label.textContent = before; delete label.dataset.said; }, seconds * 1000);
  }
  // What is shown once was kept: its button says so, and the way on is the
  // first one now.
  function kept(button) {
    if (!button.dataset.kept) { return false; }
    button.querySelector("span").textContent = button.dataset.kept;
    button.classList.add("kept-now");
    button.classList.remove("primary");
    all("[data-ends]").forEach(function (way) { way.classList.add("primary"); });
    return true;
  }
  // The browser keeps the clipboard to itself: the text is shown, selected.
  function refused(button) {
    var texts = all(".line code, [data-unscripted]").filter(function (part) { return part.textContent.trim() === button.dataset.send; });
    var shown = texts[0] || document.querySelector(".kept");
    if (shown) { shown.hidden = false; window.getSelection().selectAllChildren(shown); }
    say(button, button.dataset.refused, 4);
  }
  function hand(button) { copy(button.dataset.send).then(function () { if (!kept(button)) { say(button, button.dataset.done, 2); } }, function () { refused(button); }); }

  // The page is drawn: what a script adds to its panel. Also to one that took
  // its place without the page being left.
  function wire() {
    // A password is read by whoever typed it, while its button is on. It is
    // sent as a password again, or the browser would not offer to keep it.
    all("[data-show]").forEach(function (button) {
      var field = document.getElementById(button.getAttribute("data-show"));
      var shows = button.getAttribute("aria-label");
      function show(on) {
        field.type = on ? "text" : "password";
        button.setAttribute("aria-pressed", String(on));
        button.setAttribute("aria-label", on ? button.getAttribute("data-hides") : shows);
      }
      button.hidden = false;
      button.addEventListener("click", function () { show(field.type === "password"); field.focus(); });
      field.form.addEventListener("submit", function () { show(false); });
    });

    // Six digits, each in its place, over the field that holds them all.
    all("[data-digits]").forEach(function (box) {
      var field = box.querySelector("input");
      var places = Array.prototype.slice.call(box.querySelectorAll("i"));
      function draw() {
        var typed = field.value.replace(/[^0-9]/g, "").slice(0, places.length);
        if (field.value !== typed) { field.value = typed; }
        places.forEach(function (place, at) {
          place.textContent = typed[at] || "";
          place.classList.toggle("at", at === typed.length);
        });
      }
      box.classList.add("drawn");
      box.addEventListener("click", function () { field.focus(); });
      field.addEventListener("input", draw);
      draw();
    });

    // The code of an authenticator app is sent at its last digit: typed, or
    // written by the keyboard of a telephone that offers it.
    all("input[data-sends]").forEach(function (field) {
      var send = function () {
        if (sent || !field.form.requestSubmit) { return; }
        var typed = field.value.replace(/[\s-]/g, "");
        if (/^[0-9]+$/.test(typed) && typed.length === Number(field.dataset.sends)) { field.form.requestSubmit(); }
      };
      field.addEventListener("input", send);
      // Typed before this script was here.
      if (document.activeElement === field) { send(); }
    });

    // The code that was copied, by a button: a browser may ask first.
    all("[data-paste]").forEach(function (button) {
      var field = document.getElementById(button.dataset.paste);
      var reads = modern && typeof navigator.clipboard.readText === "function";
      if (!does("paste") && !reads) { return; }
      button.hidden = false;
      button.addEventListener("click", function () {
        field.focus();
        if (does("paste")) { window.location.href = "/shell/client/paste"; return; }
        navigator.clipboard.readText().then(write, function () { /* its person pastes it with the keyboard */ });
      });
      function write(text) {
        field.value = text;
        field.dispatchEvent(new Event("input", { bubbles: true }));
      }
      // The application answers with what it read.
      window.paapeosPasted = write;
    });

    // A computer has its keyboard out already: the cursor waits in the first
    // field still to be filled. Where a finger points, the keyboard would rise
    // over the page: there the field waits for it.
    if (window.matchMedia && !window.matchMedia("(pointer: coarse)").matches) {
      var empty = all("main form input").filter(function (field) {
        return (field.type === "text" || field.type === "password") && !field.hidden && !field.value && field.getClientRects().length;
      })[0];
      if (empty) { empty.focus({ preventScroll: true }); }
    }

    // The codes wake a second after the page is drawn.
    all("[data-wakes]").forEach(function (button) {
      button.disabled = true;
      window.setTimeout(function () { button.disabled = false; }, 1000);
    });

    // One that would only be told to wait again is still until it need not be.
    all("[data-after]").forEach(function (button) {
      button.disabled = true;
      window.setTimeout(function () { button.disabled = false; }, button.dataset.after * 1000);
    });

    // Only a button that says when it copied: the phone's application draws its
    // pages with this script too, and its own buttons send messages.
    all("[data-send][data-done]").forEach(function (button) {
      var shares = button.dataset.how === "share";
      button.hidden = false;
      button.addEventListener("click", function () {
        var text = button.dataset.send;
        if (shares && does("share")) {
          // After the mark, which no request carries.
          window.location.href = "/shell/client/share#text=" + encodeURIComponent(text);
          kept(button);
          return;
        }
        if (!shares || typeof navigator.share !== "function") { hand(button); return; }
        navigator.share(/^https?:/.test(text) ? { url: text } : { text: text }).then(function () { kept(button); }, function (error) {
          // Closing the sheet is an answer; anything else is no sheet at all.
          if (error && error.name !== "AbortError") { hand(button); }
        });
      });
    });
    all("[data-unscripted]").forEach(function (part) { part.hidden = true; });

    // What the page shows once is kept in a file, made here: no address holds
    // it, nor does the list of what was downloaded.
    all("[data-keep]").forEach(function (button) {
      button.hidden = false;
      button.addEventListener("click", function () {
        var file = document.createElement("a");
        file.href = URL.createObjectURL(new Blob([button.dataset.keep + "\n"], { type: "text/plain" }));
        file.download = button.dataset.file;
        file.click();
        window.setTimeout(function () { URL.revokeObjectURL(file.href); }, 10000);
        kept(button);
      });
    });

    // An hour, as this device has it: the server knows only its own clock.
    all("[data-clock]").forEach(function (part) {
      var at = new Date(part.dateTime);
      var days = Math.round((new Date(at).setHours(0, 0, 0, 0) - new Date().setHours(0, 0, 0, 0)) / 86400000);
      var time = at.toLocaleTimeString(root.lang, { hour: "2-digit", minute: "2-digit" });
      var said = days === 0 ? part.dataset.today : days === 1 ? part.dataset.tomorrow : "";
      part.textContent = said ? said.replace("{hour}", time) : at.toLocaleString(root.lang, { day: "numeric", month: "long", hour: "2-digit", minute: "2-digit" });
    });

    // A link that another application takes, and the page that is shown when
    // none did. Whoever comes back from an authenticator types its code.
    all("[data-opens]").forEach(function (opens) {
      var field = document.getElementById(opens.dataset.field || "");
      var gone = false;
      opens.addEventListener("click", function () {
        // The page is left for the application, or nothing took the link.
        var left = false;
        var leaves = function () { left = left || document.hidden; gone = gone || left; };
        // What the system asks over the page, such as which one opens it.
        var covered = function () { left = left || !!field; gone = gone || left; };
        document.addEventListener("visibilitychange", leaves);
        window.addEventListener("blur", covered);
        window.setTimeout(function () {
          document.removeEventListener("visibilitychange", leaves);
          window.removeEventListener("blur", covered);
          if (!left && !document.hidden) { window.location.replace(opens.dataset.opens); }
        }, 1500);
      });
      if (!field) { return; }
      var back = function () {
        if (document.hidden) { gone = true; return; }
        if (!gone || !document.contains(field)) { return; }
        opens.classList.remove("primary");
        field.focus();
      };
      document.addEventListener("visibilitychange", back);
      window.addEventListener("focus", back);
    });

    // Back from the store, the page with the key is the one to go on with.
    all("[data-seen]").forEach(function (part) {
      var gone = false;
      document.addEventListener("visibilitychange", function () {
        if (document.hidden) { gone = true; } else if (gone && document.contains(part)) { window.location.replace(part.dataset.seen); }
      });
    });
  }
  wire();

  // A form answered in its place: after a wrong code the field keeps the
  // cursor, and the telephone its keyboard; any other answer is drawn.
  function stay(form) {
    var typed = new URLSearchParams(new FormData(form));
    window.fetch(form.action, { method: "POST", body: typed, credentials: "same-origin", cache: "no-store" }).then(function (answer) {
      if (answer.redirected) { window.location.replace(answer.url); return null; }
      return answer.text();
    }).then(function (text) {
      if (text === null) { return; }
      sent = false;
      var page = new DOMParser().parseFromString(text, "text/html");
      var box = form.querySelector("[data-digits]");
      var said = document.querySelector("[data-said]");
      if (box && said && page.querySelector("[data-digits].bad")) {
        var says = document.importNode(page.querySelector("[data-said]"), true);
        said.replaceWith(says);
        box.classList.add("bad");
        var field = box.querySelector("input");
        field.value = "";
        field.setAttribute("aria-invalid", "true");
        field.dispatchEvent(new Event("input", { bubbles: true }));
        field.focus();
        // Under the QR code the field is so far down that the keyboard has
        // what is wrong, or the field, scrolled away: it is said over the
        // field then, and both are brought into sight.
        var away = function (part) {
          var at = part.getBoundingClientRect();
          return at.top < 0 || at.bottom > window.innerHeight;
        };
        var shows = function () {
          if (!document.contains(says) || (!away(says) && !away(box))) { return; }
          form.prepend(says);
          box.scrollIntoView({ block: "nearest" });
          says.scrollIntoView({ block: "nearest" });
        };
        shows();
        // The keyboard may open, or the browser bring the field alone into
        // sight, after the answer.
        window.addEventListener("resize", function () { window.setTimeout(shows, 100); });
        window.setTimeout(shows, 100);
        return;
      }
      document.title = page.title;
      document.body.className = page.body.className;
      document.querySelector("main").replaceWith(document.importNode(page.querySelector("main"), true));
      wire();
      window.scrollTo(0, 0);
    }).catch(function () { form.submit(); });
  }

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
            // Answered and not let in yet: the page looks again until it is.
            if (now && (now.state === "answered" || now.state !== waits.dataset.waits)) { window.location.reload(); } else { look(); }
          }, look);
      }, 2000);
    };
    look();
  }

  // The rain, over the city; another theme's picture has none.
  var sky = document.querySelector(".sky");
  if (window.getComputedStyle(root).getPropertyValue("--city").trim() !== "1") { return; }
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
      drops.push({ x: Math.random() * canvas.width * 1.2, y: Math.random() * canvas.height, length: 12 + Math.random() * 30, speed: 9 + Math.random() * 8, light: .1 + Math.random() * .22 });
    }
  }
  var last = 0;
  function fall(now) {
    window.requestAnimationFrame(fall);
    if (now - last < 15 || document.hidden) { return; }
    last = now;
    pen.clearRect(0, 0, canvas.width, canvas.height);
    drops.forEach(function (drop) {
      pen.strokeStyle = "rgba(200, 220, 255, " + drop.light + ")";
      pen.beginPath();
      pen.moveTo(drop.x, drop.y);
      pen.lineTo(drop.x - drop.length * .22, drop.y + drop.length);
      pen.stroke();
      drop.y += drop.speed;
      drop.x -= drop.speed * .22;
      if (drop.y > canvas.height) { drop.y = -drop.length; drop.x = Math.random() * canvas.width * 1.2; }
    });
  }
  size();
  window.addEventListener("resize", size);
  window.requestAnimationFrame(fall);
})();

// On the way to https and to the application (ADR 86): goes on by itself once
// the browser trusts the server's certificate.
(function () {
  // A page that started a download does not start it again when it is loaded
  // again, as a phone does with a tab it had put away.
  var started = window.location.href.replace(/([?&]start=)1(?=&|#|$)/, "$10");
  if (started !== window.location.href) { window.history.replaceState(null, "", started); }

  var probe = document.querySelector("[data-probe]");
  function ask() {
    if (document.hidden) { window.setTimeout(ask, 1000); return; }
    var stop = new AbortController();
    var late = window.setTimeout(function () { stop.abort(); }, 4000);
    // No more than whether anything trusted answers there.
    fetch(probe.dataset.probe, { mode: "no-cors", credentials: "omit", cache: "no-store", signal: stop.signal })
      .then(function () { window.location.replace(probe.dataset.then); }, function () {
        window.clearTimeout(late);
        window.setTimeout(ask, 3000);
      });
  }
  if (probe) { ask(); }
})();
