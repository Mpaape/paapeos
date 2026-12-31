/* The desk of the shell: where the windows of a computer stand, the control centre, and the glasses of the home as they
   change. A window opens over the width between the bar and the dock; two stand side by side; taken by its bar, a window
   goes where it is let go, and at an edge a pane shows where it would fit. A phone shows one window and has none of it. */
'use strict';
(() => {
  const S = window.paapeosShell;
  if (!S || !S.window) return;
  const { h, $, $$, T } = S, { W, front, closeWin, minimize, fitted } = S.window;
  const os = $('#os');
  const seen = () => [...W.values()].filter(w => !w.el.hidden).sort((a, b) => b.el.style.zIndex - a.el.style.zIndex);
  const at = win => win.el.dataset.place;
  const other = { left: 'right', right: 'left' };

  /* ---------- where a window stands ---------- */
  /* a loose one, from its own measures, or in the middle of the room there is */
  function loose(win, box) {
    const { width, height } = os.getBoundingClientRect(), w = Math.min(980, Math.round(width * .62)), t = 84;
    const f = win.loose = box || win.loose || { left: Math.round((width - w) / 2), top: t, width: w, height: Math.min(680, height - t - 110) };
    for (const [k, v] of Object.entries(f)) win.el.style[k] = v + 'px';
  }
  function place(win, where, glide = true) {
    const { el } = win;
    if (at(win) === where) return;
    if (glide && !S.calm()) el.classList.add('moves');
    el.dataset.place = where;
    if (where === 'free') loose(win); else for (const k of ['left', 'top', 'width', 'height']) el.style.removeProperty(k);
    const half = where in other;
    $('[data-place="half"]', el).setAttribute('aria-pressed', String(half));
    $('[data-place="full"]', el).setAttribute('aria-pressed', String(where === 'full'));
    S.settled();
  }
  /* on one half, and what was under it on the other */
  function beside(win, side) {
    const next = seen().find(w => w !== win && at(w) !== 'free');
    place(win, side);
    if (next && at(next) !== other[side]) place(next, other[side]);
  }
  const toggle = (win, where) => {
    if (where === 'half') { if (at(win) in other) place(win, 'full'); else beside(win, 'left'); }
    else if (where in other) beside(win, where);
    else if (where === 'full' && at(win) === 'full') place(win, 'free');
    else if (where === 'away') minimize(win);
    else if (where === 'shut') closeWin(win);
    else place(win, where);
  };

  /* what is over the whole width hides what is under it, and the home */
  S.settled = () => {
    const all = seen();
    os.classList.toggle('busy', all.length > 0);
    $('#b-window').hidden = !all.length;
    if (S.phone()) return;
    let left = false, right = false;
    for (const win of all) {
      const where = at(win), under = where === 'left' ? left : where === 'right' ? right : left && right;
      win.el.classList.toggle('under', under);
      if (where === 'full' || where === 'left') left = true;
      if (where === 'full' || where === 'right') right = true;
    }
    os.classList.toggle('covered', left && right);
  };

  /* ---------- a window that was made: where it comes from, its controls, its bar ---------- */
  const widths = new ResizeObserver(all => all.forEach(({ target }) => {
    const win = [...W.values()].find(w => w.el === target), roomy = target.clientWidth >= S.ROOMY;
    /* a map that was laid out for the room of its box is laid out again for another room */
    const map = win && target.querySelector('.wb>.fr>.fig.k-map'), room = map && map.room;
    const moved = room && (Math.abs(map.clientWidth - room[0]) > 16 || Math.abs(map.clientHeight - room[1]) > 16);
    if (win && ((win.roomy !== undefined && win.roomy !== roomy) || moved)) { clearTimeout(win.fits); win.fits = setTimeout(() => fitted(win), 340); }
    if (win) win.roomy = roomy;
  }));
  S.placed = (win, bar) => {
    const { el, from } = win, now = front();
    el.dataset.place = now && at(now) in other && !seen().some(w => w !== now && at(w) === other[at(now)]) ? other[at(now)] : 'full';
    $('[data-place="half"]', el).setAttribute('aria-pressed', String(el.dataset.place !== 'full'));
    $('[data-place="full"]', el).setAttribute('aria-pressed', String(el.dataset.place === 'full'));
    const touched = from && from.isConnected && (from.querySelector('.ic, .wd-f') || from).getBoundingClientRect();
    if (touched && touched.width && touched.width < 200) {
      const box = el.getBoundingClientRect(), mid = r => [r.left + r.width / 2, r.top + r.height / 2], [x, y] = mid(touched), [X, Y] = mid(box);
      el.style.setProperty('--fx', x - X + 'px'); el.style.setProperty('--fy', y - Y + 'px'); el.style.setProperty('--fs', Math.max(.03, touched.width / box.width));
    }
    $$('.ctl2 [data-place]', el).forEach(b => b.addEventListener('click', () => toggle(win, b.dataset.place)));
    widths.observe(el);
    hold(win, bar);
  };

  /* ---------- taken by its bar ---------- */
  const pane = $('#wins').parentElement.insertBefore(h('div', { id: 'snap', class: 'v', hidden: true, 'aria-hidden': 'true' }, h('i', { class: 'gl' })), $('#wins'));
  const EDGE = 36;
  /* the place at the edge the pointer is at */
  /* a loose window stays where it can be taken again, by the pointer or by the keys: its bar under the bar of the
     system and over the dock, and a hand of it inside each side */
  const kept = (win, left, top) => {
    const o = os.getBoundingClientRect(), dock = $('#dock'), floor = (dock ? dock.getBoundingClientRect().top : o.bottom - 96) - o.top;
    return { ...win.loose, left: Math.max(120 - win.loose.width, Math.min(o.width - 120, left)), top: Math.max(48, Math.min(floor - 60, top)) };
  };
  const edgeOf = e => { const o = os.getBoundingClientRect(), x = e.clientX - o.left; return x < EDGE ? 'left' : x > o.width - EDGE ? 'right' : e.clientY - o.top < EDGE + 12 ? 'full' : null; };
  function hold(win, bar) {
    const { el } = win;
    let start = null, edge = null;
    bar.addEventListener('pointerdown', e => {
      if (e.button || e.target.closest('button')) return;
      const box = el.getBoundingClientRect(), o = os.getBoundingClientRect();
      start = { x: e.clientX, y: e.clientY, left: box.left - o.left, top: box.top - o.top, part: (e.clientX - box.left) / box.width };
      bar.setPointerCapture(e.pointerId);
    });
    bar.addEventListener('pointermove', e => {
      if (!start) return;
      if (!start.moved) {
        if (Math.hypot(e.clientX - start.x, e.clientY - start.y) < 6) return;
        start.moved = true;
        if (at(win) !== 'free') {
          /* it comes off its place in its own size, still under the pointer */
          place(win, 'free', false);
          start.left = start.x - os.getBoundingClientRect().left - win.loose.width * start.part;
        }
        el.classList.add('drag');
      }
      loose(win, kept(win, start.left + e.clientX - start.x, start.top + e.clientY - start.y));
      edge = edgeOf(e);
      if (edge) pane.dataset.place = edge;
      pane.hidden = !edge;
    });
    const end = done => {
      if (!start) return;
      const { moved } = start;
      start = null; pane.hidden = true;
      if (!moved) return;
      el.classList.remove('drag');
      if (done && edge) { if (edge === 'full') place(win, 'full'); else beside(win, edge); }
      edge = null;
    };
    bar.addEventListener('pointerup', () => end(true)); bar.addEventListener('pointercancel', () => end(false));
    bar.addEventListener('dblclick', e => { if (!e.target.closest('button')) toggle(win, 'full'); });
  }

  /* ---------- by the keys: Ctrl Alt and an arrow gives it a place, Alt and an arrow moves it ---------- */
  const PLACES = { ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'full', ArrowDown: 'free' };
  document.addEventListener('keydown', e => {
    const win = front(), where = PLACES[e.key];
    if (!win || !where || !e.altKey || e.shiftKey || S.phone() || S.layered()) return;
    if (/^(input|textarea|select)$/i.test((document.activeElement || {}).tagName || '')) return;
    e.preventDefault();
    if (e.ctrlKey || e.metaKey) { if (at(win) !== where) toggle(win, where); return; }
    if (!win.el.contains(document.activeElement)) return;
    if (at(win) !== 'free') place(win, 'free');
    const [x, y] = { ArrowLeft: [-24, 0], ArrowRight: [24, 0], ArrowUp: [0, -24], ArrowDown: [0, 24] }[e.key], { left, top } = win.loose;
    loose(win, kept(win, left + x, top + y));
  });
  $('#b-window').addEventListener('click', e => {
    const from = e.currentTarget, win = front() || seen()[0];
    if (!win) return;
    const box = S.layer('menu glass', $('#window-menu').content.cloneNode(true), from, { role: 'presentation' });
    const items = $$('[role="menuitem"]', box);
    box.style.left = from.getBoundingClientRect().left - 6 + 'px';
    items.forEach(b => {
      const where = b.dataset.stand;
      if (where === at(win)) b.setAttribute('aria-current', 'true');
      b.addEventListener('click', () => { S.closeLayer(false); if (where !== at(win)) toggle(win, where); if (W.has(win.key) && !win.el.hidden) win.el.focus({ preventScroll: true }); });
    });
    box.addEventListener('keydown', ev => {
      const by = { ArrowDown: 1, ArrowUp: -1 }[ev.key], i = items.indexOf(document.activeElement);
      if (by) { ev.preventDefault(); items[(i + by + items.length) % items.length].focus(); }
    });
    items[0].focus();
  });

  /* ---------- the control centre ---------- */
  function control(from) {
    const all = document.createDocumentFragment(), on = $('#b-playing');
    all.append(h('div', { class: 'grab', 'aria-hidden': 'true' }, h('i')), $('#control').content.cloneNode(true));
    const cc = $('.cc', all);
    /* what plays, with the way to it */
    if (on) {
      const { open, key, name } = on.dataset;
      $('.cc-ts', cc).after(h('a', { class: 'cc-p', href: on.getAttribute('href'), 'data-open': open, 'data-key': key, 'data-name': name }, $('.eq', on).cloneNode(true), h('span', {}, h('b', {}, on.lastElementChild.textContent), h('small', {}, name))));
    }
    const box = S.layer('lay v cs from-top', all, from, { label: T.control, modal: true });
    const press = () => {
      const { theme, server_theme: given } = S.prefs() || {};
      $$('[data-light]', cc).forEach(b => b.setAttribute('aria-pressed', String(b.dataset.light === (theme === 'default' ? given : theme))));
      $('[data-switch="still"]', cc).setAttribute('aria-checked', String(os.dataset.motion === 'none'));
      $('[data-switch="solid"]', cc).setAttribute('aria-checked', String(S.solid()));
      const full = $('[data-switch="full"]', cc);
      full.hidden = !document.fullscreenEnabled; full.setAttribute('aria-pressed', String(!!document.fullscreenElement));
    };
    $$('[data-light]', cc).forEach(b => b.addEventListener('click', async () => { if (await S.savePrefs(p => { p.theme = b.dataset.light; })) await S.reloadTheme(); if (cc.isConnected) press(); }));
    const does = {
      still: () => { S.still = os.dataset.motion !== 'none'; try { localStorage.setItem('paapeos.shell.still', S.still ? '1' : '0'); } catch { /* for this page only */ } S.syncMotion(); },
      solid: () => S.setSolid(!S.solid()),
      full: () => (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen()),
    };
    $$('[data-switch]', cc).forEach(b => b.addEventListener('click', async () => { try { await does[b.dataset.switch](); } catch { S.toast(T.failed); } press(); }));
    $$('[data-act]', cc).forEach(b => b.addEventListener('click', () => { S.closeLayer(false); if (b.dataset.act === 'add-device') S.addDevice(from); else if (b.dataset.act === 'second-factor') S.twoSteps(b.getAttribute('aria-pressed') === 'true'); else S.inviteUser(from); }));
    press();
    box.setAttribute('tabindex', '-1');
    box.focus({ preventScroll: true });
  }
  $('#b-control').addEventListener('click', e => { if (e.currentTarget.getAttribute('aria-expanded') === 'true') S.closeLayer(); else control(e.currentTarget); });

  /* ---------- the glasses of the home, and what plays, as they change ---------- */
  let last = null;
  async function refresh() {
    if (document.hidden || S.layered() || S.editing() || $('#glasses').contains(document.activeElement)) return;
    const r = await fetch('/shell/figure?home=glasses', { credentials: 'same-origin' }).catch(() => null), text = r && r.ok ? await r.text() : null;
    if (!text || text === last) return;
    const first = last === null;
    last = text;
    /* the page came with these */
    if (first) return;
    const doc = new DOMParser().parseFromString(text, 'text/html'), on = doc.querySelector('#b-playing'), old = $('#b-playing');
    $('#glasses').replaceWith(document.adoptNode(doc.querySelector('#glasses')));
    $('#dials').replaceWith(document.adoptNode(doc.querySelector('#dials')));
    if (old) old.remove();
    if (on) $('#pil-r>.gl').after(document.adoptNode(on));
    S.dressed();
  }
  setInterval(refresh, 45000);

  /* what opened before this was read */
  for (const win of W.values()) if (!S.phone() && !at(win)) S.placed(win, $('.tb', win.el));
  S.settled();
})();
