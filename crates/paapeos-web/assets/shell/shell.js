/* paapeOS visual shell (ADR 27). The page is drawn by the server; this script
   only does what interaction needs: open and close things, move windows, run
   search, and draw the blocks of a screen read from the API. It never writes
   markup from data: every text goes in through text nodes. */
'use strict';
(() => {
  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const os = $('#os');
  if (!os) return;
  const DATA = JSON.parse($('#shell-data').textContent);
  const T = DATA.texts;
  const csrf = (document.querySelector('meta[name="csrf-token"]') || {}).content || '';
  /* the page came with a program's own credential: writes need no token */
  const bearer = !!document.querySelector('meta[name="paapeos-bearer"]');
  /* in a browser the shell installs as the app (ADR 5); in a program's window no worker is left behind */
  if (!bearer && 'serviceWorker' in navigator) {
    navigator.serviceWorker.register('/sw.js', { scope: '/' }).catch(() => {});
  }
  const mqPhone = matchMedia('(max-width: 720px), (max-height: 499px)');
  const mqShort = matchMedia('(max-width: 720px) and (max-height: 700px), (max-height: 499px)');
  const mqDark = matchMedia('(prefers-color-scheme: dark)');
  const mqStill = matchMedia('(prefers-reduced-motion: reduce)');
  const phone = () => os.classList.contains('mobile');

  /* the moments the server writes (YYYY-MM-DD HH:MM UTC), in the reader's zone and language */
  const DT = new Intl.DateTimeFormat(DATA.lang, { day: 'numeric', month: 'short' });
  const TM = new Intl.DateTimeFormat(DATA.lang, { hour: '2-digit', minute: '2-digit' });
  const FD = new Intl.DateTimeFormat(DATA.lang, { year: 'numeric', month: 'long', day: 'numeric', hour: '2-digit', minute: '2-digit' });
  const RT = new Intl.RelativeTimeFormat(DATA.lang, { style: 'short' });
  const RD = new Intl.RelativeTimeFormat(DATA.lang, { style: 'short', numeric: 'auto' });
  const AT = /(\d{4})-(\d{2})-(\d{2}) (\d{2}):(\d{2}) UTC\b/g;
  function showAt(d, now) {
    const ms = now - d.getTime();
    if (ms >= 0 && ms < 3600000) return RT.format(-Math.max(1, Math.floor(ms / 60000)), 'minute');
    if (d.toDateString() === new Date(now).toDateString()) return RD.format(0, 'day') + ' ' + TM.format(d);
    return DT.format(d) + ' ' + TM.format(d);
  }
  function moment(text, el) {
    const titles = [];
    const out = String(text).replace(AT, (all, y, m, d, h, mi) => {
      const at = Date.UTC(+y, +m - 1, +d, +h, +mi), date = new Date(at), now = Date.now();
      if (date.toISOString().slice(0, 16) !== `${y}-${m}-${d}T${h}:${mi}`) return all;
      titles.push(FD.format(date));
      return showAt(date, now);
    });
    if (titles.length && el) {
      const was = el.getAttribute('title');
      el.setAttribute('title', was ? was + ' \u00b7 ' + titles.join(' \u00b7 ') : titles.join(' \u00b7 '));
    }
    return out;
  }
  /* h('div', {class: 'x'}, 'text', child): an element with text nodes only */
  function h(tag, attrs, ...kids) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (v == null || v === false) continue;
      if (k === 'class') el.className = v;
      else if (k === 'text') el.textContent = moment(v, el);
      else el.setAttribute(k, v === true ? '' : String(v));
    }
    for (const kid of kids.flat()) if (kid != null && kid !== false) {
      if (kid instanceof Node) {
        el.append(kid);
        if (kid.nodeType === 3) kid.nodeValue = moment(kid.nodeValue, el);
      } else el.append(document.createTextNode(moment(String(kid), el)));
    }
    return el;
  }
  const svgNS = 'http://www.w3.org/2000/svg';
  /* a copy of a line icon already on the page (drawn by the server) */
  const glyph = sel => { const g = $(sel); return g ? g.cloneNode(true) : document.createTextNode(''); };

  /* an invitation redeemed in this tab is forgotten, as /assets/pwa.js does
     on the other pages */
  try {
    if ((JSON.parse(sessionStorage.getItem('paapeos.invitation')) || {}).sent) sessionStorage.removeItem('paapeos.invitation');
  } catch { /* no storage: nothing was kept */ }

  /* `limit`: how many milliseconds to wait, when the answer is a window's */
  /* `limit`: how long it may take; `stop`: a signal that gives it up */
  function api(method, path, body, limit, stop) {
    const headers = { accept: 'application/json' };
    if (body !== undefined) headers['content-type'] = 'application/json';
    if (csrf) headers['x-csrf-token'] = csrf;
    const lang = DATA.lang;
    if (lang) headers['accept-language'] = lang;
    const late = limit && AbortSignal.timeout ? AbortSignal.timeout(limit) : undefined, signal = late && stop && AbortSignal.any ? AbortSignal.any([late, stop]) : late;
    return fetch(path, { method, headers, credentials: 'same-origin', signal, body: body === undefined ? undefined : JSON.stringify(body) })
      .then(async r => {
        const said = await r.text().catch(e => { if (signal && signal.aborted) throw e; return ''; });
        /* the desktop and the phone say so when their server gave no answer: here that is a lost connection, not a 502 */
        const lost = r.headers.get('x-paapeos-server');
        if (lost) throw Object.assign(new Error(said), { name: lost === 'slow' ? 'TimeoutError' : 'NetworkError', client: true });
        let json = null;
        try { json = JSON.parse(said); } catch (e) { }
        return { status: r.status, ok: r.ok, body: json, said, age: Number(r.headers.get('age')) || 0 };
      });
  }

  /* ---------- what went wrong (ADR 60): the kinds, their words and what to do come from the
     server, and are kept here for when it does not answer ---------- */
  const FAILURES = 'paapeos.shell.failures';
  let failures = null;
  try { const kept = JSON.parse(localStorage.getItem(FAILURES)); if (kept && kept.lang === DATA.lang) failures = kept.table; } catch (e) { }
  function readFailures() {
    return api('GET', '/api/v1/failures', undefined, 10000).then(r => {
      if (!r.ok || !r.body || !Array.isArray(r.body.kinds)) return;
      failures = r.body;
      try { localStorage.setItem(FAILURES, JSON.stringify({ lang: DATA.lang, table: failures })); } catch (e) { }
    }).catch(() => null);
  }
  readFailures();
  /* an answer that is not the one expected, or none (`lost` says how), as its kind and its code */
  function failure(r, service) {
    if (!failures) return null;
    const status = (r && r.status) || 0;
    const name = status ? failures.statuses[status] || failures.statuses[Math.floor(status / 100) + 'xx'] : (r && r.lost) || 'unreachable';
    const kind = failures.kinds.find(k => k.kind === name);
    if (!kind) return null;
    const words = text => text.replaceAll('{service}', service || '');
    return Object.assign({}, kind, { title: words(kind.title), text: words(kind.text), code: `${failures.clients.web}-${kind.letters}-${String(status).padStart(3, '0')}` });
  }
  /* the one line for a small thing that failed: the server's own words, or the kind's title */
  function wrong(r, service) {
    if (r && r.body && r.body.error) return r.body.error;
    const f = failure(r, service);
    return f && (service || f.kind !== 'service') ? f.title : T.failed;
  }

  /* ---------- form factor, clock, tooltips ---------- */
  function fit() { os.classList.toggle('mobile', mqPhone.matches); os.classList.toggle('desktop', !mqPhone.matches); drawDots(); }
  mqPhone.addEventListener('change', fit);
  /* the dock keeps every icon in sight: with many groups the icons shrink
     (down to a size still easy to hit) instead of running off the screen */
  function fitDock() {
    const dock = $('#dock');
    if (!dock) return;
    if (phone()) { dock.style.removeProperty('--dk'); return; }
    const items = $$('.caps .di', dock).filter(d => getComputedStyle(d).display !== 'none');
    /* the two drops, the spaces and the line before what is open take the rest */
    const room = os.clientWidth - 20 - 144 - 36;
    const want = items.length * 57 - 9;
    /* on a wide display they are larger */
    dock.style.setProperty('--dk', String(Math.max(.6, Math.min(os.clientWidth >= 1800 ? 1.14 : 1, room / Math.max(want, 1)))));
  }
  new ResizeObserver(fitDock).observe(os);
  new MutationObserver(fitDock).observe($('#dock'), { childList: true, subtree: true });
  const clock = $('#clock');
  const fmt = d => d.toLocaleTimeString(DATA.lang, { hour: '2-digit', minute: '2-digit' });
  const today = d => d.toLocaleDateString(DATA.lang, { weekday: 'short', day: 'numeric', month: 'short' }).replaceAll('.', '');
  function tick() { const d = new Date(); clock.replaceChildren(h('span', {}, today(d)), h('b', {}, fmt(d))); clock.dateTime = d.toISOString(); }
  tick(); setInterval(tick, 15000);

  let tipEl = null;
  function tip(el) {
    untip();
    // An app pinned to the dock is named by its label, which the dock
    // does not draw; the name a screen reader hears is its aria-label.
    const t = el.querySelector('.tip') || el.querySelector('.nm');
    /* the button of All apps needs no name while they are shown */
    if (!t || phone() || (el.dataset.sys === 'launcher' && os.classList.contains('launching'))) return;
    tipEl = h('span', { class: 'tip', 'aria-hidden': 'true' }, t.textContent);
    document.body.append(tipEl);
    const r = el.getBoundingClientRect(), w = tipEl.offsetWidth;
    tipEl.style.left = Math.max(8, Math.min(innerWidth - w - 8, r.left + r.width / 2 - w / 2)) + 'px';
    tipEl.style.top = (r.top - tipEl.offsetHeight - 10) + 'px';
  }
  function untip() { if (tipEl) { tipEl.remove(); tipEl = null; } }
  $('#dock').addEventListener('pointerover', e => { const d = e.target.closest('.di'); if (d) tip(d); });
  $('#dock').addEventListener('pointerleave', untip);
  $('#dock').addEventListener('focusin', e => { const d = e.target.closest('.di'); if (d && d.matches(':focus-visible')) tip(d); });
  $('#dock').addEventListener('focusout', untip);

  /* ---------- toast and spoken notes ---------- */
  let toastT;
  function toast(text) {
    const t = $('#toast');
    t.textContent = text; t.classList.add('on');
    clearTimeout(toastT); toastT = setTimeout(() => t.classList.remove('on'), 4200);
  }
  const say = text => { $('#say').textContent = text; };

  /* ---------- layers: one at a time; Esc, a click outside or back close it, focus returns ---------- */
  let LY = null;
  function closeLayer(refocus = true, fromHistory = false) {
    if (!LY) return;
    const { el, opener, step, gone } = LY;
    LY = null;
    if (step && !fromHistory && SHELL.dropStep) SHELL.dropStep();
    el.remove();
    $$('[aria-expanded="true"]').forEach(b => b.setAttribute('aria-expanded', 'false'));
    if (refocus && opener && opener.isConnected) opener.focus({ preventScroll: true });
    if (gone) gone(false);
  }
  /* `carried`: it takes the step of the history that what it follows leaves. `still`: it came by itself. It takes no focus and no step of the history, and lets the rest of
     the home be used; `gone(replaced)` is told when it leaves */
  function layer(cls, content, opener, opts = {}) {
    let reuse = !!opts.carried;
    if (LY) { const { gone } = LY; reuse = reuse || LY.step; LY.el.remove(); LY = null; if (gone) gone(true); $$('[aria-expanded="true"]').forEach(b => b.setAttribute('aria-expanded', 'false')); }
    const veil = h('div', { class: 'ly' + (opts.dim ? ' dim' : '') + (opts.still ? ' still' : '') });
    const box = h('div', { class: cls, role: opts.role || 'dialog', 'aria-modal': opts.modal ? 'true' : null, 'aria-label': opts.label || null });
    if (/(^| )v( |$)/.test(cls)) box.append(h('i', { class: 'gl' }));
    box.append(content);
    veil.append(box);
    const grab = box.querySelector('.grab');
    if (grab) pull(grab, grab.parentElement, () => closeLayer());
    const drawn = Date.now();
    veil.addEventListener('pointerdown', e => { if (e.target === veil && !(opts.still && Date.now() - drawn < 1000)) { e.preventDefault(); closeLayer(); } });
    $('#layers').append(veil);
    LY = { el: veil, box, opener, step: reuse || (!opts.still && !!SHELL.pushStep), still: !!opts.still, gone: opts.gone };
    if (!reuse && !opts.still && SHELL.pushStep) SHELL.pushStep();
    if (opener && opener.hasAttribute('aria-expanded')) opener.setAttribute('aria-expanded', 'true');
    return box;
  }
  /* keep Tab inside the open layer */
  function trap(e) {
    if (!LY || LY.still || e.key !== 'Tab') return;
    const f = $$('a[href],button:not([disabled]),input,select,textarea,[tabindex="0"]', LY.box).filter(x => x.offsetParent !== null && x.tabIndex >= 0);
    if (LY.box.tabIndex >= 0 && LY.box.offsetParent !== null) f.unshift(LY.box);
    if (!f.length) return;
    const first = f[0], last = f[f.length - 1];
    if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
  }

  /* ---------- a grid of icons: arrows in four directions, Home and End, a letter, Enter, and one Tab stop ---------- */
  function grid(el, itemsOf, opts = {}) {
    const every = () => itemsOf();
    const all = () => every().filter(one => one.offsetParent !== null && !one.disabled);
    const nameOf = one => one.dataset.name || (one.querySelector('.nm') || one).textContent || one.getAttribute('aria-label') || '';
    let current = null;
    function rove(one) {
      every().forEach(x => x.setAttribute('tabindex', x === one ? '0' : '-1'));
      if (opts.also) opts.also().forEach(x => x.setAttribute('tabindex', '-1'));
      current = one;
    }
    function reach(one) {
      if (!one) return;
      rove(one);
      one.focus({ preventScroll: true });
      one.scrollIntoView({ block: 'nearest', inline: 'nearest' });
    }
    function sync() {
      const list = all();
      const kept = current && list.includes(current) ? current
        : list.find(one => one.getAttribute('tabindex') === '0') || list[0];
      if (kept) rove(kept);
      else every().forEach(x => x.setAttribute('tabindex', '-1'));
    }
    el.addEventListener('focusin', e => {
      const one = all().find(x => x === e.target);
      if (one) rove(one);
    });
    el.addEventListener('keydown', e => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
      const list = all();
      const here = document.activeElement;
      const at = list.indexOf(here);
      if (at < 0) return;
      if (e.key === 'Home') { e.preventDefault(); reach(list[0]); return; }
      if (e.key === 'End') { e.preventDefault(); reach(list[list.length - 1]); return; }
      if (e.key === 'ArrowRight') { e.preventDefault(); reach(list[Math.min(list.length - 1, at + 1)]); return; }
      if (e.key === 'ArrowLeft') { e.preventDefault(); reach(list[Math.max(0, at - 1)]); return; }
      if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
        e.preventDefault();
        const down = e.key === 'ArrowDown';
        const box = here.getBoundingClientRect(), middle = box.left + box.width / 2;
        const next = list.map(one => [one, one.getBoundingClientRect()])
          .filter(([one, r]) => one !== here && (down ? r.top >= box.bottom - 8 : r.bottom <= box.top + 8));
        if (!next.length) { if (!down && opts.onUp) opts.onUp(); return; }
        const line = (down ? Math.min : Math.max)(...next.map(([, r]) => r.top));
        const far = r => Math.abs(r.left + r.width / 2 - middle);
        const row = next.filter(([, r]) => Math.abs(r.top - line) < 12).sort((a, b) => far(a[1]) - far(b[1]));
        if (row[0]) reach(row[0][0]);
        return;
      }
      if (e.key === 'Enter') { e.preventDefault(); here.click(); return; }
      if (e.key.length === 1 && e.key !== ' ') {
        const key = SHELL.norm(e.key);
        const one = list.find(item => SHELL.norm(nameOf(item)).startsWith(key));
        if (one) { e.preventDefault(); reach(one); }
      }
    });
    sync();
    return { sync, rove, reach };
  }

  /* a layer with a title and a way out: from the foot of a telephone, or from its top; a panel on a computer */
  function sheet(cls, title, body, from, top) {
    const x = h('button', { class: 'lay-x', type: 'button', 'aria-label': T.close }, lineIcon('M6 6l12 12M18 6 6 18'));
    x.addEventListener('click', () => closeLayer());
    const all = document.createDocumentFragment();
    all.append(h('div', { class: 'grab', 'aria-hidden': 'true' }, h('i')), h('div', { class: 'lay-h' }, h('h2', {}, title), x), body);
    const box = layer('lay v ' + cls + (top ? ' from-top' : ''), all, from, { label: title, modal: true, dim: true });
    box.setAttribute('tabindex', '-1');
    return box;
  }

  /* ---------- groups: a panel in the place of the groups, that grows from its tile ---------- */
  function openGroup(id, from, carried) {
    const tpl = document.getElementById('group-' + id);
    if (!tpl) return;
    const content = tpl.content.cloneNode(true), apps = content.querySelectorAll('.gi');
    if (apps.length === 1 && !(SHELL.editing && SHELL.editing())) { activate(apps[0], from); return; }
    const name = (content.querySelector('h2') || {}).textContent || '';
    const pop = layer('pop', content, from, { label: name, carried, gone: () => { os.classList.remove('opened'); pages.style.minHeight = ''; } });
    const nav = grid(pop, () => $$('.gi', pop));
    pop.setAttribute('tabindex', '0');
    LY.group = id;
    os.classList.add('opened');
    /* the home makes room for a group that needs more than the place of the groups has */
    LY.seat = () => {
      pages.style.minHeight = '';
      const o = os.getBoundingClientRect(), place = pages.getBoundingClientRect();
      pop.style.width = place.width + 'px'; pop.style.minHeight = place.height + 'px';
      pop.style.maxHeight = place.height + Math.max(0, $('#workspace').getBoundingClientRect().top - o.top - 52) + 'px';
      pages.style.minHeight = pop.offsetHeight + 'px';
      const now = pages.getBoundingClientRect(), t = from.getBoundingClientRect();
      pop.style.left = now.left - o.left + 'px'; pop.style.top = now.top - o.top + 'px';
      pop.style.transformOrigin = `${t.left + t.width / 2 - now.left}px ${t.top + t.height / 2 - now.top}px`;
    };
    LY.seat();
    const all = pop.querySelector('.all');
    if (all) all.addEventListener('click', () => { pop.classList.add('all'); LY.seat(); nav.sync(); const m = pop.querySelector('.gi.more'); if (m) m.focus(); });
    const first = pop.querySelector('.gi');
    if (first) { nav.rove(first); first.focus(); } else pop.focus();
  }
  addEventListener('resize', () => { if (LY && LY.seat) LY.seat(); });

  /* ---------- All apps: the places of the system, what is used every day first (ADR 92) ---------- */
  /* its own file, launcher.js, which is read after this one */
  const openLauncher = from => SHELL.launcher(from);

  /* ---------- search: apps, machines, pools, groups and actions, by kind, the best already chosen ---------- */
  const norm = s => String(s || '').toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '').replace(/\s+/g, ' ').trim();
  const RECENT = 'paapeos.shell.recent';
  const recents = () => { try { return JSON.parse(localStorage.getItem(RECENT)) || []; } catch (e) { return []; } };
  const remember = key => { try { localStorage.setItem(RECENT, JSON.stringify([key, ...recents().filter(k => k !== key)].slice(0, 3))); } catch (e) { } };
  /* the limits a machine and a pool are measured against */
  const LIMITS = { cpu: 90, memory: 85, disk: 90, pool: 85 };
  let machines = [], pools = [];
  /* the storage pools, read when somebody searches: whether there are any */
  const readPools = () => !DATA.lab ? Promise.resolve(false) : api('GET', '/api/v1/storage').then(r => { pools = ready(r.ok && r.body && r.body.pools); return pools.length > 0; }).catch(() => false);
  const ready = section => (section && section.state === 'ready' && section.data) || [];
  const used = (size, free) => (size > 0 && free != null ? (1 - free / size) * 100 : null);
  function index() {
    const out = [], seen = new Set(), where = {};
    $$('template[id^="group-"]').forEach(t => t.content.querySelectorAll('.gi').forEach(a => { where[a.dataset.key] = t.content.querySelector('h2').textContent; }));
    /* what the launcher shows, then the parts of a place and the tools */
    $$('#launcher, #found').forEach(t => t.content.querySelectorAll('.gi[data-key]').forEach(a => {
      if (seen.has(a.dataset.key)) return; seen.add(a.dataset.key);
      const group = a.dataset.in || where[a.dataset.key];
      out.push({ kind: 'app', key: a.dataset.key, name: a.dataset.name, words: a.dataset.words, el: a, where: group === a.dataset.name ? null : group });
    }));
    const app = key => out.find(e => e.key === key);
    const infra = app('m:infra'), storage = app('m:storage');
    if (infra) for (const m of machines) {
      const [value, limit] = [[m.cpu_percent, LIMITS.cpu], [m.memory_percent, LIMITS.memory], [used(m.root_size_bytes, m.root_avail_bytes), LIMITS.disk]]
        .filter(one => m.up && one[0] != null).sort((a, b) => b[0] / b[1] - a[0] / a[1])[0] || [];
      out.push({ kind: 'machine', key: 'machine:' + m.name, name: m.name, words: T.kind_machine, el: infra.el, where: infra.name, value, limit });
    }
    if (storage) for (const p of pools) out.push({ kind: 'pool', key: 'pool:' + p.machine + '/' + p.name, name: p.name, words: T.kind_pool + ' ' + storage.words, el: storage.el, where: `${storage.name} \u00b7 ${p.machine}`, value: used(p.size_bytes, p.free_bytes), limit: LIMITS.pool });
    for (const j of DATA.jobs || []) out.push({ kind: 'job', key: 'job:' + (j.namespace || '') + '/' + j.name, name: j.name, words: j.words || T.kind_job, el: infra && infra.el, where: j.where });
    /* a group that holds the place of its name is told by it, and the others in it by their own */
    const told = b => { const own = document.getElementById('group-' + b.dataset.group); return !!own && [...own.content.querySelectorAll('.gi')].some(a => a.dataset.name === b.querySelector('.nm').textContent); };
    $$('#pages [data-group]').filter(b => !told(b)).forEach(b => {
      const name = b.querySelector('.nm').textContent;
      if (!out.some(e => e.kind === 'app' && norm(e.name) === norm(name))) out.push({ kind: 'group', key: 'group:' + b.dataset.group, name, words: '', el: b });
    });
    DATA.actions.forEach(a => out.push({ kind: 'action', key: 'act:' + a.id, name: a.name, words: a.words, id: a.id, icon: a.icon }));
    const set = document.getElementById('settings');
    if (set) {
      const root = set.content, add = (e, more) => out.push(Object.assign({ kind: 'setting', icon: 'sliders', words: [T.settings, more].filter(Boolean).join(' ') }, e));
      root.querySelectorAll('.sb[data-cat],.sb[data-place]').forEach(b => {
        const name = (b.lastElementChild || b).textContent.trim();
        if (b.dataset.cat) add({ key: 'set:cat:' + b.dataset.cat, name, cat: b.dataset.cat });
        else add({ key: 'set:place:' + b.dataset.place, name, place: b.dataset.place }, b.dataset.words);
      });
      const pane = root.querySelector('[data-pane="appearance"]');
      if (pane) pane.querySelectorAll(':scope>.fld').forEach((fld, at) => {
        const label = fld.querySelector(':scope>span,:scope>label');
        if (label) add({ key: 'set:fld:' + at, name: label.textContent.trim(), cat: 'appearance', field: at });
        fld.querySelectorAll('.tm[data-theme]').forEach(b => add({ key: 'set:theme:' + b.dataset.theme, name: (b.querySelector('.tn') || b).textContent.trim(), theme: b.dataset.theme }));
        for (const [k, sel] of [['accent', '[data-accent]'], ['wall', '[data-wall]'], ['tr', '[data-tr]']]) fld.querySelectorAll(sel).forEach(b => {
          const name = (b.getAttribute('aria-label') || b.textContent).trim();
          if (name) add({ key: 'set:' + k + ':' + b.dataset[k], name, cat: 'appearance', field: at });
        });
        fld.querySelectorAll('a[href^="/lang/"]').forEach(a => add({ key: 'set:lang:' + a.getAttribute('href'), name: a.textContent.trim(), cat: 'appearance', field: at }));
      });
    }
    return out;
  }
  /* a value against its limit: what passes it is hatched */
  function gauge(value, limit) {
    const part = (cls, from, to) => { const i = h('i', { class: cls }); i.style.left = from + '%'; i.style.width = Math.max(0, to - from) + '%'; return i; };
    const v = Math.max(0, Math.min(100, value));
    return h('span', { class: 'vb', 'aria-hidden': 'true' }, part('on', 0, Math.min(v, limit)), v > limit ? part('hatch', limit, v) : null, part('tick', limit, limit));
  }
  const near = (a, b) => {
    if (a === b) return true;
    if (Math.abs(a.length - b.length) > 1) return false;
    let i = 0, j = 0, off = 0;
    while (i < a.length && j < b.length) {
      if (a[i] === b[j]) { i++; j++; }
      else if (++off > 1) return false;
      else if (a.length > b.length) i++;
      else if (a.length < b.length) j++;
      else { i++; j++; }
    }
    return off + a.length - i + b.length - j <= 1;
  };
  function score(entry, words, loose) {
    const name = norm(entry.name), all = name + ' ' + norm(entry.words);
    const ok = w => all.includes(w) || (loose && name.split(' ').some(t => t.length >= 6 && near(w, t)));
    if (!words.every(ok)) return 0;
    /* its whole name comes before any that only holds it */
    return words.reduce((s, w) => s + (name.startsWith(w) ? 3 : name.includes(' ' + w) ? 2 : 1), name === words.join(' ') ? 10 : 0);
  }
  /* an action's line icon, kept once in the page; the mark when it has none */
  function actionIcon(name) {
    const tpl = $('#action-icons');
    const svg = name && tpl ? tpl.content.querySelector(`[data-l="${name}"] svg`) : null;
    return svg ? svg.cloneNode(true) : glyph('#b-brand svg');
  }
  function openSearch(from) {
    const input = h('input', { type: 'search', 'aria-label': T.search, placeholder: $('.finder').dataset.ask, autocomplete: 'off', spellcheck: 'false', role: 'combobox', 'aria-expanded': 'true', 'aria-controls': 'search-res', 'aria-autocomplete': 'list' });
    const res = h('div', { class: 'res', id: 'search-res', role: 'listbox', 'aria-label': T.search });
    const box = sheet('find', T.search, h('div', {}, h('label', { class: 'q' }, glyph('#b-search svg'), input), res), from);
    let entries = index();
    readPools().then(some => { if (some && box.isConnected) { entries = index(); if (input.value.trim()) draw(sel); } });
    let rows = [], sel = 0, grown = new Set();
    const select = i => {
      if (!rows.length) return;
      sel = (i + rows.length) % rows.length;
      rows.forEach((r, k) => r.setAttribute('aria-selected', String(k === sel)));
      input.setAttribute('aria-activedescendant', rows[sel].id);
      /* only the list moves: the sheet may still be on its way in */
      const one = rows[sel].getBoundingClientRect(), all = res.getBoundingClientRect();
      if (one.top < all.top) res.scrollTop -= all.top - one.top; else if (one.bottom > all.bottom) res.scrollTop += one.bottom - all.bottom;
    };
    const row = (entry, n) => {
      const own = entry.el && entry.el.querySelector('.ic');
      const icon = own ? own.cloneNode(true) : h('span', { class: 'ac' }, actionIcon(entry.icon));
      const r = h('button', { class: 'r', role: 'option', id: 'sr-' + n, 'aria-selected': 'false', tabindex: '-1' }, icon,
        h('span', { class: 'dn' }, h('b', {}, entry.name), entry.where ? h('small', {}, entry.where) : null), entry.value != null ? gauge(entry.value, entry.limit) : null);
      r.addEventListener('click', () => run(entry, from));
      return r;
    };
    function draw(keep) {
      const words = norm(input.value).split(' ').filter(Boolean);
      res.replaceChildren(); rows = [];
      let groups;
      if (!words.length) {
        const recent = recents().map(k => entries.find(e => e.key === k)).filter(Boolean).slice(0, 3);
        const suggested = entries.filter(e => e.kind === 'action' && !recent.includes(e)).slice(0, 3);
        groups = [[T.recent, null, recent], [T.suggested, null, suggested]];
      } else {
        /* what an icon opens is no action beside it */
        const icon = e => e.kind === 'action' && entries.some(x => x.key === 'sys:' + e.id);
        const pool = entries.filter(e => !icon(e));
        const pick = loose => pool.map(e => [score(e, words, loose), e]).filter(x => x[0] > 0).sort((a, b) => b[0] - a[0]).map(x => x[1]);
        let found = pick(false);
        if (!found.length) found = pick(true);
        groups = [[T.kind_app, 'app'], [T.kind_machine, 'machine'], [T.kind_pool, 'pool'], [T.kind_job, 'job'], [T.kind_group, 'group'], [T.kind_action, 'action'], [T.settings, 'setting']].map(([t, k]) => [t, k, found.filter(e => e.kind === k)]);
      }
      for (const [title, kind, list] of groups) {
        if (!list.length) continue;
        res.append(h('h3', { 'aria-hidden': 'true' }, title));
        const shown = !kind || grown.has(kind) ? list : list.slice(0, 3);
        shown.forEach(e => { const r = row(e, rows.length); rows.push(r); res.append(r); });
        if (kind && shown.length < list.length) {
          const more = h('button', { class: 'lnk', type: 'button', role: 'option', id: 'sr-' + rows.length, 'aria-selected': 'false', tabindex: '-1' }, T.show_more.replace('{count}', list.length - shown.length));
          more.addEventListener('click', () => { const at = rows.indexOf(more); grown.add(kind); draw(at); input.focus({ preventScroll: true }); });
          rows.push(more); res.append(more);
        }
      }
      if (words.length) {
        if (!rows.length) res.append(h('p', { class: 'none' }, T.nothing_for.replace('{query}', input.value.trim())));
        const all = h('button', { class: 'lnk' }, T.see_apps);
        all.addEventListener('click', () => openLauncher(from));
        res.append(all);
      }
      select(Number.isInteger(keep) ? keep : 0);
    }
    input.addEventListener('input', () => { grown.clear(); draw(); });
    input.addEventListener('keydown', e => {
      if (e.key === 'ArrowDown') { e.preventDefault(); select(sel + 1); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); select(sel - 1); }
      else if (e.key === 'Enter' && rows[sel]) { e.preventDefault(); rows[sel].click(); }
    });
    draw();
    input.focus({ preventScroll: true });
  }
  /* where a setting opens: its pane, a server part, or the field of appearance */
  function openSetting(entry, from) {
    if (entry.theme) { savePrefs(p => { p.theme = entry.theme; }).then(ok => { if (ok) reloadTheme(); }); return; }
    if (!SHELL.open || !SHELL.open('settings', null, from)) { location.href = '/shell#settings'; return; }
    let win = SHELL.window && SHELL.window.W.get('sys:settings'), root = win && win.el.querySelector('.cfg');
    if (!root && win) {
      SHELL.window.closeWin(win, true);
      SHELL.open('settings', null, from);
      win = SHELL.window && SHELL.window.W.get('sys:settings');
      root = win && win.el.querySelector('.cfg');
    }
    if (!root) return;
    if (entry.place) { const b = root.querySelector(`.sb[data-place="${CSS.escape(entry.place)}"]`); if (b) b.click(); return; }
    const tab = root.querySelector(`.sb[data-cat="${CSS.escape(entry.cat || 'appearance')}"]`);
    if (tab) tab.click();
    if (entry.field != null) {
      const pane = root.querySelector('[data-pane="appearance"]'), fld = pane && pane.querySelectorAll(':scope>.fld')[entry.field];
      if (!fld) return;
      fld.scrollIntoView({ block: 'center' });
      const control = fld.querySelector('button,a,input,select,textarea');
      if (control) control.focus({ preventScroll: true });
    }
  }
  /* goes to what was found, from `from` */
  function run(entry, from) {
    remember(entry.key);
    closeLayer(false);
    if (entry.kind === 'job' && !entry.el) { location.href = '/infra'; return; }
    if (entry.kind === 'app' || entry.kind === 'machine' || entry.kind === 'pool' || entry.kind === 'job') activate(entry.el, from);
    else if (entry.kind === 'group') { const b = $(`#pages [data-group="${CSS.escape(entry.key.slice(6))}"]`); SHELL.openGroup(entry.key.slice(6), b || from); }
    else if (entry.kind === 'setting') openSetting(entry, from);
    else action(entry.id, from);
  }

  /* ---------- actions the shell runs for the person (never on the lab) ---------- */
  const SHELL = window.paapeosShell = window.paapeosShell || {};
  function action(id, from) {
    if (id === 'theme-dark' || id === 'theme-light') return setTheme(id === 'theme-dark' ? 'dark' : 'light');
    if (id === 'theme-toggle') return setTheme(getComputedStyle(document.documentElement).getPropertyValue('--base').trim() === 'dark' ? 'light' : 'dark');
    if (id === 'classic') { location.href = '/overview'; return; }
    if (id === 'devices') { if (SHELL.openDevices) SHELL.openDevices(from); else location.href = '/sessions'; return; }
    if (id === 'approve') { if (SHELL.approve) SHELL.approve(from); else location.href = '/device'; return; }
    if (id === 'password') { if (SHELL.openPassword) SHELL.openPassword(from); else location.href = '/password'; return; }
    if (id === 'second-factor') { location.href = '/second-factor'; return; }
    if (id === 'sign-out') {
      if (SHELL.clearWindows) SHELL.clearWindows();
      const form = $('#control').content.querySelector('form[action="/logout"]');
      if (form) { const sent = form.cloneNode(true); sent.hidden = true; document.body.append(sent); sent.submit(); }
      return;
    }
    if (id === 'add-device' && SHELL.addDevice) return SHELL.addDevice(from);
    if (id === 'invite-user' && SHELL.inviteUser) return SHELL.inviteUser(from);
    if (id === 'edit' && SHELL.edit) return SHELL.edit(from);
    if (id === 'organize' && SHELL.organize) return SHELL.organize(from);
    if (id === 'settings' && SHELL.open && SHELL.open('settings', null, from)) return;
    if (id === 'services' && SHELL.open && SHELL.open('services', null, from)) return;
    if (id.startsWith('place:') && SHELL.open && SHELL.open(id, null, from)) return;
    if (id === 'settings') { location.href = '/shell#settings'; return; }
    if (id === 'services') { location.href = '/services'; return; }
    if (id.startsWith('place:')) { location.href = { 'place:task_form': '/pool/tasks/new', 'place:outbox': '/outbox', 'place:topology': '/infra/topology', 'place:programs': '/get', 'place:notifications': '/notifications' }[id] || '/pool/enrol'; return; }
  }

  /* two-step verification: its page when it is on; else the first step of turning it on, which changes something and is
     sent as a form of this page */
  SHELL.twoSteps = on => {
    if (on) { location.href = '/second-factor'; return; }
    const token = $('meta[name="csrf-token"]'), field = (name, value) => h('input', { type: 'hidden', name, value });
    const form = h('form', { method: 'post', action: '/second-factor', hidden: '' }, field('csrf', token ? token.content : ''), field('step', 'begin'), field('next', '/shell'));
    document.body.append(form);
    form.submit();
  };

  /* ---------- preferences: kept on the server, per person ---------- */
  let PREFS = DATA.prefs;
  async function savePrefs(change) {
    if (!DATA.kept) { toast(T.not_kept); return false; }
    const next = JSON.parse(JSON.stringify(PREFS));
    change(next);
    const r = await api('PUT', '/api/v1/shell/prefs', next).catch(() => null);
    if (!r || !r.ok) { toast((r && r.body && r.body.error) || T.saved_failed); return false; }
    PREFS = r.body;
    return true;
  }
  SHELL.savePrefs = savePrefs;
  SHELL.prefs = () => PREFS;
  function reloadTheme() {
    return new Promise(done => {
      const old = $('#theme-css');
      const link = h('link', { rel: 'stylesheet', href: '/shell/theme.css?v=' + Date.now() });
      link.addEventListener('load', () => { old.remove(); link.id = 'theme-css'; syncMotion(); done(); });
      link.addEventListener('error', done);
      old.after(link);
    });
  }
  SHELL.reloadTheme = reloadTheme;
  /* less motion was asked for, or nobody looks: every change is its last state at once */
  SHELL.calm = () => os.dataset.motion === 'none' || mqStill.matches || document.hidden;
  function syncMotion() {
    const m = getComputedStyle(document.documentElement).getPropertyValue('--motion').trim();
    /* a browser may run this before the theme is here: what the server wrote stands until then */
    if (!m) { addEventListener('load', syncMotion, { once: true }); return; }
    os.dataset.motion = mqStill.matches || SHELL.still ? 'none' : m;
    os.dataset.base = getComputedStyle(document.documentElement).getPropertyValue('--base').trim();
    /* the ring goes round the moon of one picture, in any of its lights; without it the state stays in the bar */
    os.toggleAttribute('data-moon', getComputedStyle(document.documentElement).getPropertyValue('--lit').trim() !== '');
    if (SHELL.dressed) SHELL.dressed();
  }
  mqStill.addEventListener('change', syncMotion);
  mqDark.addEventListener('change', syncMotion);
  /* light or dark: the picture by day, or the approved one */
  async function setTheme(base) {
    if (await savePrefs(p => { p.theme = base === 'light' ? 'clear' : 'cyberpunk'; })) await reloadTheme();
  }
  SHELL.setTheme = setTheme;
  SHELL.syncMotion = syncMotion;
  /* less motion on this device alone, from the control centre */
  try { SHELL.still = localStorage.getItem('paapeos.shell.still') === '1'; } catch (e) { }

  /* ---------- opening an app ---------- */
  /* the picture of an app in what was touched: what grows into the figure of its screen */
  const tileIn = el => el && (el.querySelector('.ic') || (el.closest('.group-entry') || el).querySelector('.ic, .wd-f'));
  function activate(el, from) {
    if (!el) return;
    const open = el.dataset.open || '';
    if (open === 'none') return; // a name and a state alone
    remember(el.dataset.key);
    if (open === 'devices') { if (SHELL.openDevices) SHELL.openDevices(from || el); else location.href = el.getAttribute('href'); return; }
    if (open === 'approve') { if (SHELL.approve) SHELL.approve(from || el); else location.href = el.getAttribute('href'); return; }
    if (open === 'page') { location.href = el.getAttribute('href'); return; }
    if (open === 'url') {
      if (el.dataset.stopped !== undefined) { openStopped(el, from); return; }
      window.open(el.getAttribute('href'), '_blank', 'noopener,noreferrer'); return;
    }
    if (SHELL.open && SHELL.open(open, el, from)) return;
    location.href = el.getAttribute('href');
  }

  /* ---------- what is stopped: said before a tab that would fail is opened ---------- */
  /* how long ago `since`, in seconds, was: "2 hr. ago" */
  function ago(since) {
    const seconds = Math.max(60, Date.now() / 1000 - since);
    const [unit, size] = seconds < 3600 ? ['minute', 60] : seconds < 86400 ? ['hour', 3600] : ['day', 86400];
    return new Intl.RelativeTimeFormat(DATA.lang, { style: 'short' }).format(-Math.floor(seconds / size), unit);
  }
  function openStopped(el, from) {
    const since = Number(el.dataset.stopped);
    const go = h('a', { class: 'btn acc wide', href: el.getAttribute('href'), target: '_blank', rel: 'noopener noreferrer' }, T.open_anyway);
    /* once the tab is open: a link taken off the page opens nothing */
    go.addEventListener('click', () => setTimeout(closeLayer));
    const said = h('p', { class: 'note', role: 'status' }, since ? T.stopped_when.replace('{when}', ago(since)) : T.is_stopped);
    const box = sheet('hb stop', el.dataset.name, h('div', {}, said, h('div', { class: 'acts' }, go)), from);
    box.focus({ preventScroll: true });
  }

  /* ---------- the state of the system in sentences, each with the hour it began, when it was told ---------- */
  function openHealth(from) {
    const box = sheet('hb', T.health, h('div', {}, $('#health').content.cloneNode(true)), from);
    const more = box.querySelector('.all');
    if (more) more.addEventListener('click', () => { const rest = $$('.hl[hidden]', box); rest.forEach(row => { row.hidden = false; }); more.remove(); rest[0].focus(); });
    (box.querySelector('a') || box).focus({ preventScroll: true });
    const rows = $$('.hl[data-title]', box);
    const fill = t => {
      const at = Date.parse(t.dateTime);
      t.textContent = (isNaN(at) ? T.when_unknown : T.since_when.replace('{when}', dayHour(at))).replace(/^[\s·]+/, '');
    };
    const times = () => $$('.hl time', box).forEach(fill);
    times();
    if (DATA.centre && rows.length) api('GET', '/api/v1/notifications?limit=50').then(r => {
      const last = matters((r.ok && r.body && r.body.notifications) || []).filter(m => m.to == null);
      for (const row of rows) {
        /* its source said when it began: that is when, whenever it was told */
        const time = row.querySelector('time');
        if (time.dateTime) continue;
        const titles = (row.dataset.titles || row.dataset.title || '').split('|');
        const one = last.find(m => titles.includes(m.n.event.title) && m.n.event.module === row.dataset.module);
        if (one) time.dateTime = new Date(one.from).toISOString();
      }
      times();
    }).catch(() => null);
  }

  /* ---------- system menu ---------- */
  function openMenu(from) {
    const box = layer('menu glass', $('#menu').content.cloneNode(true), from, { role: 'presentation' });
    const items = $$('[role="menuitem"]', box);
    box.addEventListener('keydown', e => {
      const i = items.indexOf(document.activeElement);
      if (e.key === 'ArrowDown') { e.preventDefault(); items[(i + 1) % items.length].focus(); }
      if (e.key === 'ArrowUp') { e.preventDefault(); items[(i - 1 + items.length) % items.length].focus(); }
    });
    box.querySelectorAll('[data-act]').forEach(b => b.addEventListener('click', () => { closeLayer(false); action(b.dataset.act, from); }));
    items[0].focus();
  }

  /* ---------- notification centre ---------- */
  let unread = 0;
  function eventText(n) {
    const e = n.event || {};
    switch (e.kind) {
      case 'health_changed': return `${e.subject}: ${T['health_' + e.to] || e.to}`;
      case 'action_ran': return `${e.action} ${e.target} · ${e.actor}`;
      case 'app_installed': return `${e.app} ${e.version} · ${e.actor}`;
      case 'app_updated': return `${e.app} ${e.from} → ${e.to}`;
      case 'app_removed': case 'app_state_changed': return `${e.app} · ${e.actor}`;
      case 'task_finished': {
        const words = { succeeded: T.task_finished, failed: T.task_failed, attempts_exhausted: T.task_failed }[e.state] || T.task_ended;
        return words.replace('{task}', e.task).replace('{state}', (T.task_states || {})[e.state] || e.state);
      }
      case 'attention_changed': return [e.title, e.detail].filter(Boolean).join(': ') + (e.over ? ` · ${T.over}` : '');
      case 'app_event': return `${e.app}: ${e.text || e.event}`;
      case 'request_changed': return ((T.requests || {})[e.state] || '{title} · ' + e.state).replace('{title}', e.title);
      case 'device_moved': return (T.device_moved || '{device}').replace('{device}', e.device);
      case 'message': return e.subject || e.text || '';
      case 'device_admitted': case 'device_asking': return e.text || e.subject || '';
      case 'password_changed':
      case 'second_factor_changed': return `${e.subject}. ${e.text}`;
      default: return e.kind || '';
    }
  }
  /* the hour of a moment of the last day, else its date */
  const DAY = 864e5;
  const hour = at => (Date.now() - at < DAY ? fmt(new Date(at)) : new Date(at).toLocaleDateString(DATA.lang, { day: 'numeric', month: 'short' }));
  /* a moment as today/yesterday and the local hour, else its day, month and hour, in the reader's language and zone */
  function dayHour(at) {
    const d = new Date(at), t = fmt(d), lang = DATA.lang;
    const today = new Date(), yesterday = new Date();
    yesterday.setDate(today.getDate() - 1);
    const rel = new Intl.RelativeTimeFormat(lang, { numeric: 'auto' });
    if (d.toDateString() === today.toDateString()) return rel.format(0, 'day') + ' ' + t;
    if (d.toDateString() === yesterday.toDateString()) return rel.format(-1, 'day') + ' ' + t;
    return new Intl.DateTimeFormat(lang, { day: 'numeric', month: 'short' }).format(d) + ' ' + t;
  }
  /* how a notice leaves what it is about: well, or in a state that lasts until a later one; null when it is of a moment */
  const leaves = e => (e.kind === 'health_changed' ? e.to : e.kind === 'attention_changed' ? (e.over ? 'up' : e.severity) : null);
  /* the notices, newest first, as matters: each from when it began to when it was over; the notices of one matter are one */
  function matters(all) {
    const open = new Map(), out = [];
    for (const n of all) {
      const e = n.event || {}, at = Date.parse(e.at), state = leaves(e);
      if (!state) { out.push({ n, state: needs(e) ? 'degraded' : null, from: at, to: at }); continue; }
      const key = e.kind + ' ' + (e.key || e.subject), later = open.get(key);
      if (later && state !== 'up') { later.from = at; continue; }
      const one = { n, state, from: at, to: state === 'up' ? at : null };
      open.set(key, one); out.push(one);
    }
    return out;
  }
  /* the last 24 hours, now at the right, and the stretch of a matter in them */
  function dayLine(m) {
    const now = Date.now(), to = m.to == null ? now : m.to;
    if (!(now - to < DAY)) return null;
    const x = at => Math.max(0, 100 - (now - at) / DAY * 100);
    const span = h('i', { class: m.to == null ? 'd-' + m.state : 'd-past' });
    span.style.left = x(m.from) + '%'; span.style.width = Math.max(0, x(to) - x(m.from)) + '%';
    return h('span', { class: 'day24', 'aria-hidden': 'true' }, span, m.to == null ? h('u') : null);
  }
  /* an icon that opens something: on the page, or in what is folded away in it */
  const tile = open => { const q = `[data-open="${CSS.escape(open)}"]`; return $(q) || $$('template').map(t => t.content.querySelector(q)).find(Boolean); };
  /* where a notice leads, or null when it leads nowhere */
  function leads(e) {
    const place = SHELL.go;
    if (!place) return null;
    if (e.place && e.place.kind !== 'unknown') return from => place(e.place, from);
    const section = app => { const el = app && tile('section:' + app); return el ? from => SHELL.open('section:' + app, el, from) : null; };
    if (e.kind === 'device_asking' && e.over) return null;
    if (e.kind === 'device_asking') return () => (SHELL.answer ? SHELL.answer(e.request) : location.assign('/device' + (e.request ? '?code=' + encodeURIComponent(e.request) : '')));
    if (e.kind === 'request_changed') return from => place({ kind: 'media_requests' }, from);
    if (e.kind === 'device_moved') return from => place({ kind: 'network', tab: 'map' }, from);
    if (e.kind === 'task_finished') return from => place({ kind: 'task', task: e.task }, from);
    if (e.kind === 'health_changed') {
      const subject = String(e.subject || '');
      if (subject.startsWith('app:')) return section(subject.slice(4));
      return document.getElementById('svc-' + subject) ? from => SHELL.open('service:' + subject, null, from) : null;
    }
    if (e.kind === 'attention_changed') return tile('module:' + e.module) ? from => place({ kind: 'module', module: e.module }, from) : null;
    return String(e.kind).startsWith('app_') ? section(e.app) : null;
  }
  /* what needs somebody is marked with more than a dot */
  const needs = e => (e.kind === 'attention_changed' && !e.over) || (e.kind === 'health_changed' && (e.to === 'down' || e.to === 'degraded')) || (e.kind === 'task_finished' && e.state !== 'succeeded' && e.state !== 'cancelled') || (e.kind === 'request_changed' && ['stuck', 'declined', 'failed'].includes(e.state)) || (e.kind === 'device_asking' && !e.over);
  const clientOf = from => { const text = String(from || ''); return text.startsWith('unknown, through ') ? '' : text.split(' (via ')[0]; };
  function eventDetail(e) {
    if (e.kind === 'device_asking' || e.kind === 'password_changed' || e.kind === 'second_factor_changed') {
      const from = clientOf(e.from);
      return from ? T.from.replace('{from}', from) : '';
    }
    if (e.kind === 'device_admitted' && e.person == null && e.by) {
      const from = clientOf(e.from);
      return (from ? T.admitted_detail.replace('{by}', e.by).replace('{from}', from) : T.admitted_detail_no_from.replace('{by}', e.by));
    }
    return '';
  }
  function notice(m, opener) {
    const n = m.n, e = n.event || {}, go = leads(e), at = m.to == null ? m.from : m.to;
    const said = { down: T.stopped, degraded: T.needs, up: leaves(e) ? T.solved : null }[m.state];
    const detail = eventDetail(e);
    const extra = [detail, e.kind === 'device_asking' && e.over ? (T.expired || '') : ''].filter(Boolean).join(' \u00b7 ');
    const acts = [];
    if (e.kind === 'device_asking' && !e.over && e.request) {
      const yes = h('button', { class: 'dv-in', type: 'button' }, T.approve);
      yes.addEventListener('click', ev => { ev.stopPropagation(); closeLayer(false); if (SHELL.answer) SHELL.answer(e.request); else location.assign('/device?code=' + encodeURIComponent(e.request)); });
      const no = h('button', { class: 'dv-in', type: 'button' }, T.refuse);
      no.addEventListener('click', async ev => {
        ev.stopPropagation(); no.disabled = true;
        const r = await api('POST', '/api/v1/device/requests/' + encodeURIComponent(e.request), { refuse: true }, 20000).catch(() => null);
        if (r && r.ok) { no.closest('.n').remove(); S.toast(T.removed); }
        else { no.disabled = false; S.toast(S.wrong(r)); }
      });
      acts.push(yes, no);
    }
    if (e.kind === 'device_admitted' && e.person == null && e.approval) {
      const notMe = h('button', { class: 'dv-in', type: 'button' }, T.not_me);
      notMe.addEventListener('click', async ev => {
        ev.stopPropagation(); notMe.disabled = true;
        const r = await api('POST', '/api/v1/device/approvals/' + encodeURIComponent(e.approval) + '/undo', {}, 20000).catch(() => null);
        if (r && r.ok) location.assign('/sessions');
        else { notMe.disabled = false; S.toast(S.wrong(r)); }
      });
      acts.push(notMe);
    } else if (e.kind === 'device_admitted' && kept().approvals.some(a => a.id === e.approval)) {
      acts.push(takeBack(T.undo, () => SHELL.undo(e.approval), eventText(n)));
    }
    const clickable = !!go && !acts.length;
    const row = h(clickable ? 'button' : 'div', { class: 'n' + (n.read ? '' : ' unread'), type: clickable ? 'button' : null },
      h('span', { class: 'mk' }, m.state ? markIcon(m.state) : null, said ? h('span', { class: 'vh' }, said) : null),
      h('span', { class: 'tx' }, eventText(n), extra ? h('small', {}, extra) : null), h('time', { datetime: e.at }, isNaN(at) ? '' : showAt(new Date(at), Date.now())), dayLine(m));
    for (const b of acts) row.append(b);
    if (clickable) row.addEventListener('click', () => {
      /* what opens takes the panel's place in history: one back closes it */
      SHELL.carry = !!LY && LY.step && phone();
      closeLayer(false, SHELL.carry);
      go(opener);
      if (SHELL.carry) { SHELL.carry = false; if (SHELL.dropStep) SHELL.dropStep(); }
    });
    return row;
  }
  /* what of other devices and people may still be taken back: an approval of the last day, an
     invitation that waits */
  const kept = () => (SHELL.waiting ? SHELL.waiting() : { approvals: [], invitations: [] });
  function takeBack(text, go, what) {
    const b = h('button', { class: 'dv-in', type: 'button', 'aria-label': what ? T.undo_what.replace('{what}', what) : null }, text);
    b.addEventListener('click', async () => { b.disabled = true; if (await go()) { const row = b.closest('.n'); b.remove(); if (row) row.classList.add('past'); } else b.disabled = false; });
    return b;
  }
  function keptRows(all) {
    const told = new Set(all.map(n => (n.event || {}).approval));
    const row = (title, text, act) => h('div', { class: 'n' }, h('span', { class: 'mk', 'aria-hidden': 'true' }), h('span', { class: 'tx' }, title, h('small', {}, text)), act);
    return [...kept().invitations.map(i => row(i.title, i.terms, takeBack(T.invite_cancel, () => SHELL.cancel(i.id)))),
      ...kept().approvals.filter(a => a.mine && !told.has(a.id)).map(a => row(T.approved, a.line, takeBack(T.undo, () => SHELL.undo(a.id), `${T.approved}, ${a.line}`)))];
  }
  function lineIcon(d) {
    const s = document.createElementNS(svgNS, 'svg');
    for (const [k, v] of Object.entries({ viewBox: '0 0 24 24', fill: 'none', stroke: 'currentColor', 'stroke-width': '2', 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true' })) s.setAttribute(k, v);
    const p = document.createElementNS(svgNS, 'path'); p.setAttribute('d', d); s.append(p);
    return s;
  }
  async function openBell(from) {
    const list = h('div', { class: 'nl' }, h('p', { class: 'none' }, T.loading));
    const choose = h('button', { class: 'lnk' }, T.choose_notices);
    /* where what to be told of is chosen: with the settings of the house, for who has them; else among their own notices */
    choose.addEventListener('click', () => {
      closeLayer(false);
      if (document.querySelector('#settings')?.content.querySelector('.sb[data-place="comms"]')) openSetting({ place: 'comms' }, from);
      else action('place:notifications', from);
    });
    const box = sheet('nts', $('#b-bell').getAttribute('aria-label'), h('div', {}, list, T.its_own ? h('p', { class: 'none' }, T.its_own) : null, choose), from, true);
    box.focus({ preventScroll: true });
    /* the notices of one kind of thing are one group: its name, how many, and one press that clears them all. The
       newest is in sight; the others open under it */
    const groupOf = e => { const G = T.notice_groups || {}; return G[e.kind] || G.unknown || { group: 'other', name: '' }; };
    const opened = new Set();
    let fresh = false;
    const nothing = () => { if (!list.childElementCount) list.append(h('p', { class: 'none' }, T.nothing_new)); };
    function group(g, items) {
      const many = items.length > 1, id = 'ng-' + g.group;
      const rest = h('div', { class: 'ngr', id, hidden: !opened.has(g.group) }, items.slice(1, 30).map(m => notice(m, from)));
      const name = [h('b', {}, g.name), many ? h('span', { class: 'ngn', 'aria-hidden': 'true' }, String(items.length)) : null, many ? lineIcon('m6 9 6 6 6-6') : null];
      const title = many ? h('button', { class: 'ngt', type: 'button', 'aria-expanded': String(opened.has(g.group)), 'aria-controls': id, 'aria-label': T.notice_count.replace('{group}', g.name).replace('{count}', items.length) }, name) : h('span', { class: 'ngt' }, name);
      if (many) title.addEventListener('click', () => {
        const on = rest.hidden;
        rest.hidden = !on; title.setAttribute('aria-expanded', String(on));
        if (on) opened.add(g.group); else opened.delete(g.group);
      });
      const clear = h('button', { class: 'dv-in ngc', type: 'button', 'aria-label': T.notice_clear_group.replace('{group}', g.name) }, T.notice_clear);
      const el = h('section', { class: 'ng' + (items.some(m => !m.n.read) ? ' unread' : '') }, h('div', { class: 'ngh' }, title, clear), notice(items[0], from), rest);
      clear.addEventListener('click', async () => {
        clear.disabled = true;
        const r = await api('POST', '/api/v1/commands', { command: { action: 'call', id: 'notifications_clear', arguments: { group: g.group } }, fields: {} }, 20000).catch(() => null);
        if (r && r.ok) { el.remove(); S.toast(T.notice_cleared); nothing(); const next = $('.ngc', list) || choose; next.focus(); }
        else { clear.disabled = false; S.toast(wrong(r)); }
      });
      return el;
    }
    async function load() {
      const r = await api('GET', '/api/v1/notifications?limit=200').catch(() => null);
      list.replaceChildren();
      if (!r || !r.ok) { list.append(h('p', { class: 'none' }, r && r.status === 404 ? T.no_centre : wrong(r))); return; }
      const all = (r.body.notifications || []);
      fresh = all.some(n => !n.read);
      list.append(...keptRows(all));
      const groups = [];
      for (const m of matters(all)) {
        const g = groupOf(m.n.event || {});
        let one = groups.find(x => x.g.group === g.group);
        if (!one) groups.push(one = { g, items: [] });
        one.items.push(m);
      }
      list.append(...groups.map(one => group(one.g, one.items)));
      nothing();
    }
    await load();
    seen(fresh);
  }
  /* what was shown is no longer new: `some` of it was, as the list said, before this page had counted any */
  function seen(some) { if (unread || some) { api('POST', '/api/v1/notifications/read', {}).catch(() => null); unread = 0; bellDot(); } }
  SHELL.seen = seen;
  function bellDot() { const d = $('#b-bell .dot'); if (d) d.hidden = !unread; }

  /* ---------- staying current: health and notifications; "no data since HH:MM" when the server is silent ---------- */
  let lastOk = Date.now(), quiet = false;
  async function poll() {
    let apart = false;
    const none = e => { apart = apart || !!e.client; return null; };
    const [n, o] = await Promise.all([
      DATA.centre ? api('GET', '/api/v1/notifications?unread=true&limit=1').catch(none) : null,
      // A member does not read the lab's health: whether the server
      // answers is all their shell asks.
      api('GET', DATA.lab ? '/api/v1/overview' : '/api/v1/whoami').catch(none),
    ]);
    /* the server answers, and no longer knows this device: what is on the screen is old, and stays so until somebody signs in */
    const ended = [n, o].some(r => r && r.status === 401);
    const alive = !ended && ((n && n.status < 500) || (o && (DATA.lab ? o.ok : o.status < 500)));
    if (!alive) {
      if (!quiet) { quiet = true; os.dataset.health = 'unknown'; }
      const off = $('#offline');
      if (ended) off.replaceChildren(T.signed_out + ' ', h('a', { href: '/login?next=/shell&why=ended' }, T.sign_in));
      else {
        /* the device has a network and the server, or what stands before it, gave no answer of its own. An application that
           did not reach it cannot tell why: away from home, or without a network, nothing restarts. */
        const restarting = !apart && navigator.onLine && (!o || (o.status >= 502 && o.status <= 504));
        off.textContent = (restarting ? T.restarting + ' ' : '') + T.no_data_since.replace('{time}', fmt(new Date(lastOk)));
      }
      off.hidden = false;
      os.classList.add('quiet');
      healthIcon('unknown');
      return;
    }
    lastOk = Date.now();
    if (quiet) { quiet = false; $('#offline').hidden = true; os.classList.remove('quiet'); }
    if (n && n.ok && n.body) { const before = unread; unread = n.body.unread || 0; bellDot(); if (unread > before && SHELL.look) SHELL.look(); }
    const seen = (DATA.lab && o && o.ok && o.body) || {};
    if (seen.health) healthIcon(seen.health);
    machines = ready(seen.machines);
    await current(JSON.stringify(seen.attention || []));
  }
  /* the ring is drawn again when a state changed, and with it the tiles, the small dials and the sentences:
     once nothing is open over them */
  let ringed = null, drawn = null;
  async function current(attention) {
    if (document.hidden) return;
    const r = await fetch('/shell/figure?home=ring', { credentials: 'same-origin' }).catch(() => null);
    const text = r && r.ok ? await r.text() : null;
    if (!text) return;
    if (text !== ringed) {
      const fresh = new DOMParser().parseFromString(text, 'image/svg+xml').querySelector('.desenho'), ring = $('#ring');
      if (!fresh) return;
      const before = ringed; ringed = text;
      if (before) fresh.classList.add('fresh');
      ring.querySelector('.desenho').replaceWith(document.adoptNode(fresh));
      ring.setAttribute('aria-label', new DOMParser().parseFromString(text, 'image/svg+xml').documentElement.getAttribute('aria-label'));
    }
    const now = text + attention;
    if (drawn == null) drawn = now;
    if (drawn === now || LY || !SHELL.redraw || SHELL.editing()) return;
    drawn = now;
    await SHELL.redraw();
  }
  const make = (tag, attrs) => { const el = document.createElementNS(svgNS, tag); for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v); return el; };
  /* the mark of a state: its shape says it, its colour says it again */
  const shapes = state => ({
    degraded: [make('path', { class: 'hw', d: 'M12 4 2.8 19.6h18.4z' }), make('path', { class: 'hi', d: 'M12 9.8v4.4m0 2.9v.1' })],
    down: [make('circle', { class: 'hx', cx: 12, cy: 12, r: 9.6 }), make('path', { class: 'hi', d: 'm8.6 8.6 6.8 6.8M15.4 8.6l-6.8 6.8' })],
    unknown: [make('circle', { class: 'hn', cx: 12, cy: 12, r: 8.4 })],
  }[state] || [make('circle', { class: 'ho', cx: 12, cy: 12, r: 8.4 }), make('path', { class: 'ho', d: 'm8.4 12.3 2.5 2.5 4.7-5' })]);
  function markIcon(state) { const svg = make('svg', { viewBox: '0 0 24 24', class: 'hg', 'aria-hidden': 'true' }); svg.append(...shapes(state)); return svg; }
  function healthIcon(state) {
    if (os.dataset.health === state && !quiet) return;
    os.dataset.health = state;
    const b = $('#b-health');
    b.querySelector('svg').replaceChildren(...shapes(state));
    b.setAttribute('aria-label', T.health + ': ' + (T['health_' + state] || state));
  }
  /* a state by its shape, in a box of 24 */
  const signOf = shapes;
  setInterval(poll, 30000);
  setTimeout(poll, 800);
  /* the event log: anything new refreshes the indicator and the bell at once */
  let cursor = null;
  async function events() {
    const r = await api('GET', '/api/v1/events?limit=20' + (cursor == null ? '' : '&after=' + cursor)).catch(() => null);
    if (r && r.ok && r.body) {
      const fresh = cursor != null && (r.body.events || []).length > 0;
      cursor = r.body.next;
      if (fresh) poll();
    }
  }
  if (DATA.lab) { setInterval(events, 10000); events(); }

  /* ---------- pages and dots ---------- */
  const pages = $('#pages');
  /* a short telephone has room for four groups: the same ones, in the same order, on pages of four. Each
     remembers the page the person gave it (its data-p), which is what is kept */
  function pack() {
    const of = $$('.pg', pages), entries = $$('.group-entry', pages);
    if (!pages.querySelector('[data-p]')) of.forEach((pg, i) => $$('.group-entry', pg).forEach(g => { g.dataset.p = i; }));
    const want = [];
    entries.forEach((g, i) => { const at = mqShort.matches ? Math.floor(i / 4) : +g.dataset.p; (want[at] = want[at] || []).push(g); });
    const full = want.filter(Boolean);
    if (!full.length || (full.length === of.length && full.every((list, i) => list.every(g => g.parentElement === of[i])))) return;
    pages.replaceChildren(...full.map((list, i) => { const pg = h('section', { class: 'pg', 'aria-label': T.page.replace('{n}', i + 1) }); pg.append(...list); return pg; }));
  }
  function drawDots() {
    pack();
    const dots = $('#dots'), n = $$('.pg', pages).length;
    dots.replaceChildren();
    if (n < 2) return;
    for (let i = 0; i < n; i++) {
      const b = h('button', { 'aria-label': T.page.replace('{n}', i + 1) }, h('i'));
      b.addEventListener('click', () => pages.scrollTo({ left: i * pages.clientWidth }));
      dots.append(b);
    }
    markDot();
  }
  function markDot() { const i = Math.round(pages.scrollLeft / (pages.clientWidth || 1)); $$('#dots button').forEach((b, k) => b.setAttribute('aria-current', String(k === i))); }
  pages.addEventListener('scroll', () => requestAnimationFrame(markDot), { passive: true });
  /* on a desktop the wheel turns the pages, one at a time */
  let turned = 0;
  pages.addEventListener('wheel', e => {
    if (phone() || Math.abs(e.deltaY) <= Math.abs(e.deltaX) || $$('.pg', pages).length < 2) return;
    e.preventDefault();
    if (Date.now() - turned < 450) return;
    turned = Date.now();
    pages.scrollBy({ left: Math.sign(e.deltaY) * pages.clientWidth });
  }, { passive: false });

  mqShort.addEventListener('change', drawDots);

  /* ---------- the one hint of the first run ---------- */
  const HINT = 'paapeos.shell.hint';
  try { if (!localStorage.getItem(HINT) && $('#pages [data-group]')) { const hint = $('#hint'); if (mqPhone.matches) hint.textContent = hint.dataset.phone; hint.hidden = false; } } catch (e) { }
  const dropHint = () => { if (!$('#hint').hidden) { $('#hint').hidden = true; try { localStorage.setItem(HINT, '1'); } catch (e) { } } };

  /* ---------- events ---------- */
  os.addEventListener('click', e => {
    const t = e.target;
    const group = t.closest('[data-group]');
    const sys = t.closest('[data-sys]');
    const app = t.closest('a[data-open]');
    if (SHELL.editing && SHELL.editing() && SHELL.editClick && SHELL.editClick(e)) return;
    if (group && !t.closest('.ly')) { e.preventDefault(); dropHint(); SHELL.openGroup(group.dataset.group, group); return; }
    if (sys) { e.preventDefault(); dropHint(); if (sys.dataset.sys === 'launcher') openLauncher(sys); else openSearch(sys); return; }
    if (app) {
      if (e.ctrlKey || e.metaKey || e.shiftKey || e.button || app.dataset.open === 'page') return;
      e.preventDefault(); dropHint();
      if (app.dataset.open === 'none') return;
      const go = () => {
        const from = LY ? LY.opener : app;
        /* what a group opened goes back to it */
        SHELL.within = LY && LY.group;
        if (app.dataset.open !== 'url' && LY) {
          /* the app takes the layer's place in history: one back closes it */
          SHELL.carry = LY.step && phone();
          closeLayer(false, SHELL.carry);
        }
        activate(app, from || app);
        SHELL.within = null;
        if (SHELL.carry) { SHELL.carry = false; if (SHELL.dropStep) SHELL.dropStep(); }
      };
      if (/^(module|app|network):/.test(app.dataset.open)) SHELL.passage(tileIn(app), go); else go();
      return;
    }
  });
  $('#b-brand').addEventListener('click', e => openMenu(e.currentTarget));
  for (const b of [$('#b-health'), $('#ring')]) b.addEventListener('click', () => openHealth(b));
  $('#ring').addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openHealth($('#ring')); } });
  if ($('#b-bell')) $('#b-bell').addEventListener('click', e => openBell(e.currentTarget));
  document.addEventListener('keydown', e => {
    trap(e);
    /* a layer that came by itself took no focus: it leaves the key to the window that has it, or that is in front
       while nothing has it, as when its next screen is being read */
    const held = document.activeElement, nowhere = !held || held === document.body;
    const own = LY && !(LY.still && ($('#wins').contains(held) || (nowhere && $('#wins>.on:not([hidden])'))));
    if (e.key === 'Escape') { if (own) { e.preventDefault(); closeLayer(); } else if (SHELL.escape) SHELL.escape(e); return; }
    const typing = /^(input|textarea|select)$/i.test((document.activeElement || {}).tagName || '') || (document.activeElement || {}).isContentEditable;
    const search = $('#dock [data-sys="search"]');
    if ((e.key === 'k' || e.key === 'K') && (e.ctrlKey || e.metaKey)) { e.preventDefault(); openSearch(search); }
    else if (e.key === '/' && !typing && !LY) { e.preventDefault(); openSearch(search); }
  });
  /* ---------- phone gestures: swipe up for All apps, pull the bar down for notifications,
     pull the wallpaper down for search; the system's back closes what is on top ---------- */
  /* one finger, from where it came down: `move` and `end` are told how far it went. Taken away by the
     browser, it went nowhere. */
  function finger(e, end, move) {
    const { clientX: x, clientY: y } = e.touches[0], off = new AbortController();
    const on = (kind, does) => e.target.addEventListener(kind, ev => { const t = ev.changedTouches[0]; does(t.clientX - x, t.clientY - y); }, { passive: true, signal: off.signal });
    if (move) on('touchmove', move);
    on('touchend', (dx, dy) => { off.abort(); end(dx, dy); });
    on('touchcancel', () => { off.abort(); end(0, 0); });
  }
  function swipe(el, handlers, far = 60) {
    el.addEventListener('touchstart', e => finger(e, (dx, dy) => {
      if (!phone() || Math.abs(dy) < far || Math.abs(dy) < Math.abs(dx) * 1.4) return;
      if (dy < 0 && handlers.up) handlers.up(); else if (dy > 0 && handlers.down) handlers.down();
    }), { passive: true });
  }
  /* a sheet goes with the finger on its handle, and away past 70 px: down from the foot, up from the top */
  function pull(handle, sheet, close) {
    handle.addEventListener('touchstart', e => {
      const way = handle.closest('.from-top') ? -1 : 1;
      const down = dy => `translateY(${way * Math.max(0, dy * way)}px)`;
      finger(e, (dx, dy) => {
        const far = dy * way > 70;
        sheet.style.transform = '';
        if (SHELL.calm()) { if (far) close(); return; }
        if (dy * way <= 0) return;
        const gone = sheet.animate([{ transform: down(dy) }, { transform: far ? `translateY(${way * 100}%)` : 'none' }], { duration: 200, easing: far ? 'ease-in' : 'ease-out', fill: far ? 'forwards' : 'none' });
        if (far) gone.onfinish = () => { if (sheet.isConnected) close(); setTimeout(() => gone.cancel(), 250); };
      }, (dx, dy) => { sheet.style.transform = down(dy); });
    }, { passive: true });
  }
  swipe($('#dock'), { up: () => openLauncher($('#dock [data-sys="launcher"]')) });
  /* the wallpaper, bare, under the ring round the moon or under the groups */
  for (const ground of [$('#wall'), $('#ring'), $('#workspace')]) swipe(ground, { up: () => openLauncher($('#dock [data-sys="launcher"]')), down: () => openSearch($('#dock [data-sys="search"]')) });
  if ($('#b-bell')) swipe($('#bar'), { down: () => openBell($('#b-bell')) }, 40);
  /* back: each layer, window or sheet opened is one step of the browser's history. The browser goes back in its own
     time: a step made meanwhile would be counted from where it still stands, and the next way back would leave the
     page. So `depth` is what is open, `at` where the history stands (each step says its number, and which load of the
     page made it: those of an earlier one lead to nothing here), and one follows the other, a move at a time. */
  const load = Date.now(), stepOf = state => (state && state.load === load && state.shell) || 0;
  let depth = 0, at = 0, moving = false;
  const settle = () => {
    if (moving) return;
    while (at < depth) { at++; history.pushState({ shell: at, load }, ''); }
    if (at > depth) { moving = true; history.go(depth - at); }
  };
  SHELL.pushStep = () => { depth++; settle(); };
  SHELL.dropStep = (n = 1) => { depth -= Math.min(n, depth); settle(); };
  addEventListener('popstate', e => {
    const ours = moving;
    moving = false;
    at = stepOf(e.state);
    // Our own way back has ended; or somebody went forward, where nothing is.
    if (ours || at > depth) { settle(); return; }
    depth = at;
    if (LY) { closeLayer(true, true); return; }
    if (SHELL.back) SHELL.back(e.hasUAVisualTransition);
  });
  // Kept whole by the browser while another page was open: no move is under way.
  addEventListener('pageshow', e => { if (e.persisted) { moving = false; at = stepOf(history.state); } });
  // Come back to from another page, this load stands on a step of an earlier one, and nothing of that one is open: it
  // goes to the first, or each step under it would be a way back that does nothing.
  const left = (history.state && history.state.load !== load && history.state.shell) || 0;
  if (left) { moving = true; history.go(-left); }

  Object.assign(SHELL, { finger, pull, untip, tileIn, lineIcon, signOf, drawDots, h, api, layer, closeLayer, layered: () => !!LY, toast, say, glyph, activate, action, openGroup, openSearch, openLauncher, index, score, norm, run, readPools, actionIcon, phone, DATA, T, $, $$, csrf, bearer, fmt, poll, failure, wrong, readFailures, failures: () => failures, grid });
  /* the home's groups are one grid: a card, or an arrow straight into its section. */
  const homeGrid = grid($('#pages'), () => $$('#pages .group-entry > .hi'), { also: () => $$('#pages .open-section') });
  SHELL.syncGrids = () => homeGrid.sync();
  fit();
  syncMotion();
})();

/* ---------- windows (desktop) and full-screen apps (phone), drawn from the API ----------
   A module's screen comes from /api/v1/ui/{module}, a place from /api/v1/ui/open,
   a command runs through /api/v1/commands. Blocks are drawn with text nodes only. */
(() => {
  const S = window.paapeosShell;
  if (!S || !S.h) return;
  const { h, api, $, $$, T } = S;
  const os = $('#os');
  const W = new Map();
  let Z = 20, made = 0;

  /* ---------- what is open stays on this browser, for the session that is here; a form with a password or a code is
     never kept, and no more than six windows are restored ---------- */
  const SAVED = 'paapeos.shell.windows', LIMIT = 6;
  const storeKey = () => S.csrf ? SAVED + '.' + S.csrf : S.bearer ? SAVED : null;
  let restoring = false, saving = null;
  const sensitive = win => {
    const node = win.el;
    if (!node || node.dataset.secret || node.querySelector('.secret,[data-secret]')) return true;
    for (const form of node.querySelectorAll('form')) {
      if (form.querySelector('input[type="password"],input[autocomplete="current-password"],input[autocomplete="new-password"],input[autocomplete="one-time-code"],textarea[autocomplete="one-time-code"]')) return true;
      for (const field of form.querySelectorAll('input:not([type="hidden"]),textarea,select')) {
        const label = field.id && node.querySelector(`label[for="${CSS.escape(field.id)}"]`);
        const words = [field.name, field.id, field.getAttribute('aria-label'), field.getAttribute('autocomplete'), field.getAttribute('placeholder'), label ? label.textContent : ''].filter(Boolean).join(' ').toLowerCase();
        if (/(password|passwd|senha|contrase\u00f1a|contrasena|one[- ]?time|otp|secret|token|code|c\u00f3digo|codigo|pin|2fa)/.test(words)) return true;
      }
    }
    return false;
  };
  function saveWindows() {
    if (restoring || (S.phone && S.phone())) return;
    const key = storeKey();
    if (!key) return;
    const list = [...W.values()].filter(win => win.reopen && !sensitive(win))
      .sort((a, b) => (+a.el.style.zIndex || 0) - (+b.el.style.zIndex || 0)).slice(-LIMIT).map(win => {
        const place = win.el.dataset.place || null;
        const one = { key: win.key, reopen: win.reopen, place, hidden: !!win.el.hidden };
        if (place === 'free' && win.loose) {
          const { left, top, width, height } = win.loose;
          if ([left, top, width, height].every(Number.isFinite)) one.box = { left, top, width, height };
        }
        return one;
      });
    try {
      if (list.length) localStorage.setItem(key, JSON.stringify(list));
      else localStorage.removeItem(key);
    } catch (e) { }
  }
  function queueSave() {
    if (restoring) return;
    clearTimeout(saving);
    saving = setTimeout(saveWindows, 120);
  }
  function forgetWindows() {
    try {
      for (let i = localStorage.length - 1; i >= 0; i--) {
        const key = localStorage.key(i);
        if (key === SAVED || (key && key.startsWith(SAVED + '.'))) localStorage.removeItem(key);
      }
    } catch (e) { }
  }
  S.clearWindows = forgetWindows;
  /* a place this page still has: the menu, the home, a tool or an action; one gone is skipped in silence */
  function knownOpen(open) {
    if (open === 'settings') return !!$('#settings');
    if (open === 'services') return !!$('#services');
    if (open.startsWith('service:')) return !!document.getElementById('svc-' + open.slice(8));
    if (S.DATA.actions.some(a => a.id === open)) return true;
    if (/^network:/.test(open)) {
      const tab = open.slice(8);
      return !!S.DATA.lab && (tab === 'map' || Object.values(S.DATA.network).includes(tab));
    }
    const has = root => [...root.querySelectorAll('[data-open]')].some(el => el.dataset.open === open);
    return has(document) || $$('template').some(t => has(t.content));
  }
  const TARGETS = new Set(['task', 'task_form', 'enrolment_form', 'studio', 'network_filter', 'network_access', 'network_firewall', 'updates_item', 'conversation', 'study_deck', 'study_deck_manage', 'study_card', 'study_review', 'folder', 'file', 'game_library', 'converter', 'game_send', 'game_play', 'file_search', 'updates', 'outbox', 'notifications', 'settings', 'programs', 'security_service', 'project', 'media_home', 'media_library', 'media_title', 'trust', 'topology', 'media_requests', 'media_ask', 'media_wanted', 'machine', 'workload', 'checks']);
  const appHere = app => {
    const own = el => el.dataset.key === 'app:' + app || (el.dataset.open || '').startsWith('app:' + app + '/');
    return [...document.querySelectorAll('[data-key],[data-open]')].some(own) || $$('template').some(t => [...t.content.querySelectorAll('[data-key],[data-open]')].some(own));
  };
  function knownTarget(target) {
    if (!target || typeof target !== 'object' || typeof target.kind !== 'string') return false;
    if (target.kind === 'module') return typeof target.module === 'string' && knownOpen('module:' + target.module);
    if (target.kind === 'app_screen') return typeof target.app === 'string' && appHere(target.app);
    if (target.kind === 'network') return knownOpen('network:' + (target.tab || 'map'));
    if (target.kind === 'settings') {
      if (!$('#settings')) return false;
      if (target.part == null) return true;
      return typeof target.part === 'string' && !!document.querySelector(`#settings [data-place="${CSS.escape(target.part)}"], #settings [data-cat="${CSS.escape(target.part)}"]`);
    }
    return TARGETS.has(target.kind);
  }
  function restoreWindows() {
    if (S.phone && S.phone()) return;
    const key = storeKey();
    try {
      for (let i = localStorage.length - 1; i >= 0; i--) {
        const other = localStorage.key(i);
        if (other && (other === SAVED || other.startsWith(SAVED + '.')) && other !== key) localStorage.removeItem(other);
      }
    } catch (e) { }
    if (!key) return;
    let list = null;
    try { list = JSON.parse(localStorage.getItem(key)); } catch (e) { }
    if (!Array.isArray(list) || !list.length) return;
    restoring = true;
    const made = [], used = new Set();
    try {
      for (const item of list) {
        if (made.length >= LIMIT) break;
        if (!item || typeof item !== 'object' || typeof item.key !== 'string' || !item.reopen || typeof item.reopen !== 'object') continue;
        const reopen = item.reopen, open = typeof reopen.open === 'string';
        if (!open && !(reopen.target && typeof reopen.target === 'object')) continue;
        if (open ? !knownOpen(reopen.open) : !knownTarget(reopen.target)) continue;
        const before = new Set(W.keys());
        try {
          if (reopen.open === 'section:files') S.openFiles(reopen.files || null, null);
          else if (open) S.open(reopen.open, null, null);
          else S.go(reopen.target, null);
        } catch (e) { continue; }
        const win = W.get(item.key) || [...W.values()].find(w => !before.has(w.key));
        if (!win || used.has(win.key)) continue;
        used.add(win.key);
        const place = ['left', 'right', 'full', 'free'].includes(item.place) ? item.place : null;
        const box = place === 'free' && item.box && ['left', 'top', 'width', 'height'].every(k => Number.isFinite(item.box[k])) ? item.box : null;
        if (box) {
          win.loose = { ...box };
          win.el.dataset.place = 'free';
          for (const k of ['left', 'top', 'width', 'height']) win.el.style[k] = win.loose[k] + 'px';
        } else if (place && place !== 'free') {
          win.el.dataset.place = place;
          for (const k of ['left', 'top', 'width', 'height']) win.el.style.removeProperty(k);
        }
        if (box || (place && place !== 'free')) {
          const half = win.el.querySelector('[data-place="half"]');
          if (half) half.setAttribute('aria-pressed', String(place === 'left' || place === 'right'));
          const full = win.el.querySelector('[data-place="full"]');
          if (full) full.setAttribute('aria-pressed', String(place === 'full'));
        }
        win.el.hidden = !!item.hidden;
        made.push(win);
      }
    } finally { restoring = false; }
    if (!made.length) return;
    let z = Z;
    for (const win of made) win.el.style.zIndex = String(++z);
    Z = z;
    const frontWin = made.filter(win => !win.el.hidden).pop();
    if (frontWin) focusWin(frontWin);
    else {
      for (const win of made) win.el.classList.remove('on');
      $('#appname').textContent = '';
    }
    dockMark();
    settled();
  }

  const safeHref = url => typeof url === 'string' && (/^https?:\/\//i.test(url) || (url.startsWith('/') && !url.startsWith('//'))) ? url : null;
  const outside = href => { try { return new URL(href, location.href).origin !== location.origin; } catch (e) { return true; } };
  const linkAttrs = href => outside(href) ? { target: '_blank', rel: 'noopener noreferrer' } : {};
  const openHref = href => () => { if (outside(href)) window.open(href, '_blank', 'noopener,noreferrer'); else location.assign(href); };
  const actionLink = (act, ctx, cls = 'lnk') => {
    if (!act) return null;
    if (act.target) {
      const b = h('button', { class: cls, type: 'button', 'data-kind': act.target.kind }, act.label);
      b.addEventListener('click', e => { e.stopPropagation(); openPlace(act.target, ctx); });
      return b;
    }
    const href = safeHref(act.url);
    return href ? h('a', { class: cls, href, ...linkAttrs(href) }, act.label) : null;
  };
  const wordOf = health => ({ up: 'up', degraded: 'degraded', down: 'down' }[health] || 'unknown');

  /* ---------- blocks ---------- */
  function heading(text, level = 'h4') { return text ? h(level, { class: 'bh' }, text) : null; }
  function pill(health, label) { return h('span', { class: 'pill p-' + wordOf(health) }, h('i', { 'aria-hidden': 'true' }), label); }
  /* `limit`: a tick where it asks for attention, hatched past it; `usual`: a faint band where it usually is (ADR 88) */
  function meter(percent, label, limit, usual) {
    const known = Number.isFinite(percent), marked = Number.isFinite(limit) || !!usual;
    const bar = h('span', { class: 'bar' + (marked ? ' ba' : '') + (known ? '' : ' unk'), role: 'img', 'aria-label': label });
    const at = v => Math.max(0, Math.min(100, v));
    const part = (cls, from, to) => { const i = h('i', { class: cls }); if (from) i.style.left = at(from) + '%'; i.style.width = at(to) - at(from) + '%'; bar.append(i); };
    if (usual) part('us', ...usual);
    part(null, 0, known ? Math.min(percent, limit ?? 100) : 0);
    if (known && percent > limit) part('ov', limit, percent);
    if (Number.isFinite(limit)) { part('lm', limit, limit); bar.lastChild.style.width = ''; }
    return bar;
  }
  function trend(points, label) {
    const ns = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(ns, 'svg');
    svg.setAttribute('viewBox', '0 0 100 24'); svg.setAttribute('class', 'trend'); svg.setAttribute('role', 'img'); svg.setAttribute('aria-label', label);
    const pts = (points || []).map((p, i, a) => p == null ? null : `${(i / Math.max(1, a.length - 1) * 100).toFixed(1)},${(22 - p * 20).toFixed(1)}`).filter(Boolean);
    const line = document.createElementNS(ns, 'polyline');
    line.setAttribute('points', pts.join(' '));
    svg.append(line);
    return svg;
  }
  /* A chart block: the drawing of the classic page, as SVG nodes. One scale
     for all series, from zero unless every value of a line is far from it;
     the numbers are always there in words. */
  function scale(series, style) {
    const known = series.flatMap(s => (s.points || []).filter(Number.isFinite));
    if (!known.length) return null;
    const low = known.reduce((a, b) => Math.min(a, b)), high = known.reduce((a, b) => Math.max(a, b));
    if (style !== 'bars' && low < high && ((low > 0 && low > high / 2) || (high < 0 && high < low / 2))) return [low, high];
    const bottom = Math.min(low, 0), top = Math.max(high, 0);
    return bottom < top ? [bottom, top] : [0, 1];
  }
  function plotPath(points, times, y) {
    let d = '', run = 0;
    points.forEach((v, at) => {
      if (!Number.isFinite(v)) { run = 0; return; }
      const x = times > 1 ? at * 300 / (times - 1) : 150;
      d += `${run ? 'L' : 'M'}${x.toFixed(2)} ${y(v).toFixed(2)}`;
      /* a value alone between two holes is a dot */
      if (!run && !Number.isFinite(points[at + 1])) d += 'h0';
      run += 1;
    });
    return d;
  }
  function barPath(points, index, count, times, y, base, side) {
    const slot = 300 / Math.max(1, times);
    const zero = y(0) - base;
    let d = '';
    points.forEach((v, at) => {
      if (!Number.isFinite(v)) return;
      if (side === 'up' && v < 0) return;
      if (side === 'down' && v >= 0) return;
      const bar = slot * 0.8 / count, x = slot * (at + 0.1) + bar * index;
      d += `M${x.toFixed(2)} ${zero.toFixed(2)}V${(y(v) - base).toFixed(2)}h${bar.toFixed(2)}V${zero.toFixed(2)}Z`;
    });
    return d;
  }
  /* the first and the last time under a chart; or the names of its calendar periods, each under its point when all are there */
  function chartTimes(b, times, instants) {
    const names = b.axis ? b.axis.labels || [] : instants;
    const each = b.axis && names.length === times && times > 1;
    return h('div', { class: 'chart-times' + (each ? ' each' : '') + (each && times > 7 ? ' many' : '') }, names.map(name => h('span', {}, name)));
  }
  function plot(b) {
    const series = b.series || [], range = scale(series, b.style), bars = b.style === 'bars';
    if (!range) return null;
    const times = Math.max(...series.map(s => (s.points || []).length));
    const value = v => (Math.abs(v) < 0.005 ? 0 : v).toLocaleString(S.DATA.lang, { maximumFractionDigits: Math.abs(v) < 1 ? 2 : 1, useGrouping: false }) + (b.unit ? ' ' + b.unit : '');
    const time = at => { const d = new Date((b.start + at * b.step) * 1000); return isNaN(d) ? '' : d.toISOString().slice(0, 16).replace('T', ' ') + ' UTC'; };
    const y = v => { const [bottom, top] = range; return 100 - Math.max(0, Math.min(1, (v / 2 - bottom / 2) / (top / 2 - bottom / 2) || 0)) * 100; };
    const ns = 'http://www.w3.org/2000/svg';
    const part = (cls, height, label, d) => {
      const svg = document.createElementNS(ns, 'svg');
      const attrs = { viewBox: `0 0 300 ${height}`, height: `${height}%`, preserveAspectRatio: 'none', class: cls };
      if (label) { attrs.role = 'img'; attrs['aria-label'] = label; } else attrs['aria-hidden'] = 'true';
      for (const [k, v] of Object.entries(attrs)) svg.setAttribute(k, v);
      series.forEach((s, i) => {
        const path = document.createElementNS(ns, 'path');
        path.setAttribute('class', 'ser' + i);
        path.setAttribute('d', d(s.points || [], i));
        svg.append(path);
      });
      return svg;
    };
    const mixed = bars && range[0] < 0 && range[1] > 0;
    const downOnly = bars && range[1] <= 0 && range[0] < 0;
    let area;
    if (mixed) {
      const zero = y(0);
      const up = part('plot bars', zero.toFixed(2), b.summary, (points, i) => barPath(points, i, series.length, times, y, 0, 'up'));
      const down = part('plot bars down', (100 - zero).toFixed(2), null, (points, i) => barPath(points, i, series.length, times, y, zero, 'down'));
      area = h('div', { class: 'plot-area mixed' }, up, h('div', { class: 'plot-zero' }, h('span', {}, value(0))), down);
    } else {
      const cls = bars ? (downOnly ? 'plot bars down' : 'plot bars') : 'plot';
      const one = part(cls, '100', b.summary, (points, i) => bars
        ? barPath(points, i, series.length, times, y, 0, 'all')
        : plotPath(points, times, y));
      area = h('div', { class: bars && downOnly ? 'plot-area down' : 'plot-area' }, one);
    }
    return h('figure', { class: 'chart' + (bars ? ' bars' : '') },
      series.length > 1 ? h('ul', { class: 'chart-key' }, series.map((s, i) => h('li', { class: 'ser' + i }, h('span', {}, s.label)))) : null,
      h('span', {}, value(range[1])), area, h('span', {}, value(range[0])),
      chartTimes(b, times, [time(0), time(Math.max(0, times - 1))]));
  }
  function cell(c, ctx, subject) {
    switch (c && c.type) {
      case 'text': return document.createTextNode(c.text);
      case 'code': return h('code', {}, c.text);
      case 'link': { const href = safeHref(c.url); return href ? h('a', { class: 'lnk', href, ...linkAttrs(href) }, c.text) : document.createTextNode(c.text); }
      case 'status': return pill(c.health, c.label);
      case 'meter': return h('span', { class: 'mt' }, meter(c.percent, c.label, c.limit, c.usual), h('span', { class: 'vh' }, c.label));
      case 'tags': return h('span', { class: 'tags' }, (c.tags || []).map(t => h('span', { class: 'tag' }, t)));
      case 'warning': return h('span', { class: 'warnc' }, c.text);
      case 'command': return command(c.command, c.label, ctx, subject);
      case 'open': { const b = h('button', { class: 'lnk', 'data-kind': c.target && c.target.kind }, c.text); b.addEventListener('click', () => openPlace(c.target, ctx)); return b; }
      case 'trend': return trend(c.points, c.label);
      default: return document.createTextNode('–');
    }
  }
  const cellText = c => c && (c.text || c.label) || null;
  const wides = new ResizeObserver(all => all.forEach(one => one.target.more()));
  function table(b, ctx) {
    // A phone can stack a linked item with two values and one action.
    const linked = S.phone() && ctx && ctx.key?.startsWith('app:') && b.rows?.length &&
      b.rows.every(row => row.length === 4 && row[0]?.type === 'link' &&
        row[1]?.type === 'text' && row[2]?.type === 'text' && row[3]?.type === 'command');
    const choices = b.rows?.length && b.rows.every(row => row.length && row.every(c => c && c.type === 'command'));
    const columns = b.columns || [];
    const stateAt = columns.findIndex((_, i) => (b.rows || []).some(row => row[i] && row[i].type === 'status'));
    const t = h('table', { class: stateAt >= 0 ? 'state' : null });
    if (!choices) t.append(h('thead', {}, h('tr', {}, columns.map(col => h('th', { class: col.numeric ? 'num' : null, scope: 'col' }, col.label)))));
    const body = h('tbody');
    for (const row of b.rows || []) {
      const subject = cellText(row[0]);
      body.append(h('tr', {}, row.map((c, i) => {
        const column = columns[i] || {};
        const cls = [column.numeric ? 'num' : null, i === stateAt ? 'st' : null].filter(Boolean).join(' ') || null;
        return h(i === 0 ? 'th' : 'td', { class: cls, scope: i === 0 ? 'row' : null, 'data-label': column.label || null }, cell(c, ctx, subject));
      })));
    }
    t.append(body);
    const box = h('div', { class: (linked ? 'tw linked-results' : choices ? 'tw btns' : stateAt >= 0 ? 'tw state' : 'tw'), tabindex: '0', role: 'region', 'aria-label': b.title || '' }, t);
    /* whether columns are hidden past its edge, which fades then */
    const more = () => box.classList.toggle('more', !(stateAt >= 0 && S.phone()) && box.scrollLeft + box.clientWidth < box.scrollWidth - 1);
    box.addEventListener('scroll', more, { passive: true });
    wides.observe(box); box.more = more;
    return h('section', { class: 'blk' }, heading(b.title), b.note ? h('p', { class: 'note' }, b.note) : null, box);
  }
  /* a card's picture: only a path on this server */
  function cardImage(path, name) {
    if (typeof path !== 'string' || !/^\/(?!\/)[^\\\u0000-\u001f\u007f]*$/.test(path)) return null;
    return h('img', { class: 'ci', src: path, alt: '', loading: 'lazy', decoding: 'async', 'data-title': name || '' });
  }
  /* A picture that does not come, at once or long after its page was drawn, is in no place shown as a broken one: there
     stands a cover with the name of its title, of the same shape and size. In a figure it lies under the picture. */
  document.addEventListener('error', e => {
    const el = e.target;
    if (!(el instanceof Element)) return;
    if (el.matches('image.pic')) el.setAttribute('data-lost', '');
    else if (el.matches('img.ci')) {
      const says = el.alt ? { role: 'img', 'aria-label': el.alt } : { 'aria-hidden': 'true' };
      el.replaceWith(h('span', { class: 'ci lost', ...says }, h('span', {}, el.dataset.title), svgOf('', '0 0 24 24', 'M2 5h20v14H2z', 'm10 9 5 3-5 3z')));
    }
  }, true);
  /* heard at the root element: Chrome tells of a picture inside a drawing only when an element listens, not the document */
  document.documentElement.addEventListener('load', e => { if (e.target.matches('image.pic')) e.target.removeAttribute('data-lost'); }, true);
  /* the picture an app shows in a card (ADR 87), with its words; a private one
     is not named here, and is covered below */
  function cardPicture(c) {
    const p = c.picture;
    if (!p || p.private) return p ? null : cardImage(c.image, c.title);
    const img = cardImage(p.path, c.title);
    if (img) { img.alt = p.alt || ''; img.addEventListener('error', () => S.toast(T.pic_failed)); }
    return img;
  }
  /* a private picture under the card `el`: asked for only when a person presses
     its cover, and covered again by the button beside it */
  function covered(c, el) {
    const p = c.picture;
    if (!p || !p.private || !p.path) return el;
    const box = h('div', { class: 'cov' });
    const cover = focus => {
      const b = h('button', { class: 'covb', type: 'button', 'aria-label': T.pic_covered.replace('{alt}', p.alt || c.title) },
        S.lineIcon('M3 3l18 18M10.6 6.2A9.8 9.8 0 0 1 12 6c5 0 8.5 4 9.5 6a13 13 0 0 1-2.9 3.6M6.5 7.6A13 13 0 0 0 2.5 12c1 2 4.5 6 9.5 6a9.6 9.6 0 0 0 4.3-1M9.9 9.9a3 3 0 0 0 4.2 4.2'), h('span', {}, T.pic_show));
      b.addEventListener('click', show);
      box.replaceChildren(b);
      if (focus) b.focus();
    };
    const show = () => {
      const img = cardImage(p.path, c.title);
      if (!img) return;
      img.alt = p.alt || '';
      const b = h('button', { class: 'btn sm', type: 'button' }, T.pic_cover);
      b.addEventListener('click', () => cover(true));
      img.addEventListener('error', () => box.prepend(h('p', { class: 'note', role: 'alert' }, T.pic_failed)));
      box.replaceChildren(img, b);
      b.focus();
    };
    cover(false);
    return h('div', { class: 'cw' }, el, box);
  }
  const svgOf = (cls, view, ...paths) => {
    const ns = 'http://www.w3.org/2000/svg', svg = document.createElementNS(ns, 'svg');
    for (const [k, v] of [['class', cls], ['viewBox', view], ['aria-hidden', 'true']]) svg.setAttribute(k, v);
    for (const d of paths) { const p = document.createElementNS(ns, 'path'); p.setAttribute('d', d); svg.append(p); }
    return svg;
  };
  /* ---------- a row of an app (ADR 87): one sign, its words, its value at the end, and how far it is
     as a line under them. The four marks differ by shape: a ring that is empty, has a check, a dot, two bars ---------- */
  const RING = 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18z';
  const MARKS = { todo: [], done: ['m7.8 12.4 2.9 2.9 5.5-5.9'], active: ['M12 12h.01'], waiting: ['M9.5 8.8v6.4M14.5 8.8v6.4'] };
  /* the drawings of the icons, read once when a row names one; a name is only looked for among them */
  let drawings = null;
  const readIcons = () => drawings || (drawings = fetch('/shell/assets/icons.svg', { credentials: 'same-origin' })
    .then(r => r.ok ? r.text() : Promise.reject()).then(text => new DOMParser().parseFromString(text, 'image/svg+xml')).catch(() => { drawings = null; return null; }));
  function rowIcon(name) {
    /* a program the shell has the mark of */
    const logo = Object.hasOwn(S.DATA.logos, name) && S.DATA.logos[name];
    if (logo) return h('span', { class: 'ic logo sg t-' + logo, 'aria-hidden': 'true' }, h('img', { src: `/shell/logos/${logo}.svg`, alt: '', draggable: 'false' }));
    const el = h('span', { class: 'ic sys sg', 'aria-hidden': 'true' });
    readIcons().then(all => {
      const one = all && (all.getElementById(name) || all.getElementById('neutral'));
      if (!one) return;
      const own = one.getAttribute('class');
      const from = one.firstElementChild ? one : all.getElementById(own) || one;
      const svg = svgOf('', '0 0 24 24');
      for (const part of from.children) svg.append(document.importNode(part, true));
      el.classList.add('g-' + own);
      el.append(svg);
    });
    return el;
  }
  const isRow = c => !!(c.icon || c.mark || c.value);
  /* A row whose round mark is the button of its command: only to do and done marks carry it. */
  const isMarkAction = c => (c.mark === 'todo' || c.mark === 'done')
    && !!c.command && !!c.command.command && c.command.command.action !== 'unknown';
  function markCommandButton(mark, asked, ctx, subject) {
    const b = h('button', { class: 'sg mkbtn', type: 'button', 'aria-label': asked.label },
      svgOf('sg mk-' + mark, '0 0 24 24', RING, ...MARKS[mark]));
    return bindCommand(b, asked.command, asked.label, ctx, subject);
  }
  function row(c, ctx, open) {
    const mark = Object.hasOwn(MARKS, c.mark || '') ? c.mark : null;
    const asButton = !!mark && isMarkAction(c);
    /* a row that leads to a person has the first letters of their name where its icon would be */
    const person = c.target && c.target.kind === 'settings' && c.target.part === 'people' && c.target.item;
    const sign = asButton ? markCommandButton(mark, c.command, ctx, c.title)
      : mark ? svgOf('sg mk-' + mark, '0 0 24 24', RING, ...MARKS[mark])
      : person ? h('span', { class: 'sg av', 'aria-hidden': 'true' }, String(c.title || '').trim().split(/\s+/).slice(0, 2).map(w => [...w][0] || '').join('').toUpperCase())
      : c.icon ? rowIcon(c.icon) : null;
    const title = open ? h('button', { class: 'ct row-open', type: 'button' }, c.title)
      : h('strong', { class: 'ct' }, c.title);
    if (open) title.addEventListener('click', open);
    const [first, ...more] = c.meters || [];
    /* a drawing of the server that says how the thing stands is small, at the row's end; a picture an app shows is not */
    const pic = cardPicture(c);
    if (pic && !c.picture) pic.classList.add('st');
    const far = first && typeof first.percent === 'number' && isFinite(first.percent) ? Math.round(first.percent) + '%' : '–';
    return [
      sign,
      mark && !asButton ? h('span', { class: 'vh' }, T['mark_' + mark]) : null,
      title,
      c.value ? h('span', { class: 'cv' }, c.value) : null,
      c.eyebrow ? h('span', { class: 'eb' }, c.eyebrow) : null,
      c.subtitle ? h('span', { class: 'cs' }, c.subtitle) : null,
      c.status ? pill(c.status.health, c.status.label) : null,
      ...(c.lines || []).map(l => h('span', { class: 'cl' }, l)),
      sinceOf(c),
      first ? meter(first.percent, `${first.label}: ${far}`, first.limit, first.usual) : null,
      ...more.map(m => h('span', { class: 'cmt' }, h('span', {}, m.label), meter(m.percent, m.label, m.limit, m.usual))),
      pic,
      c.footer ? h('span', { class: 'cf' }, c.footer) : null,
    ];
  }
  /* A board of days (ADR 87): weeks from Monday, or a line for each series. The picture is named by its summary,
     which is also written under it; a day differs from another by shape. */
  function days(b) {
    const series = b.series || [], several = series.length > 1;
    const at = Date.parse(b.first + 'T00:00:00Z'), from = isNaN(at) ? 0 : (new Date(at).getUTCDay() + 6) % 7;
    const day = state => h('i', { class: 'dy d-' + (state === 'done' || state === 'rest' ? state : 'none') });
    const longest = Math.max(0, ...series.map(s => (s.days || []).length));
    const grid = h('div', { class: several ? 'dg several' : 'dg', role: 'img', 'aria-label': b.summary });
    if (several) {
      grid.append(h('b'), ...T.week.map((_, i) => h('span', {}, i < longest ? T.week[(from + i) % 7] : '')));
      for (const s of series) grid.append(h('b', {}, s.label), ...T.week.map((_, i) => (s.days || [])[i] ? day(s.days[i]) : h('i')));
    } else {
      grid.append(...T.week.map(name => h('span', {}, name)), ...Array.from({ length: from }, () => h('i')), ...((series[0] || {}).days || []).map(day));
    }
    return [longest ? grid : null, longest ? h('ul', { class: 'dk' }, ['done', 'rest', 'none'].map(state => h('li', {}, day(state), T['days_' + state]))) : null, h('p', { class: 'note' }, b.summary)];
  }
  /* since when it is so: the moment in the reader's time zone, and how long that is by now, counted again while it is
     on the screen */
  function tellSince(el) {
    const at = Date.parse(el.dateTime), min = Math.max(1, Math.floor(Math.abs(Date.now() - at) / 6e4)), days = Math.round(min / 1440);
    const [text, count] = min < 90 ? [T.lasts_minutes, min] : min < 2880 ? [T.lasts_hours, Math.round(min / 60)] : [days === 1 ? T.lasts_day : T.lasts_days, days];
    const day = new Date(at).toDateString() === new Date().toDateString() ? {} : { day: 'numeric', month: 'short' };
    const when = new Date(at).toLocaleString(S.DATA.lang, { ...day, hour: '2-digit', minute: '2-digit' });
    el.textContent = el.dataset.since.replace('{time}', text.replace('{count}', count)).replace('{at}', when);
  }
  function sinceOf(c) {
    if (!c.since || !c.since.pattern || isNaN(Date.parse(c.since.at))) return null;
    const el = h('time', { class: 'cl', datetime: c.since.at, 'data-since': c.since.pattern });
    tellSince(el);
    return el;
  }
  setInterval(() => document.querySelectorAll('time[data-since]').forEach(tellSince), 30000);
  /* A countdown: the ring empties with the time left, and the figures count by this device's clock from the
     moment the answer was written, so it is right after the telephone was locked. At the end it says so in
     words, with a sound or a vibration only when the person has touched the screen. */
  const cdTime = seconds => {
    const s = Math.max(0, Math.floor(seconds));
    const h = Math.floor(s / 3600), m = Math.floor(s % 3600 / 60), sec = s % 60;
    return h ? `${h}:${String(m).padStart(2, '0')}:${String(sec).padStart(2, '0')}` : `${m}:${String(sec).padStart(2, '0')}`;
  };
  let cdTouched = false;
  for (const kind of ['pointerdown', 'touchstart']) {
    addEventListener(kind, () => { cdTouched = true; }, { capture: true, passive: true });
  }
  let cdAudio = null;
  function cdChime() {
    try {
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return;
      cdAudio = cdAudio || new AC();
      if (cdAudio.state === 'suspended') cdAudio.resume().catch(() => { });
      const osc = cdAudio.createOscillator(), gain = cdAudio.createGain();
      osc.type = 'sine'; osc.frequency.value = 880;
      gain.gain.setValueAtTime(0.0001, cdAudio.currentTime);
      gain.gain.exponentialRampToValueAtTime(0.2, cdAudio.currentTime + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, cdAudio.currentTime + 0.45);
      osc.connect(gain).connect(cdAudio.destination);
      osc.start(); osc.stop(cdAudio.currentTime + 0.5);
    } catch (e) { }
  }
  function tellCountdown(el) {
    if (el._cdEnd == null) el._cdEnd = Date.parse(el.dataset.endsAt);
    const end = el._cdEnd, total = Math.max(1, Number(el.dataset.seconds) || 1);
    if (!Number.isFinite(end)) return;
    const leftMs = Math.max(0, end - Date.now());
    const left = Math.min(total, Math.ceil(leftMs / 1000));
    const fig = el.querySelector('.cd-fig'), text = cdTime(left);
    if (fig && fig.textContent !== text) fig.textContent = text;
    const still = mqStill.matches || os.dataset.motion === 'none' || !!SHELL.still;
    const arc = el.querySelector('.cd-arc');
    if (arc && !still && el._cdArc != null) {
      const frac = Math.min(1, Math.max(0, leftMs / (total * 1000)));
      arc.setAttribute('stroke-dashoffset', String(el._cdArc * (1 - frac)));
    }
    if (leftMs <= 0 && !el._cdDone) {
      el._cdDone = true;
      el.classList.add('done');
      const done = el.querySelector('.cd-done');
      if (done) done.textContent = T.countdown_done;
      const act = el.querySelector('.cd-act');
      if (act) act.hidden = false;
      if (cdTouched) {
        if (navigator.vibrate) { try { navigator.vibrate(120); } catch (e) { } }
        cdChime();
      }
    }
  }
  function countdown(b, ctx) {
    const total = Math.max(1, Number(b.seconds) || 1), end = Date.parse(b.ends_at);
    const ns = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(ns, 'svg');
    svg.setAttribute('viewBox', '0 0 120 120'); svg.setAttribute('class', 'cd-ring'); svg.setAttribute('aria-hidden', 'true');
    const C = 2 * Math.PI * 54;
    const circle = cls => {
      const c = document.createElementNS(ns, 'circle');
      for (const [k, v] of Object.entries({ cx: 60, cy: 60, r: 54, class: cls })) c.setAttribute(k, v);
      return c;
    };
    const arc = circle('cd-arc');
    arc.setAttribute('stroke-dasharray', String(C)); arc.setAttribute('stroke-dashoffset', '0');
    svg.append(circle('cd-track'), arc);
    const face = h('div', { class: 'cd-face' }, svg, h('strong', { class: 'cd-fig' }, cdTime(total)));
    const note = Number.isFinite(end)
      ? h('p', { class: 'note' }, T.countdown_ends.replace('{at}', TM.format(new Date(end))))
      : null;
    const done = h('p', { class: 'cd-done', role: 'status', 'aria-live': 'polite' });
    const act = b.action ? actionLink(b.action, ctx, 'btn sm acc') : null;
    const actBox = act ? h('div', { class: 'cd-act', hidden: true }, act) : null;
    const root = h('section', { class: 'blk countdown cd', 'data-ends-at': b.ends_at || '', 'data-seconds': String(total) },
      heading(b.title), face, note, done, actBox);
    root._cdEnd = end; root._cdArc = C;
    if (Number.isFinite(end)) {
      const leftMs = Math.max(0, end - Date.now());
      const frac = Math.min(1, Math.max(0, leftMs / (total * 1000)));
      arc.setAttribute('stroke-dashoffset', String(C * (1 - frac)));
    }
    tellCountdown(root);
    return root;
  }
  const tellCountdowns = () => $$('.cd').forEach(tellCountdown);
  setInterval(tellCountdowns, 250);
  document.addEventListener('visibilitychange', () => { if (!document.hidden) tellCountdowns(); });
  /* A reading block: running text, a reading over each word in ruby, and a
     word with a place opens it when touched and stays marked while it is open.
     Punctuation stays joined to the word before it, and no space is added. */
  const readingPunctuation = text => !!text && !/[\p{L}\p{N}]/u.test(text);
  function readingLabel(sentence) {
    let out = '';
    for (const piece of sentence.pieces || []) {
      if (!piece || typeof piece.text !== 'string') continue;
      const word = piece.text.trimEnd();
      out += !readingPunctuation(piece.text) && piece.reading ? word + ' (' + piece.reading + ')' + piece.text.slice(word.length) : piece.text;
    }
    return out;
  }
  function readingBlock(b, ctx) {
    const root = h('section', { class: 'blk reading' }, heading(b.title));
    for (const sentence of b.sentences || []) {
      const p = h('p', { class: 'reading-sentence', lang: b.language || null, 'aria-label': readingLabel(sentence) });
      for (const piece of sentence.pieces || []) {
        if (!piece || typeof piece.text !== 'string') continue;
        if (readingPunctuation(piece.text)) { p.append(document.createTextNode(piece.text)); continue; }
        let word = document.createTextNode(piece.text);
        if (piece.reading) {
          const ruby = document.createElement('ruby'), rt = document.createElement('rt');
          rt.append(document.createTextNode(piece.reading));
          ruby.append(word, rt);
          word = ruby;
        }
        if (piece.target) {
          const btn = h('button', { class: 'reading-word', type: 'button', 'data-kind': piece.target.kind });
          btn.append(word);
          btn.place = piece.target;
          btn.addEventListener('click', e => {
            e.stopPropagation();
            root.querySelectorAll('.reading-word[aria-current]').forEach(w => w.removeAttribute('aria-current'));
            btn.setAttribute('aria-current', 'true');
            openPlace(piece.target, ctx);
          });
          p.append(btn);
        } else p.append(word);
      }
      root.append(p);
      if (sentence.sense) {
        const sense = h('p', { class: 'reading-sense' });
        sense.append(document.createTextNode(sentence.sense));
        root.append(sense);
      }
    }
    return root;
  }
  /* A card's commands: the first is a small button, the others stand in a menu of the shell. */
  function cardCommands(c, ctx, host, marked) {
    const all = [marked ? null : c.command, ...(c.more || [])].filter(one => one && one.command);
    if (!all.length) return null;
    const first = command(all[0].command, all[0].label, ctx, c.title);
    if (all.length === 1) return first;
    const more = h('button', { class: 'btn sm moreb', type: 'button', 'aria-haspopup': 'menu', 'aria-expanded': 'false', 'aria-label': T.more_options, title: T.more_options },
      lineSvg('M5 12h.01M12 12h.01M19 12h.01'));
    more.addEventListener('click', () => openCommandsMenu(all.slice(1), more, ctx, c.title, host));
    return h('div', { class: 'cacts' }, first, more);
  }
  function openCommandsMenu(all, opener, ctx, subject, host) {
    const items = all.map(one => {
      const cmd = one.command, label = one.label;
      if (!cmd || cmd.action === 'unknown') return h('button', { role: 'menuitem', type: 'button', disabled: true }, label);
      const b = h('button', { role: 'menuitem', type: 'button', 'aria-label': subject ? `${label} ${subject}` : label }, label);
      const what = b.what = JSON.stringify(cmd);
      b.addEventListener('click', e => {
        if (strayed(ctx, b, what, e)) return;
        S.closeLayer(false);
        if (ctx) ctx.held = opener;
        const from = opener || host;
        if (cmd.action === 'call' && !cmd.confirm) { run(cmd, {}, ctx, from); return; }
        question(ask(cmd, label, subject), host, from, () => run(cmd, {}, ctx, from), ctx);
      });
      return b;
    });
    const box = S.layer('menu glass cm', h('div', { role: 'menu' }, items), opener, { role: 'presentation' });
    const r = opener.getBoundingClientRect();
    box.style.left = Math.max(8, Math.min(innerWidth - 260, r.left)) + 'px';
    box.style.top = Math.max(50, Math.min(innerHeight - box.offsetHeight - 10, r.bottom + 6)) + 'px';
    const list = $$('[role="menuitem"]', box).filter(one => !one.disabled);
    box.addEventListener('keydown', e => {
      const i = list.indexOf(document.activeElement);
      if (e.key === 'ArrowDown') { e.preventDefault(); list[(i + 1) % list.length].focus(); }
      if (e.key === 'ArrowUp') { e.preventDefault(); list[(i - 1 + list.length) % list.length].focus(); }
    });
    if (list.length) list[0].focus();
  }
  function card(c, ctx, drawn) {
    const markAction = drawn && isMarkAction(c);
    const href = safeHref(c.url);
    const open = markAction && (c.target ? () => openPlace(c.target, ctx)
      : c.module ? el => S.open('module:' + c.module, el, el)
      : href ? openHref(href) : null);
    const kids = drawn ? row(c, ctx, open) : [
      cardPicture(c),
      c.eyebrow ? h('span', { class: 'eb' }, c.eyebrow) : null,
      h('strong', { class: 'ct' }, c.title),
      c.subtitle ? h('span', { class: 'cs' }, c.subtitle) : null,
      c.status ? pill(c.status.health, c.status.label) : null,
      ...(c.lines || []).map(l => h('span', { class: 'cl' }, l)),
      sinceOf(c),
      ...(c.meters || []).map(m => h('span', { class: 'cmt' }, h('span', {}, m.label), meter(m.percent, m.label, m.limit, m.usual))),
      c.footer ? h('span', { class: 'cf' }, c.footer) : null,
    ];
    let el;
    if (markAction) el = h('div', { class: 'card' }, kids);
    else if (c.target) { el = h('button', { class: 'card', 'data-kind': c.target.kind }, kids); el.addEventListener('click', () => openPlace(c.target, ctx)); }
    else if (c.module) { el = h('button', { class: 'card' }, kids); el.addEventListener('click', () => S.open('module:' + c.module, el, el)); }
    else if (href) el = h('a', { class: 'card', href, ...linkAttrs(href) }, kids);
    else el = h('div', { class: 'card' }, kids);
    if (c.eyebrow === T.cause) el.classList.add('cause');
    el = covered(c, el);
    const wrap = h('div', { class: 'cw' }, el);
    const acts = cardCommands(c, ctx, wrap, markAction);
    if (acts) { wrap.append(acts); el = wrap; }
    const action = actionLink(c.action, ctx);
    if (action) el = h('div', { class: 'cw' }, el, action);
    return el;
  }
  /* ---------- the fields of a form (ADR 87) ---------- */
  /* few and short choices are buttons, one pressed at a time; more are a list */
  /* ---------- a row that is drawn (ADR 88), in the list of a screen with a figure: its name, its mark when it is not
     in order, its value, and under them each measure against its limit. A row leads where its thing does; what else one
     holds is a step further, in a sheet of its own. ---------- */
  const plainRow = c => c && !['empty', 'unknown'].includes(c.type);
  function drawnRow(r, win) {
    const bad = r.status && r.status.health !== 'up' && r.status;
    const byMark = !bad && r.markAction && r.done ? markCommandButton(r.done, r.markAction, win, r.name) : null;
    const sign = bad ? svgOf('hg', '0 0 24 24') : byMark || (r.done && svgOf('sg mk-' + r.done, '0 0 24 24', RING, ...MARKS[r.done]));
    if (bad) sign.append(...S.signOf(wordOf(bad.health)));
    /* one that says more under its name has its mark before it */
    const kids = [h('span', { class: 'rl' }, r.under || r.tight ? [sign, h('b', {}, r.name)] : [h('b', {}, r.name), sign], !byMark && (bad || r.done) && h('span', { class: 'vh' }, bad ? bad.label : T['mark_' + r.done]), r.value && h('em', {}, r.value)), r.under && h('span', { class: 'ru' }, r.under), ...r.drawn()];
    const opens = !byMark && (r.open || r.rest.length);
    const el = h(opens ? 'button' : 'div', { class: 'rw' + (r.under || r.tight ? ' ud' : '') + (r.under && bad ? ' w-' + wordOf(bad.health) : ''), 'data-kind': r.target && r.target.kind, 'data-open': r.target && r.target.kind === 'machine' && 'machine:' + r.target.machine }, kids);
    if (r.rest.length && !byMark) el.sheet = from => { sheet(win, r.name, [...r.drawn(), ...r.rest.map(one => one())], from); };
    if (opens) { el.type = 'button'; el.addEventListener('click', () => (r.open ? r.open(el) : el.sheet(el))); }
    return el;
  }
  function tableRows(b, win) {
    const is = (type, i) => b.rows.some(row => row[i] && row[i].type === type);
    const measured = b.columns.map((_, i) => is('meter', i));
    /* two rows of one name are told apart: under it each has the first thing that they do not say alike */
    const said = (row, i) => (row[i] && !['command', 'meter', 'trend'].includes(row[i].type) && cellText(row[i])) || '';
    const apart = row => {
      const same = b.rows.filter(other => other !== row && cellText(other[0]) === cellText(row[0]));
      const at = same.length ? row.findIndex((_, i) => i && said(row, i) && same.some(other => said(other, i) !== said(row, i))) : -1;
      return at > 0 ? said(row, at) : null;
    };
    return b.rows.map(row => {
      const [first, ...cells] = row.map((c, i) => ({ ...c, i })), name = cellText(first), under = apart(row), at = (cells.filter(c => c.type === 'text' && c.text !== under).pop() || {}).i;
      const status = cells.find(c => c.type === 'status'), target = first.type === 'open' && first.target;
      const rest = cells.filter(c => plainRow(c) && c.i !== at && !['meter', 'trend', 'command'].includes(c.type) && !(c === status && c.health === 'up'));
      const acts = cells.filter(c => c.type === 'command');
      return drawnRow({
        name, status, target, under, value: at && row[at].text, open: target && (() => openPlace(target, win)),
        drawn: () => [...cells.filter(c => measured[c.i]).map(c => meter(c.percent, c.label || b.columns[c.i].label, c.limit, c.usual)), ...cells.filter(c => c.type === 'trend').map(c => { const line = trend(c.points, c.label); line.setAttribute('preserveAspectRatio', 'none'); return line; })],
        rest: [rest.length && (() => h('dl', { class: 'rd' }, rest.map(c => h('div', {}, h('dt', {}, b.columns[c.i].label), h('dd', {}, cell(c, win, name)))))), first.type === 'link' && (() => h('p', {}, cell({ ...first, text: T.open }, win))), ...acts.map(c => () => h('div', { class: 'ract' }, command(c.command, c.label, win, name)))].filter(Boolean),
      }, win);
    });
  }
  function cardRows(b, win) {
    return b.cards.map(c => {
      const act = c.command && c.command.command, markAction = isMarkAction(c) ? c.command : null;
      const href = safeHref(c.url), covers = c.picture || c.image;
      const action = c.action && (c.action.target || safeHref(c.action.url)) ? c.action : null;
      const goes = c.target ? () => openPlace(c.target, win) : c.module ? el => S.open('module:' + c.module, el, el) : href ? openHref(href) : null;
      const said = [c.eyebrow, c.subtitle, ...(c.lines || []), c.footer].filter(Boolean), alone = goes && !act;
      /* a row that opens its thing at a touch keeps its second way beside it; any other holds it inside */
      const beside = action && alone;
      const under = [c.subtitle, c.footer].filter(Boolean).join(' · ') || null;
      const row = drawnRow({
        name: c.title, status: c.status, done: Object.hasOwn(MARKS, c.mark || '') && c.mark, value: c.value, under, tight: true, target: c.target, open: alone && goes, markAction,
        drawn: () => (c.meters || []).map(m => meter(m.percent, `${m.label}: ${Number.isFinite(m.percent) ? Math.round(m.percent) + '%' : '–'}`, m.limit, m.usual)),
        rest: [c.since && (() => h('p', { class: 'nt' }, sinceOf(c))), covers && (() => covered(c, h('div', {}, cardPicture(c)))), ...said.map(text => () => h('p', { class: 'nt' }, text)),
          !alone && goes && (() => { const go = h('button', { class: 'lnk', type: 'button' }, T.open); go.addEventListener('click', () => goes(go)); return go; }),
          action && !beside && (() => h('p', {}, actionLink(action, win))),
          act && !markAction && (() => h('div', { class: 'ract' }, command(act, c.command.label, win))),
          ...(c.more || []).filter(one => one.command).map(one => () => h('div', { class: 'ract' }, command(one.command, one.label, win)))].filter(Boolean),
      }, win);
      return beside ? h('div', { class: 'cw' }, row, actionLink(action, win)) : row;
    });
  }
  /* a block of the list: its things as drawn rows; what has none, as anywhere */
  function listed(b, win) {
    const cards = b.type === 'cards' && b.style === 'row' && (b.cards || []).length;
    if (!cards && !(b.type === 'table' && (b.rows || []).length)) return block(b, win);
    const names = cards ? [] : b.columns.filter((_, i) => b.rows.some(row => row[i] && ['meter', 'trend'].includes(row[i].type))).map(c => c.label);
    return h('section', { class: 'blk' }, heading(b.title), b.note ? h('p', { class: 'note' }, b.note) : null, names.length > 1 && h('p', { class: 'note leg', 'aria-hidden': 'true' }, names.join(' · ')), h('div', { class: 'rows' }, cards ? cardRows(b, win) : tableRows(b, win)));
  }
  const few = options => options.length <= 8 && options.every(o => o.label.length <= 24);
  function picks(field, options, id) {
    const all = field.required || options.some(o => !o.value) ? options : [{ value: '', label: '–' }, ...options];
    return h('div', { id, class: 'pick', role: 'radiogroup', 'aria-labelledby': id + '-l' }, all.map(o => {
      const one = h('input', { type: 'radio', name: field.name, value: o.value });
      one.checked = o.value === field.value;
      if (field.required) one.required = true;
      return h('label', {}, one, h('span', {}, o.label));
    }));
  }
  /* A number is text with a dot between here and the server, and has the
     reader's mark on the screen; what is no number stays as it was typed. It is
     counted in whole millionths, never as a floating-point number. */
  const marked = text => millionths(text) === null ? String(text == null ? '' : text) : String(text).replace('.', T.mark);
  const plain = text => { const t = text.trim(); return (t.match(/[.,]/g) || []).length === 1 ? t.replace(',', '.') : t; };
  const millionths = text => { const m = /^(-?)(\d{1,12})(?:\.(\d{1,6}))?$/.exec(String(text == null ? '' : text)); return m ? (m[1] ? -1n : 1n) * BigInt(m[2] + (m[3] || '').padEnd(6, '0')) : null; };
  const placesOf = text => (String(text).split('.')[1] || '').replace(/0+$/, '').length;
  const digits = (n, places) => { const d = String(n < 0n ? -n : n).padStart(7, '0'), after = d.slice(-6).replace(/0+$/, '').padEnd(places, '0'); return (n < 0n ? '-' : '') + d.slice(0, -6) + (after ? '.' + after : ''); };
  function exact(field, k, id) {
    const sign = k.type === 'amount' ? (T.currency[k.currency] || k.currency) : k.unit;
    const input = h('input', { id, name: field.name, type: 'text', autocomplete: 'off', value: marked(field.value),
      inputmode: String(k.min || '').startsWith('-') ? 'text' : 'decimal', 'aria-labelledby': sign ? `${id}-l ${id}-u` : null });
    input.exact = true;
    const unit = sign ? h('span', { class: 'un', id: id + '-u' }, sign) : null;
    return { input, box: h('div', { class: 'num' }, k.type === 'amount' ? [unit, input] : [input, unit]) };
  }
  /* A measure set by sliding a ruler that starts at the last one. It fills the
     field `one` and nothing else: the button of the form sends it. */
  const TICK = 10, SIDE = 170, svgNS = 'http://www.w3.org/2000/svg';
  function ruler(field, k, id, one) {
    const [min, max, step, at] = [k.min, k.max, k.step, field.value].map(millionths);
    if (field.error || [min, max, step, at].includes(null) || step <= 0n || at < min || at > max || (max - min) / step > 5000n) return one.box;
    const last = Number((max - min) / step), first = Number((at - min) / step), places = Math.max(placesOf(k.min), placesOf(k.step));
    const text = n => digits(min + BigInt(n) * step, places);
    const make = (tag, attrs) => { const el = document.createElementNS(svgNS, tag); for (const [a, v] of Object.entries(attrs)) el.setAttribute(a, v); return el; };
    const value = h('strong', {}), svg = make('svg', { viewBox: `${-SIDE} 0 ${2 * SIDE} 64`, 'aria-hidden': 'true' });
    const slide = h('div', { class: 'rul', role: 'slider', tabindex: '0', 'aria-labelledby': id + '-l', 'aria-valuemin': text(0), 'aria-valuemax': text(last) },
      h('p', { class: 'rv', 'aria-hidden': 'true' }, value, k.unit ? h('small', {}, k.unit) : null), svg);
    let now = first;
    const draw = () => {
      const parts = [];
      for (let n = Math.max(0, now - 17); n <= Math.min(last, now + 17); n++) {
        const x = (n - now) * TICK, tall = n % 10 === 0 ? 26 : n % 5 === 0 ? 19 : 12;
        parts.push(make('path', { class: n % 10 === 0 ? 'big' : 'small', d: `M${x} 14v${tall}` }));
        if (n % 10 === 0) { const t = make('text', { x, y: 58 }); t.textContent = marked(text(n)); parts.push(t); }
      }
      /* where it started, outside the scale */
      if (Math.abs(first - now) <= 17) parts.push(make('path', { class: 'was', d: `M${(first - now) * TICK} 2v7` }));
      parts.push(make('path', { class: 'now', d: 'M0 4v40' }));
      svg.replaceChildren(...parts);
      value.textContent = marked(text(now));
      slide.setAttribute('aria-valuenow', text(now));
      slide.setAttribute('aria-valuetext', marked(text(now)) + (k.unit ? ' ' + k.unit : ''));
    };
    const go = n => {
      n = Math.max(0, Math.min(last, n));
      if (n === now) return;
      now = n; draw();
      one.input.value = marked(text(now));
      one.input.dispatchEvent(new Event('input', { bubbles: true }));
    };
    slide.addEventListener('keydown', e => {
      const by = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1, PageUp: 10, PageDown: -10, Home: -last, End: last }[e.key];
      if (!by || e.altKey || e.ctrlKey || e.metaKey) return;
      e.preventDefault(); e.stopPropagation(); go(now + by);
    });
    slide.addEventListener('pointerdown', e => {
      if (e.button) return;
      const x = e.clientX, from = now, wide = TICK * svg.getBoundingClientRect().width / (2 * SIDE) || TICK;
      const move = m => go(from - Math.round((m.clientX - x) / wide));
      slide.setPointerCapture(e.pointerId);
      slide.addEventListener('pointermove', move);
      const end = () => { slide.removeEventListener('pointermove', move); slide.removeEventListener('pointerup', end); slide.removeEventListener('pointercancel', end); };
      slide.addEventListener('pointerup', end); slide.addEventListener('pointercancel', end);
    });
    const type = h('button', { class: 'lnk', type: 'button' }, T.type_value);
    const all = h('div', { class: 'rbox' }, slide, type, one.box);
    one.box.hidden = true;
    type.addEventListener('click', () => { slide.remove(); type.remove(); one.box.hidden = false; one.input.focus(); one.input.select(); });
    draw();
    return all;
  }
  /* A photograph or a file goes to the app when it is chosen, and the field
     holds the name the app gave it. `busy(on)`: the form waits meanwhile;
     `got()`: it is there. What the device says it is decides nothing. */
  const ACCEPT = { image: 'image/jpeg,image/png,image/webp', pdf: 'application/pdf', text: 'text/*,.txt,.csv,.tsv,.ofx,.md,.json' };
  function sender(field, k, id, action, busy, got) {
    const held = h('input', { type: 'hidden', name: field.name, value: field.value });
    const said = h('p', { class: 'fst', role: 'status' }), why = h('small', { class: 'err', role: 'alert', id: id + '-w', hidden: true });
    const fill = h('i', {}), bar = h('span', { class: 'bar', 'aria-hidden': 'true', hidden: true }, fill);
    const accept = (k.kinds || []).map(kind => ACCEPT[kind]).filter(Boolean).join(',');
    const way = (label, capture) => {
      const file = h('input', { type: 'file', accept, capture, hidden: true });
      const b = h('button', { class: 'btn', type: 'button' }, label);
      b.addEventListener('click', () => file.click());
      file.addEventListener('change', () => { const one = file.files[0]; if (one) send(one); });
      return { b, file };
    };
    const picture = (k.kinds || []).every(kind => kind === 'image');
    const ways = [k.camera && matchMedia('(pointer: coarse)').matches ? way(T.file_camera, 'environment') : null, way(picture ? T.file_picture : T.file_choose, null)].filter(Boolean);
    const remove = h('button', { class: 'btn', type: 'button' }, T.file_remove);
    const state = (word, there) => { said.textContent = word; remove.hidden = !there; for (const w of ways) w.b.hidden = there; };
    const refuse = text => { state('', false); why.textContent = text; why.hidden = false; };
    remove.addEventListener('click', () => { held.value = ''; for (const w of ways) w.file.value = ''; state('', false); ways[ways.length - 1].b.focus(); });
    function send(file) {
      why.hidden = true; held.value = '';
      for (const w of ways) w.b.disabled = true;
      const end = () => { busy(false); bar.hidden = true; for (const w of ways) { w.b.disabled = false; w.file.value = ''; } };
      if (file.size > k.max_bytes) { end(); refuse(T.file_too_large.replace('{max}', Math.floor(k.max_bytes / 1048576))); return; }
      busy(true); state(T.file_sending, false); fill.style.width = '0'; bar.hidden = false;
      const x = new XMLHttpRequest();
      x.open('PUT', `/api/v1/files/sent?action=${encodeURIComponent(action)}&field=${encodeURIComponent(field.name)}`);
      x.timeout = 130000;
      x.setRequestHeader('accept', 'application/json');
      x.setRequestHeader('content-type', 'application/octet-stream');
      if (S.csrf) x.setRequestHeader('x-csrf-token', S.csrf);
      if (S.DATA.lang) x.setRequestHeader('accept-language', S.DATA.lang);
      x.upload.addEventListener('progress', e => { if (e.lengthComputable) fill.style.width = 100 * e.loaded / e.total + '%'; });
      x.addEventListener('loadend', () => {
        let body = null;
        try { body = JSON.parse(x.responseText); } catch (e) { }
        end();
        if (x.status === 200 && body && typeof body.file === 'string') { held.value = body.file; state(T.file_received, true); remove.focus({ preventScroll: true }); got(); }
        else refuse(body && body.error || T.file_failed);
      });
      x.send(file);
    }
    state(field.value ? T.file_received : '', !!field.value);
    const box = h('div', { id, class: 'fbox', role: 'group', 'aria-labelledby': id + '-l', 'aria-describedby': id + '-w' }, ways.flatMap(w => [w.b, w.file]), remove, bar, said, why, held);
    return { box, held, input: ways[ways.length - 1].b, pick: () => ways[ways.length - 1].file.click(), only: () => { for (const w of ways) w.b.remove(); } };
  }
  /* `foot`: what holds the button when the form is the main button of a place */
  function form(b, ctx, foot) {
    const f = h('form', { class: 'frm', novalidate: true });
    /* what is said of the whole form is read where it is sent; that some
       fields are wrong, before them */
    const why = b.error ? h('p', { class: 'err', role: 'alert' }, b.error) : null;
    const wrongs = (b.fields || []).some(field => field.error);
    if (why && wrongs) f.append(why);
    /* a main button whose one field is a file: it asks for the file, and the
       file chosen sends the form */
    const seen = (b.fields || []).filter(field => (field.kind || {}).type !== 'hidden');
    const alone = !!foot && seen.length === 1 && seen[0].kind.type === 'file';
    let file = null;
    /* consecutive fields of one group, under its heading */
    let set = null, grouped = null;
    /* what must be filled in and the first choice are in sight; the others are folded, when there are some of both */
    const pick = seen.find(field => field.kind.type === 'choice'), far = field => !field.required && !field.error && field !== pick;
    const folded = b.folds && seen.some(field => !far(field)) && seen.filter(far).length > 1;
    const rest = folded ? h('details', { class: 'mopt' }, h('summary', {}, h('span', {}, T.more_options), lineSvg('m9 5 7 7-7 7'))) : null;
    let host = f;
    /* a field asked for only with some value of another, a choice of this form: [what it says, its node] */
    const conds = [];
    const cond = (field, node) => { const w = field.when; if (w && seen.some(x => x.name === w.field && x.kind.type === 'choice')) conds.push([w, node]); return node; };
    for (const field of b.fields || []) {
      const k = field.kind || {}, into = rest && far(field) && k.type !== 'hidden' ? rest : f;
      if (into !== host) { host = into; set = null; }
      if (k.type === 'hidden') { f.append(h('input', { type: 'hidden', name: field.name, value: field.value })); continue; }
      const id = 'f-' + Math.random().toString(36).slice(2);
      /* any of a few: one box each, sent as one text */
      if (k.type === 'many') {
        const chosen = String(field.value || '').split(',');
        const all = h('input', { type: 'hidden', name: field.name, value: field.value });
        const boxes = (k.options || []).map(o => { const box = h('input', { type: 'checkbox', value: o.value }); box.checked = chosen.includes(o.value); return [box, h('label', {}, box, h('span', {}, o.label))]; });
        /* few and short: buttons in one row, each pressed or not */
        const labels = boxes.map(([, label]) => label), press = boxes.length && few(k.options) ? h('div', { class: 'press' }, labels) : null;
        /* as wide as the longest word, so that none is broken */
        if (press) press.style.setProperty('--pw', Math.max(...k.options.map(o => o.label.length)) + 2 + 'ch');
        const many = h('fieldset', { class: 'many' }, h('legend', {}, field.label), all, press || labels,
          field.hint ? h('small', {}, field.hint) : null, field.error ? h('small', { class: 'err' }, field.error) : null);
        many.addEventListener('change', () => { all.value = boxes.filter(([box]) => box.checked).map(([box]) => box.value).join(','); });
        set = null; host.append(cond(field, many)); continue;
      }
      let input, box = null;
      const options = k.options || [];
      /* yes or no: both in sight, one of them pressed */
      const either = k.type === 'choice' && options.length === 2 && options.every(o => o.value === 'yes' || o.value === 'no') && options.some(o => o.value === field.value);
      if (either) input = h('div', { id, class: 'seg', role: 'radiogroup', 'aria-labelledby': id + '-l' }, options.map(o => { const one = h('input', { type: 'radio', name: field.name, value: o.value }); one.checked = o.value === field.value; return h('label', {}, one, o.label); }));
      else if (k.type === 'choice' && options.length && few(options)) { box = picks(field, options, id); input = box.querySelector(':checked') || box.querySelector('input'); }
      else if (k.type === 'date') input = h('input', { id, name: field.name, type: 'date', value: field.value, min: k.min, max: k.max });
      else if (k.type === 'decimal' || k.type === 'amount') { const one = exact(field, k, id); input = one.input; box = k.type === 'decimal' ? ruler(field, k, id, one) : one.box; }
      else if (k.type === 'file') {
        file = sender(field, k, id, b.command.id, on => { submit.disabled = on; }, () => { if (alone) f.requestSubmit(); });
        input = file.input; box = file.box;
        if (alone) file.only();
      }
      else if (k.type === 'lines') input = h('textarea', { id, name: field.name, rows: 4 }, field.value);
      else if (k.type === 'choice') {
        /* a value no option has is nothing chosen: said, not the first option by itself */
        input = h('select', { id, name: field.name }, options.some(o => o.value === field.value) ? null : h('option', { value: '' }, '–'),
          options.map(o => { const opt = h('option', { value: o.value }, o.label); if (o.value === field.value) opt.selected = true; return opt; }));
      }
      else input = h('input', { id, name: field.name, type: k.type === 'number' ? 'number' : 'text', value: field.value, min: k.min, max: k.max, inputmode: k.type === 'number' ? 'numeric' : null });
      const group = either || (box && k.type !== 'decimal' && k.type !== 'amount');
      if (field.required && !group) input.required = true;
      if (field.error) { input.setAttribute('aria-invalid', 'true'); input.setAttribute('aria-describedby', id + '-e'); }
      if (!field.group) set = null;
      else if (!set || field.group !== grouped) { set = h('fieldset', {}, h('legend', {}, field.group)); host.append(set); }
      grouped = field.group;
      (set || host).append(cond(field, h('div', { class: 'fl' }, group ? h('span', { class: 'lb', id: id + '-l' }, field.label) : h('label', { for: id, id: id + '-l' }, field.label), box || input,
        field.hint ? h('small', {}, field.hint) : null, field.error ? h('small', { class: 'err', id: id + '-e' }, field.error) : null)));
    }
    /* what is not asked for is not shown, not required and not sent: its controls are off, and on again as they were.
       The focus stays where it is: only the field that changed is touched by the person. */
    const settle = () => {
      const now = new FormData(f);
      for (const [w, node] of conds) {
        const on = (w.is || []).includes(String(now.get(w.field) || ''));
        node.hidden = !on;
        for (const el of node.querySelectorAll('input,select,textarea,button')) {
          if (!on && !el.disabled) { el.disabled = true; el.dataset.unasked = '1'; }
          else if (on && el.dataset.unasked) { el.disabled = false; delete el.dataset.unasked; }
        }
      }
    };
    if (conds.length) { settle(); f.addEventListener('change', settle); }
    if (rest) f.append(rest);
    const submit = h('button', { class: 'btn acc', type: 'submit' }, b.submit);
    submit.what = JSON.stringify(b.command);
    if (why && !wrongs) f.append(why);
    if (foot && foot.closest('.pe')) submit.replaceChildren(...words(b.submit));
    if (foot) { f.id = 'main-' + Math.random().toString(36).slice(2); submit.setAttribute('form', f.id); submit.classList.add('mainb'); foot.append(submit); }
    else f.append(h('div', { class: 'acts' }, submit));
    /* a form somebody is filling in is never replaced by a new reading */
    const touch = () => { f.dataset.touched = '1'; };
    f.addEventListener('input', touch);
    f.addEventListener('change', touch);
    f.addEventListener('submit', e => {
      e.preventDefault();
      /* the button is always at hand, the fields may not be: the first one left empty is shown */
      const empty = foot && [...f.elements].find(x => x.required && !x.disabled && !x.value.trim());
      if (empty) { empty.scrollIntoView({ block: 'center' }); empty.focus({ preventScroll: true }); return; }
      const read = () => {
        const fields = {};
        new FormData(f).forEach((v, k) => { fields[k] = String(v); });
        for (const el of f.elements) if (el.exact && !el.disabled) fields[el.name] = plain(el.value);
        return fields;
      };
      /* Enter in a field sends too: the focus leaves what was typed in */
      submit.focus({ preventScroll: true });
      if (ctx) ctx.held = submit;
      if (alone && !file.held.value) { file.pick(); return; }
      // A search opens a place: what is filled in joins its target.
      if (b.command.action === 'open') {
        const filled = Object.entries(read()).filter(([, v]) => v.trim() !== '');
        delete f.dataset.touched;
        openPlace(Object.assign({}, b.command.target, Object.fromEntries(filled)), ctx);
        return;
      }
      /* what is in it when the question is answered, not when it was asked */
      const send = () => run(b.command, read(), ctx, submit);
      if (b.command.action === 'call' && b.command.confirm) question(ask(b.command, b.submit), foot || f, submit, send, ctx);
      else send();
    });
    if (b.command.action !== 'open') submit.addEventListener('click', e => { if (strayed(ctx, submit, submit.what, e)) e.preventDefault(); });
    return h('section', { class: 'blk' + (foot && !f.querySelector('.fl,.many,.err') ? ' bare' : ''), 'data-call': b.command.action === 'call' ? b.command.id : null }, heading(b.title), b.note ? h('p', { class: 'note' }, b.note) : null, f);
  }
  /* ---------- a form that only turns things on and off (the block `switches`): each choice between yes and no and each
     option of a `many` is a switch, and a change is sent at once with the others as they stand. What comes back is read
     again where the person is; a refusal puts the switch back and says why. Any other form is drawn as a form ---------- */
  function switches(b, ctx) {
    const fields = b.fields || [], kind = f => (f.kind || {}).type;
    const either = f => kind(f) === 'choice' && (f.kind.options || []).length === 2 && f.kind.options.every(o => o.value === 'yes' || o.value === 'no');
    if (!b.command || b.command.action !== 'call' || b.command.confirm || !fields.every(f => kind(f) === 'hidden' || kind(f) === 'many' || either(f))) return form(b, ctx);
    const all = [], box = h('div', { class: 'tgs' });
    const read = () => Object.fromEntries(fields.map(f => [f.name, kind(f) === 'hidden' ? f.value
      : kind(f) === 'many' ? all.filter(s => s.field === f && s.on()).map(s => s.value).join(',')
      : all.find(s => s.field === f).on() ? 'yes' : 'no']));
    const one = (field, value, label, hint, on) => {
      const id = 'sw-' + Math.random().toString(36).slice(2);
      const sw = h('button', { class: 'tgb', type: 'button', role: 'switch', 'aria-checked': String(!!on), 'aria-labelledby': id, 'aria-describedby': hint ? id + '-h' : null }, h('span', { class: 'sw' }));
      const it = { field, value, on: () => sw.getAttribute('aria-checked') === 'true' };
      all.push(it);
      sw.addEventListener('click', async e => {
        e.stopPropagation();
        if (box.getAttribute('aria-busy') === 'true') return;
        if (!S.csrf && !S.bearer) { S.toast(T.no_session); return; }
        const was = it.on();
        sw.setAttribute('aria-checked', String(!was));
        box.setAttribute('aria-busy', 'true');
        if (ctx) ctx.held = sw;
        const r = await api('POST', '/api/v1/commands', { command: b.command, fields: read() }).catch(() => null);
        box.removeAttribute('aria-busy');
        if (r && r.ok && r.body) {
          // The views under this one may show what changed: old, whenever they come back.
          if (ctx && ctx.views && ctx.views.length) { ctx.views.forEach(v => { if (v !== topView(ctx)) v.at = 0; }); reread(ctx); }
          return;
        }
        sw.setAttribute('aria-checked', String(was));
        S.toast(S.wrong(r, ctx && ctx.name));
      });
      /* the whole line is the switch's target */
      const row = h('div', { class: 'tg' }, h('span', { class: 'tgl', id }, label), hint ? h('small', { id: id + '-h' }, hint) : null, sw);
      row.addEventListener('click', () => sw.click());
      return row;
    };
    let grouped = null;
    for (const field of fields) {
      if (kind(field) === 'hidden') continue;
      if (field.group && field.group !== grouped) box.append(h('h4', { class: 'tgg' }, field.group));
      grouped = field.group || null;
      if (kind(field) === 'many') {
        const chosen = String(field.value || '').split(',');
        for (const o of field.kind.options || []) box.append(one(field, o.value, o.label, null, chosen.includes(o.value)));
        if (field.hint) box.append(h('p', { class: 'note' }, field.hint));
      } else box.append(one(field, null, field.label, field.hint, field.value === 'yes'));
      if (field.error) box.append(h('p', { class: 'err', role: 'alert' }, field.error));
    }
    return h('section', { class: 'blk tg-blk' }, heading(b.title), b.note ? h('p', { class: 'note' }, b.note) : null, b.error ? h('p', { class: 'err', role: 'alert' }, b.error) : null, box);
  }
  /* ---------- a secret: shown once, read by a camera or copied, never read again ---------- */
  const copy = (text, then) => {
    const done = () => { S.toast(T.copied); if (then) then(); }, failed = () => S.toast(T.failed);
    if (navigator.clipboard) { navigator.clipboard.writeText(text).then(done, failed); return; }
    /* a page without TLS has no clipboard of its own: what is selected is copied */
    const from = document.activeElement, box = h('textarea', { class: 'vh', readonly: '', 'aria-hidden': 'true' });
    box.value = text;
    (from && from.parentNode || document.body).append(box);
    box.select();
    let taken = false;
    try { taken = document.execCommand('copy'); } catch (e) { /* refused */ }
    box.remove();
    if (from && from.focus) from.focus({ preventScroll: true });
    if (taken) done(); else failed();
  };
  /* the code is the server's: the page draws its squares as nodes, since its
     content policy loads pictures from this server only */
  function qrCode(box, text, label, failed) {
    api('POST', '/api/v1/qr', { text }).then(r => {
      if (!r.ok || !r.body || !r.body.path) { box.remove(); failed(); return; }
      const make = (tag, attrs) => { const el = document.createElementNS(ns, tag); for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v); return el; };
      const side = r.body.side;
      const svg = make('svg', { viewBox: `0 0 ${side} ${side}`, role: 'img', 'aria-label': label, 'shape-rendering': 'crispEdges' });
      svg.append(make('rect', { width: side, height: side, fill: '#fff' }), make('path', { d: r.body.path, fill: '#000' }));
      box.append(svg);
    }, () => { box.remove(); failed(); });
  }
  /* `alone`: the screen is this secret and nothing else, so one button ends it */
  function secret(b, ctx, alone) {
    const read = el => { const view = el.closest('.scr'); if (view) view.dataset.read = '1'; };
    const out = h('section', { class: 'blk secret' }, heading(b.title, alone ? 'h2' : 'h4'), h('p', {}, b.note));
    /* a whole file is folded away; a line is shown */
    const long = String(b.text).trim().split('\n').length > 2;
    const shown = h('div', { class: 'code' }, h('pre', { tabindex: '0', hidden: long && b.qr }, b.text));
    const take = h('button', { class: 'btn', type: 'button' }, T.secret_copy);
    take.addEventListener('click', () => copy(b.text, () => read(take)));
    const acts = h('div', { class: 'acts two' }, take);
    if (long && b.qr) {
      const see = h('button', { class: 'btn', type: 'button', 'aria-expanded': 'false' }, T.secret_show);
      const fold = open => { shown.firstChild.hidden = !open; see.textContent = open ? T.secret_hide : T.secret_show; see.setAttribute('aria-expanded', String(open)); };
      see.addEventListener('click', () => fold(shown.firstChild.hidden));
      acts.append(see);
      out.fold = fold;
    }
    if (b.qr) {
      const box = h('div', { class: 'qrc' });
      out.append(box);
      qrCode(box, b.text, b.title, () => { if (out.fold) out.fold(true); });
    }
    out.append(h('div', { class: 'once' }, warnIcon(), h('p', {}, h('strong', {}, T.secret_once), h('span', {}, T.secret_once_hint))));
    if (alone) {
      const done = h('button', { class: 'btn acc wide', type: 'button' }, T.secret_done);
      done.addEventListener('click', () => { read(done); if (!backIn(ctx)) closeWin(ctx, true); });
      out.append(done);
    }
    out.append(h('div', { class: 'rest' }, long && b.qr ? h('p', { class: 'note' }, T.secret_here) : null, shown, acts));
    return out;
  }
  const warnIcon = () => S.lineIcon('M12 4 2.8 20h18.4zM12 10v4.5M12 17.4v.1');
  /* the view a window shows, while it holds a secret nobody has taken yet */
  const unread = win => { const v = win.views[win.views.length - 1]; return v && v.node.dataset.secret && !v.node.dataset.read && !win.broken ? v : null; };
  /* leaving it is asked once: `go` leaves */
  function mayLeave(win, go) {
    const v = unread(win);
    if (!v) return true;
    const old = v.node.querySelector('.leave');
    if (old) old.remove();
    const yes = h('button', { class: 'btn danger', type: 'button' }, T.secret_go);
    const no = h('button', { class: 'btn', type: 'button' }, T.secret_stay);
    const box = h('div', { class: 'confirm leave', role: 'alertdialog', 'aria-label': T.secret_leave }, h('p', { class: 'cq' }, T.secret_leave), h('div', { class: 'acts' }, no, yes));
    no.addEventListener('click', () => box.remove());
    yes.addEventListener('click', () => { v.node.dataset.read = '1'; box.remove(); go(); });
    v.node.prepend(box);
    win.body.scrollTop = 0;
    no.focus();
    return false;
  }
  /* a number as large as the answer of a figure, which it is not: no rule of that one finds it */
  const large = fact => { const el = valueOf(fact); el.classList.replace('val', 'bv'); return el; };
  const factsOf = facts => h('dl', { class: 'facts' }, facts.map(f => h('div', {}, h('dt', {}, f.label), h('dd', {}, f.value))));
  function block(b, ctx, alone) {
    switch (b && b.type) {
      case 'secret': return secret(b, ctx, alone);
      /* its first number is there twice: among the others, and large for a window that is wide (the style shows one) */
      case 'hero': return h('section', { class: 'hero h-' + wordOf(b.health) }, b.eyebrow ? h('span', { class: 'eb' }, b.eyebrow) : null, h('p', { class: 'lead' }, b.headline),
        (b.facts || []).length ? [h('div', { class: 'hv' }, large(b.facts[0]), h('p', { class: 'nt' }, b.facts[0].label)), factsOf(b.facts)] : null);
      case 'table': {
        const drawn = table(b, ctx);
        if (b.title === T.show_internal) {
          const head = drawn.querySelector(':scope > .bh');
          if (head) head.remove();
          return h('details', { class: 'blk fold' }, h('summary', {}, b.title), drawn);
        }
        return drawn;
      }
      /* never a picture without its numbers in words */
      case 'chart': return h('section', { class: 'blk cq' }, heading(b.title), b.note ? h('p', { class: 'note' }, b.note) : null,
        b.summary ? [plot(b), h('p', { class: 'note' }, b.summary)] : null);
      case 'cards': {
        const drawn = b.style === 'row' && (b.cards || []).some(isRow);
        return h('section', { class: drawn ? 'blk cq' : 'blk' }, heading(b.title), h('div', { class: 'cards c-' + (drawn ? 'line' : b.style || 'panel') }, (b.cards || []).map(c => card(c, ctx, drawn))));
      }
      case 'days': return h('section', { class: 'blk cq' }, heading(b.title), b.note ? h('p', { class: 'note' }, b.note) : null, days(b));
      case 'countdown': return countdown(b, ctx);
      case 'reading': return readingBlock(b, ctx);
      case 'notice': {
        const copier = b.code ? h('button', { class: 'lnk', type: 'button' }, '⧉') : null;
        if (copier) { copier.setAttribute('aria-label', T.copy); copier.setAttribute('title', T.copy); copier.addEventListener('click', () => copy(b.code)); }
        const codeBox = b.code ? h('div', { class: 'code' }, h('pre', { tabindex: '0' }, b.code), copier) : null;
        const technical = codeBox && b.tone === 'failed' ? h('details', { class: 'fold' }, h('summary', {}, T.details), codeBox) : codeBox;
        return h('section', { class: 'blk notice t-' + (b.tone || 'empty') }, heading(b.title), h('p', {}, b.text), b.detail ? h('p', { class: 'note' }, b.detail) : null, technical);
      }
      case 'form': return form(b, ctx);
      /* in a detail, where the figure is one of its blocks */
      case 'figure': return ctx && figure(b, ctx, ctx.going);
      case 'log': return h('section', { class: 'blk' }, heading(b.title), b.note ? h('p', { class: 'note' }, b.note) : null,
        h('pre', { class: 'log', tabindex: '0' }, (b.lines || []).map(l => h('span', { class: 'ln s-' + (l.stream || 'output') }, l.text + '\n'))));
      default: return null;
    }
  }
  /* ---------- a place of an app (ADR 87) ---------- */
  /* where the rows of `b`, drawn as `el`, lead, in the order they are drawn */
  function leading(b, el) {
    const own = [...(b.cards || []).map(c => c.target), ...(b.rows || []).flat().map(c => c && c.type === 'open' && c.target)].filter(t => t && t.kind === 'app_screen');
    el.querySelectorAll('[data-kind=app_screen]').forEach((row, i) => { row.place = own[i]; });
  }
  const samePlace = (a, b) => !!a && !!b && a.app === b.app && a.screen === b.screen && (a.item || null) === (b.item || null);
  /* the windows with tabs, and the tab that `open` names (ADR 92) */
  const NET = 'sys:network', CODE = 'm:code';
  const tabOf = open => {
    if (/^network:/.test(open)) return { kind: 'network', tab: open.slice(8) };
    if (open === 'place:topology') return { kind: 'network', tab: 'map' };
    if (/^code:/.test(open)) return { kind: 'code', tab: open.slice(5) };
    if (/^module:/.test(open)) {
      const slug = open.slice(7);
      if (S.DATA.lab && S.DATA.network[slug]) return { kind: 'network', tab: S.DATA.network[slug] };
      if (S.DATA.code && S.DATA.code[slug]) return { kind: 'code', tab: S.DATA.code[slug] };
    }
    return null;
  };
  /* the bar of the app that `frame`, the first block of its screen, tells: two places or more */
  function placeBar(frame, ctx) {
    const places = frame.places || [];
    if (ctx && (ctx.key === 'app:' + frame.app || (ctx.key === NET && frame.app === 'network') || (ctx.key === CODE && frame.app === 'code'))) { if (ctx.name === ctx.key) ctx.name = frame.name; ctx.places = places.map(p => p.target); }
    return places.length < 2 ? null : h('nav', { class: 'pbar', 'aria-label': T.places.replace('{app}', frame.name) }, places.map(p => {
      const b = h('button', { type: 'button', 'aria-current': p.current ? 'page' : null }, p.title);
      b.addEventListener('click', () => openPlace(p.target, ctx));
      return b;
    }));
  }
  /* a screen of an app. A place has the bar of the app: at the foot of a phone,
     on the line of its heading on a computer. A detail (`over`) stands over its
     list and has none. */
  function appScreen(frame, sc, ctx, over) {
    /* the network and the code say their name over their tabs, which stand there on a phone too */
    const places = placeBar(frame, ctx), bar = over ? null : places, tabs = !!bar && (ctx.key === NET || ctx.key === CODE);
    const out = h('div', { class: 'scr place' }), flow = h('div', { class: 'pflow' });
    const foot = h('div', { class: 'pf' }), act = h('div', { class: 'pact' });
    const blocks = (sc.blocks || []).slice(1);
    /* what is written in a detail is seen whole: its button comes after the last field, and floats over none */
    if (over && blocks.some(b => b && b.type === 'form' && (b.fields || []).length)) foot.classList.add('after');
    const lead = blocks[0] && blocks[0].type === 'hero';
    out.append(h('div', { class: 'ph' }, lead && !tabs ? null : h('h2', { class: 'h1' + (tabs ? ' vh' : '') }, sc.title), bar && (tabs || !S.phone()) ? bar : null), flow);
    let main = false, drawn = 0;
    for (const b of blocks) {
      if (b && b.type === 'main') { main = !act.childNodes.length; continue; }
      const el = main && b.type === 'form' ? form(b, ctx, act) : block(b, ctx);
      main = false;
      if (!el) continue;
      leading(b, el);
      if (b.type !== 'hero' && !el.classList.contains('bare')) drawn++;
      flow.append(el);
    }
    if (drawn > 1) flow.classList.add('pcols');
    if (!blocks.length && S.failures()) flow.append(h('p', { class: 'note' }, S.failures().empty));
    if (act.childNodes.length) foot.append(act);
    if (bar && !tabs && S.phone()) foot.append(bar);
    if (foot.childNodes.length) out.append(foot);
    return out;
  }
  /* ---------- a screen with a figure (ADR 88): its answer under it, and at the foot the way back,
     the list, which holds every other block, and the one action ---------- */
  /* what a button says, and what a narrow telephone writes of it */
  const words = text => [h('span', { class: 'full' }, text), h('span', { class: 'brief', 'aria-hidden': 'true' }, S.DATA.short[text] || text.split(' ')[0])];
  const partsOf = box => [...box.querySelectorAll('.alvos [role]')];
  const stop = (parts, one) => parts.forEach(p => p.setAttribute('tabindex', p === one ? 0 : -1));
  /* from how wide a window is on, a figure that has a wide form is drawn in it */
  const ROOMY = S.ROOMY = 1100;
  /* The figure of the block `b`, drawn by the server: of the place `target`, or of `module`. `old` stands there
     until it is here; `done` is called when nothing of it moves any more. */
  function figure(b, ctx, target, module, old, done = () => { }, section = null) {
    /* one of its machines stands beside a load; a load alone stands beside its list */
    /* so does the day of the checks, whose list is what is read */
    const alone = (b.figure.kind === 'load' && !(b.figure.others || []).length) || (b.figure.kind === 'day' && module === 'monitoring');
    const wide = ctx && !S.phone() && !ctx.box && ctx.el.clientWidth >= ROOMY && S.DATA.wide.includes(b.figure.kind) && !alone;
    const box = h('figure', { class: 'fig k-' + b.figure.kind + (wide ? ' wide' : ''), role: 'img', 'aria-label': b.summary }, old);
    /* the place of an app with nothing in it: which figure it will have nobody knows */
    if (b.figure.kind === 'none') {
      const svg = document.createElementNS(svgNS, 'svg'), hole = document.createElementNS(svgNS, 'path');
      svg.setAttribute('viewBox', '0 0 390 390'); svg.setAttribute('class', 'waits none'); svg.setAttribute('aria-hidden', 'true');
      hole.setAttribute('class', 'hole'); hole.setAttribute('d', 'M55 195a140 140 0 1 1 280 0a140 140 0 1 1 -280 0z');
      svg.append(hole); box.replaceChildren(svg); done(); land();
      return box;
    }
    const { app, screen, item, machine, measure, tab, kind, repository } = target || {};
    const of = new URLSearchParams(machine ? { machine } : repository ? { repository } : app ? { app, screen } : kind === 'network' ? { network: tab } : kind === 'code' ? { code: tab } : section ? { section } : { module });
    if (item) of.set('item', item);
    if (repository && target.package) of.set('package', target.package);
    if (measure) of.set('measure', measure);
    if (wide) of.set('frame', 'wide');
    const roomed = wide && b.figure.kind === 'map';
    const ask = () => {
      /* a wide map is laid out for the room its box has: all of it in sight */
      if (roomed && box.clientWidth) { box.room = [box.clientWidth, box.clientHeight]; of.set('w', box.room[0]); of.set('h', box.room[1]); }
      read('GET', '/shell/figure?' + of).then(r => {
        const svg = r.status === 200 && new DOMParser().parseFromString(r.said, 'image/svg+xml').documentElement;
        if (svg && svg.localName === 'svg' && !svg.querySelector('parsererror')) { draw(box, svg, ctx, done); return; }
        if (!old) box.append(h('p', { class: 'nt' }, b.summary));
        done(); land();
      });
    };
    /* the room is known once the box stands in its window */
    const stands = left => (box.isConnected && box.clientWidth) || !left ? ask() : setTimeout(stands, 30, left - 1);
    if (roomed) setTimeout(stands, 0, 10); else ask();
    /* what `data-open` names, or the place in `data-target`, over this one and with a way back to the part */
    const press = part => {
      const { open, target: to } = part ? part.dataset : {};
      if (!open && !to) return;
      if (!to && within(open, ctx, part)) return;
      const go = () => to ? openPlace(JSON.parse(to), ctx) : S.open(open, null, part);
      if (!to && !/^(module|app|network|code):/.test(open)) { go(); return; }
      const at = placeOn(part);
      S.passage(box, go, { at: () => at });
    };
    box.addEventListener('touchstart', e => {
      if (ctx && e.touches[0].clientX > EDGE) S.finger(e, (dx, dy) => { if (Math.abs(dx) >= 70 && Math.abs(dx) > Math.abs(dy) * 1.4) turn(ctx, dx < 0 ? 1 : -1); });
    }, { passive: true });
    box.addEventListener('click', e => press(e.target.closest('.alvos [role]')));
    box.addEventListener('keydown', e => {
      const all = partsOf(box), i = all.indexOf(e.target), key = e.key;
      if (i < 0) return;
      /* left and right are the value of a slider */
      const by = { ArrowDown: 1, ArrowUp: -1 }[key] || (e.target.getAttribute('role') !== 'slider' && { ArrowRight: 1, ArrowLeft: -1 }[key]);
      if (by) { const next = all[(i + by + all.length) % all.length]; stop(all, next); next.focus(); }
      else if (key === 'Enter' || key === ' ') press(e.target);
      else return;
      e.preventDefault();
    });
    return box;
  }
  /* What a part opens in the window `win` itself, from where back leads to it again: a place, as the JSON of its target, another
     machine, the sheet of the row it is, or the list; false for what has a window of its own */
  function within(to, win, part) {
    if (win && to.startsWith('{')) { topView(win).left = to; place(win, JSON.parse(to)); return true; }
    const [, kind, of] = /^(machine|part|list|go):?(.*)$/s.exec(to) || [];
    if (!kind || !win) return false;
    if (kind === 'machine') other(win, of);
    else if (kind === 'go') { const row = topView(win).node.querySelectorAll('[data-tray=list] .rw')[of]; if (row) row.click(); }
    else {
      const row = kind === 'part' && topView(win).node.querySelectorAll('[data-tray=list] .rw')[of];
      if (row && row.sheet) row.sheet(part); else stand(win, 'list');
    }
    return true;
  }
  /* ---------- one machine (ADR 88) ---------- */
  /* from the figure of all of them it opens over it; from another machine it takes its place */
  function other(win, machine) {
    const at = topView(win).target;
    return at && at.kind === 'machine' ? instead(win, { ...at, machine }) : openPlace({ kind: 'machine', machine }, win);
  }
  /* the same view of another thing, or of another measure: what is drawn stays until that is here */
  async function instead(win, target) {
    const v = topView(win), { target: was, ask } = v;
    if (!was || trayOf(v.node) || JSON.stringify(was) === JSON.stringify(target)) return;
    v.target = target;
    v.ask = () => read('POST', '/api/v1/ui/open', target);
    await reread(win);
    if (v.lost && v.target === target) { v.target = was; v.ask = ask; S.toast(T.failed); }
  }
  /* the next one, or the one before it, among those of the nearest figure that has them */
  function beside(win, by) {
    const here = (topView(win).target || {}).machine;
    for (const v of [...win.views].reverse()) {
      const all = partsOf(v.node).map(p => p.dataset.open).filter(to => to && to.startsWith('machine:')).map(to => to.slice(8));
      if (all.length < 2 || !all.includes(here)) continue;
      const next = all[(all.indexOf(here) + by + all.length) % all.length];
      other(win, next).then(() => S.say(topView(win).title));
      return true;
    }
    return false;
  }
  /* the tapes of a machine: each measure against its limit, one of them chosen */
  const SIGNS = { processor: 'M3 3h18v18H3zM9 9h6v6H9z', memory: 'M5 3v18M12 3v18M19 3v18', disk: 'M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 12h.01', temperature: 'M12 3v11M12 14a3.500 3.500 0 1 0 0 7 3.500 3.500 0 0 0 0-7z' };
  function tapes(f, win) {
    if (!f.others || f.others.length < 2) return null;
    const box = h('div', { class: 'tps', role: 'radiogroup', 'aria-label': T.choose_measure }, f.others.map(m => {
      const on = m.name === f.measure, says = Number.isFinite(m.percent) ? `${m.name}, ${Math.round(m.percent)}%` : m.name;
      const b = h('button', { type: 'button', role: 'radio', 'aria-checked': String(on), tabindex: on ? 0 : -1, 'aria-label': says }, meter(m.percent, '', m.limit), h('span', {}, SIGNS[m.id] && svgOf('', '0 0 24 24', SIGNS[m.id]), m.name));
      b.firstChild.setAttribute('aria-hidden', 'true');
      b.addEventListener('click', () => instead(win, { ...topView(win).target, measure: m.id }));
      return b;
    }));
    box.addEventListener('keydown', e => {
      const all = [...box.children], by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      if (!by) return;
      e.preventDefault();
      const next = all[(all.indexOf(e.target) + by + all.length) % all.length];
      stop(all, next); next.focus(); next.click();
    });
    return box;
  }
  /* Page Down, Page Up, or a finger sideways on the figure: the next machine */
  function passes(node, win) {
    node.addEventListener('keydown', e => {
      const by = { PageDown: 1, PageUp: -1 }[e.key];
      if (by && !e.target.closest('.tray') && beside(win, by)) e.preventDefault();
    });
    const fig = node.querySelector('.fig');
    fig.addEventListener('touchstart', e => {
      const { clientX: x, clientY: y } = e.touches[0];
      if (x < 24) return;
      fig.addEventListener('touchend', ev => { const t = ev.changedTouches[0], far = t.clientX - x; if (Math.abs(far) > 70 && Math.abs(t.clientY - y) < Math.abs(far) / 2) beside(win, far < 0 ? 1 : -1); }, { once: true, passive: true });
    }, { passive: true });
    return node;
  }
  /* its ids are the window's, since two may show the same drawing; the focus stays on its part */
  function draw(box, svg, win, done) {
    const own = value => value.replace('#', `#w${win.id}-`);
    for (const el of svg.querySelectorAll('*')) for (const { name, value } of [...el.attributes]) {
      if (name === 'id') el.id = own('#' + value).slice(1);
      else if (value.startsWith('url(#') || name === 'href') el.setAttribute(name, own(value));
    }
    const at = partsOf(box).indexOf(document.activeElement), old = !S.calm() && box.querySelector('svg');
    if (!old || !morph(old, svg, done)) {
      box.replaceChildren(svg);
      if (old) svg.animate([{ opacity: .25 }, { opacity: 1 }], { duration: 420, easing: 'ease-out' });
      done();
    }
    const parts = partsOf(box), one = parts[at] || parts.find(p => p.hasAttribute('aria-current')) || parts.find(p => p.getAttribute('tabindex') === '0') || parts[0];
    if (one) {
      box.setAttribute('role', 'group'); stop(parts, one);
      if (at >= 0) one.focus({ preventScroll: true });
    }
    flow(box); land();
  }
  /* From one drawing to the next: with the same elements in the same order the numbers of their shapes move, and
     all else is the new one at once. False when they differ. A new movement ends the one that runs. */
  const SHAPE = /^(d|[rxy]|[cr][xy]|[xy][12]|width|height|points|transform|((fill|stroke)-)?opacity|stroke-(width|dasharray))$/, NUM = /-?\d*\.?\d+(?:e-?\d+)?/g;
  function morph(old, now, done) {
    const all = svg => [svg, ...svg.querySelectorAll('*')], next = all(now), moves = [], run = {}, t0 = performance.now();
    const pairs = all(old).map((e, i) => [e, next[i]]);
    if (pairs.length !== next.length || pairs.some(([e, n]) => e.tagName !== n.tagName || e.childElementCount !== n.childElementCount || (n.childElementCount && e.childNodes.length !== n.childNodes.length))) return false;
    old.run = run;
    for (const [e, n] of pairs) {
      /* that a picture did not come is of the picture, and holds until another one does */
      for (const name of e.getAttributeNames()) if (name !== 'tabindex' && name !== 'data-lost' && !n.hasAttribute(name)) e.removeAttribute(name);
      for (const { name, value } of n.attributes) {
        const was = e.getAttribute(name);
        if (was === value || name === 'tabindex') continue;
        if (SHAPE.test(name) && was && was.replace(NUM, '#') === value.replace(NUM, '#')) moves.push([e, name, value, value.split(NUM), was.match(NUM).map(Number), value.match(NUM).map(Number)]);
        else e.setAttribute(name, value);
      }
      if (!n.childElementCount) { if (e.textContent !== n.textContent) e.textContent = n.textContent; }
      else e.childNodes.forEach((t, i) => { if (t.nodeType === 3) t.data = n.childNodes[i].textContent; });
    }
    const step = now => {
      if (old.run !== run) return;
      const x = Math.min(1, Math.max(0, (now - t0) / 520)), z = 1 - (1 - x) ** 3;
      /* a 0 that becomes a 1 in a path is a flag of an arc: it has nothing between */
      for (const [e, name, value, gaps, a, b] of moves) e.setAttribute(name, x === 1 ? value : gaps.reduce((s, gap, i) => s + (name === 'd' && a[i - 1] + b[i - 1] === 1 && !(a[i - 1] * b[i - 1]) ? (z < .5 ? a : b)[i - 1] : +(a[i - 1] + (b[i - 1] - a[i - 1]) * z).toFixed(2)) + gap));
      if (x < 1) requestAnimationFrame(step); else done();
    };
    if (moves.length) requestAnimationFrame(step); else done();
    return true;
  }
  /* after each reading what flows in a figure runs for five seconds, and stops */
  function flow(box) {
    if (!box || S.calm() || !box.querySelector('.flui')) return;
    clearTimeout(box.runs); box.classList.remove('flow'); void box.offsetWidth; box.classList.add('flow');
    box.runs = setTimeout(() => box.classList.remove('flow'), 5100);
  }

  /* ---------- the passage (ADR 88): what was touched grows into the figure it opens, and back ---------- */
  const WAIT = 300, FRAMES = 12, LATE = 2000, EDGE = 22;
  const figOf = v => { const box = v && v.node.isConnected && v.node.querySelector(':scope>.fig'); return box && box.querySelector('svg') ? box : null; };
  let passing = null, land = () => { }, due = null;
  /* What was asked for and still waits for the browser's picture is done before the next thing a person does: that
     is decided from where the last one led, and not from the page as it stood before it. */
  const done = () => { if (due) due(); };
  for (const kind of ['keydown', 'pointerdown', 'touchstart']) addEventListener(kind, done, true);
  /* `go` changes the page, and may ask the server first: what is shown stays WAIT at most, and a screen that is not
     here by then, or has no figure, opens as any window. `old` is what was touched, `fresh` finds what it becomes,
     `at` the place in the figure, in percent, from which its part grows or into which it goes `back`.
     The browser takes a picture of the page before it calls what changes it, with the next frame, and may never take
     it: what a person did is done without a passage once FRAMES went by, or LATE without so many. */
  S.passage = (old, go, { fresh, at, back, fade } = {}) => {
    if (!document.startViewTransition || S.calm()) { go(); return; }
    const root = document.documentElement, me = passing = {}, now = () => figOf(topView(front() || { views: [] }));
    const only = el => { $$('.vt').forEach(x => x.classList.remove('vt')); if (el && !fade) el.classList.add('vt'); };
    const over = () => { if (passing === me) { only(null); delete root.dataset.vt; } };
    only(old);
    let gone = false;
    const v = document.startViewTransition(async () => {
      if (gone) return;
      gone = true;
      if (due === late) due = null;
      const was = now(), opened = () => { const box = now(); return box === was ? null : box; };
      const here = new Promise(done => { land = done; setTimeout(done, WAIT); });
      go();
      if (!back && !opened()) await here;
      if (passing !== me) return;
      const el = back ? fresh() : opened();
      if (!el && !back) { v.skipTransition(); return; }
      only(el);
      if (el && at) { const [x, y] = at(); root.style.setProperty('--ox', x + '%'); root.style.setProperty('--oy', y + '%'); }
      root.dataset.vt = fade ? 'troca' : !at ? '' : back ? 'sai' : 'entra';
      if (!back) el.closest('.mapp,.win').style.animation = 'none';
    });
    v.ready.catch(() => { });
    v.finished.finally(over);
    const late = () => { if (due === late) due = null; if (!gone) { gone = true; over(); go(); v.skipTransition(); } };
    const count = left => requestAnimationFrame(() => { if (!gone) { if (left) count(left - 1); else late(); } });
    count(FRAMES); setTimeout(late, LATE);
    due = late;
  };
  /* where a part is in its figure: as its painter wrote it, else its middle */
  function placeOn(part) {
    const svg = part.ownerSVGElement, { width, height } = svg.viewBox.baseVal, { ox, oy } = part.dataset;
    const box = part.closest('.fig').getBoundingClientRect(), own = part.getBoundingClientRect();
    const at = ox ? new DOMPoint(width * ox / 100, height * oy / 100).matrixTransform(svg.getScreenCTM()) : { x: own.left + own.width / 2, y: own.top + own.height / 2 };
    return [(at.x - box.left) / box.width * 100, (at.y - box.top) / box.height * 100];
  }
  /* the part of the figure of `v` that leads to `here`, a place as text */
  const kin = v => partsOf(v.node).filter(p => p.dataset.target);
  const leads = (part, here) => JSON.stringify(JSON.parse(part.dataset.target)) === here;
  const partTo = (v, here) => v && here ? kin(v).find(p => leads(p, here)) : null;
  /* up one level by `go`, the figure going back into what it was opened from */
  function away(win, go) {
    const v = topView(win), under = win.views[win.views.length - 2], box = !win.box && !win.broken && figOf(v);
    if (!box) { go(); return; }
    const part = partTo(under, v.here);
    S.passage(box, () => { if (W.get(win.key) === win) go(); }, { back: true, at: part && (() => placeOn(part)), fresh: () => under ? figOf(under) : win.from && win.from.isConnected && S.tileIn(win.from) });
  }
  /* to the next thing of the same kind: the part after this one, in the figure it was opened from */
  function turn(win, by) {
    const v = topView(win), under = win.views[win.views.length - 2];
    if (!v || !v.here || !under || win.box || win.broken || trayOf(v.node)) return false;
    const { kind } = JSON.parse(v.here), all = kin(under).filter(p => JSON.parse(p.dataset.target).kind === kind), i = all.findIndex(p => leads(p, v.here));
    if (i < 0 || all.length < 2) return false;
    S.passage(null, () => openPlace(JSON.parse(all[(i + by + all.length) % all.length].dataset.target), win, true), { fade: true });
    return true;
  }
  /* A fact as a value and its unit: "8,1 TB" of "livres" is 8,1 and "TB livres". What is no number is a name. */
  function valueOf(f, unit) {
    const [, before, value, after] = /^(?:(\D{1,3})\s)?(\S*\d\S*)(?:\s+(.+))?$/.exec(f.value) || [, , f.value];
    const n = value.length, small = [after, unit].filter(Boolean).join(' ');
    return h('p', { class: 'val ' + (n > 8 || !/\d/.test(value) ? 'vn' : n > 5 ? 'v3' : n > 3 ? 'v2' : 'v1') }, before && h('small', {}, before), h('span', {}, value), small && h('small', {}, small));
  }
  /* the first rows of a block, and a button for all of them */
  const ROWS = 8, LONG = 8, LESS = 3;
  /* `count`: what its heading says, where a row stands for more than one */
  function capped(el, most = ROWS, count = 0) {
    for (const list of el.querySelectorAll('tbody,.cards,.rows')) {
      const rest = [...list.children].slice(most);
      /* a button for one more row would take its room */
      if (rest.length < (count ? 2 : 1)) continue;
      const all = h('button', { class: 'lnk all', type: 'button' }, T.see_all.replace('{count}', count || most + rest.length));
      const hide = on => rest.forEach(row => { row.hidden = on; });
      el.whole = () => { hide(false); all.remove(); el.dataset.whole = '1'; };
      all.addEventListener('click', () => { el.whole(); (el.closest('.tray') || el).focus({ preventScroll: true }); });
      hide(true); el.append(all);
    }
    return el;
  }
  /* what stands one step behind the screen: a sheet from the foot, or a panel at the right */
  function tray(name, label, title, kids, win) {
    const close = h('button', { class: 'wc', type: 'button', 'aria-label': T.close }, xIcon());
    const head = h('h3', { class: 'h', id: `w${win.id}-${name}` }, label), grab = h('div', { class: 'pgrab' }, head, close);
    const el = h('section', { class: 'psheet tray', 'data-tray': name, role: 'region', 'aria-labelledby': head.id, tabindex: '-1' }, grab, h('div', { class: 'pb place' }, kids));
    el.opens = on => {
      el.classList.toggle('open', on); el.setAttribute('role', on ? 'dialog' : 'region'); el.setAttribute('aria-modal', on); head.textContent = on ? title : label;
      const top = trayOf(el.parentNode); for (const kid of el.parentNode.children) kid.inert = !!top && kid !== top;
      /* it goes with the words it had */
      el.classList.toggle('leaving', !on && !S.calm());
      if (el.classList.contains('leaving')) { head.textContent = title; setTimeout(() => { el.classList.remove('leaving'); if (!el.classList.contains('open')) head.textContent = label; }, 200); }
    };
    close.addEventListener('click', () => fold(win));
    S.pull(grab, el, () => fold(win));
    el.addEventListener('keydown', e => { if (el.classList.contains('open')) hold(e, el); });
    return el;
  }
  const opener = (name, win, attrs, ...kids) => {
    const b = h('button', { type: 'button', 'aria-haspopup': 'dialog', 'data-opens': name, ...attrs }, ...kids);
    b.addEventListener('click', () => stand(win, name));
    return b;
  };
  const traysOf = node => [...node.querySelectorAll(':scope>.tray.open')], trayOf = node => traysOf(node).pop();
  /* a sheet of one thing, over the list or the figure `from` is in, gone when it closes */
  function sheet(win, title, kids, from) {
    const el = tray('one', title, title, kids, win);
    el.from = from;
    from.setAttribute('aria-expanded', 'true');
    topView(win).node.append(el);
    stand(win, 'one');
  }
  /* `again`: it stood open before its screen was drawn anew */
  function stand(win, name, again) {
    const el = topView(win).node.querySelector(`:scope>[data-tray=${name}]`), veil = h('div', { class: 'pveil' });
    if (!el) return false;
    veil.addEventListener('pointerdown', e => { e.preventDefault(); fold(win); });
    el.opens(true); el.before(veil);
    if (again) { veil.style.animation = el.style.animation = 'none'; return true; }
    el.focus({ preventScroll: true });
    if (S.phone()) S.pushStep();
    return true;
  }
  /* false when none is open; `back`: the step it took is gone already */
  function fold(win, back) {
    const node = win.views.length && topView(win).node, el = node && node.isConnected && trayOf(node);
    if (!el) return false;
    el.previousSibling.remove(); el.opens(false);
    if (el.from) { el.remove(); el.from.removeAttribute('aria-expanded'); }
    const from = el.from ? el.from.isConnected && el.from : node.querySelector(`[data-opens=${el.dataset.tray}]`);
    if (from) from.focus({ preventScroll: true });
    if (S.phone() && !back) S.dropStep();
    return true;
  }
  /* `was`: the same screen as it was read before. Its answer stays until the figure has moved. */
  function figured(sc, win, was) {
    const blocks = sc.blocks, phone = S.phone(), frame = blocks[0].type === 'places' && blocks[0];
    const drawn = blocks.find(b => b.type === 'figure'), hero = blocks.find(b => b.type === 'hero') || { facts: [], eyebrow: drawn.summary };
    /* the main button, and a lesser one beside it */
    const [act, also] = blocks.filter((b, i) => b.type === 'form' && i && blocks[i - 1].type === 'main');
    /* an answer without a number: there is nothing yet, or what it is read from does not answer. How to write it in a file
       is not for a window, and what a program answered is one step behind, by its button */
    const bare = !hero.facts.length;
    const aside = b => bare && b.type === 'notice' && ['not_configured', 'failed', 'empty'].includes(b.tone), why = blocks.filter(b => aside(b) && b.tone === 'failed');
    const rest = blocks.filter(b => ![frame, drawn, hero, act, also].includes(b) && b.type !== 'main' && !aside(b));
    /* a button to the pages of a program: a card with nothing but that, after the mark of a button */
    const site = rest.find(b => b.type === 'cards' && (blocks[blocks.indexOf(b) - 1] || {}).type === 'main' && b.cards.length === 1 && b.cards[0].action && safeHref(b.cards[0].action.url));
    if (site) rest.splice(rest.indexOf(site), 1);
    const visit = cls => h('a', { class: cls, href: safeHref(site.cards[0].action.url), target: '_blank', rel: 'noopener noreferrer' }, words(site.cards[0].action.label));
    /* some places have their list in sight: what the services say under the answer, and the covers or the repositories beside it */
    const kind = drawn.figure.kind, open = SPREAD.includes(kind) ? spread(kind, rest.splice(0), win) : [];
    const here = frame && frame.places.find(p => p.current), places = frame && placeBar(frame, win), bar = here && places, back = backButton(win), facts = hero.facts.slice(0, 2), more = hero.facts.slice(2);
    const foot = h('div', { class: 'pe' }, phone && back), trays = [], first = rest.find(b => b.title && (b.rows || b.cards || []).length);
    /* a list that says itself what it counts, "6 volumes", is called by it; on a phone what only opens a place is then in it */
    const counts = b => !!b && /^\d/.test(b.title || ''), counted = counts(first);
    /* rows that only lead somewhere are no things to count: "2 certificados" of two ways to the certificates would be false */
    const ways2 = b => !!b && !b.rows && b.cards.every(c => c.target && !(c.subtitle || c.value || c.status || c.eyebrow || (c.meters || []).length || (c.lines || []).length));
    const opens = a => a && a.command.action === 'open' && !a.fields.length;
    const goes = (a, cls) => {
      const b = h('button', { class: cls, type: 'button' }, words(a.submit)), to = a.command.target;
      b.addEventListener('click', () => to.kind === 'module' && to.module === 'services' ? S.services(b) : openPlace(to, win, to.module === sc.module));
      return b;
    };
    const inside = phone && counted ? [act, also].filter(a => a && !a.error && !a.fields.some(f => f.kind.type !== 'hidden')) : [];
    if (rest.length || more.length) {
      /* called by what it counts: "5 máquinas" */
      const n = first && (first.rows || first.cards).length;
      const title = first ? first.title : T.list, next = counted && rest[rest.indexOf(first) + 1];
      const both = counts(next) && title.length + next.title.length < 26;
      const label = counted ? title + (phone && both ? ' · ' + next.title : '') : n > 1 && !ways2(first) ? n + ' ' + (/^.\p{Ll}/u.test(title) ? title[0].toLowerCase() + title.slice(1) : title) : title;
      /* the first list has the room the others leave it */
      const most = Math.max(4, LONG - rest.filter(b => b !== first && b.cards).reduce((sum, b) => sum + Math.min(LESS, b.cards.length), 0));
      /* the words of a setting and a form to fill in are no rows: each is one, which opens it */
      const further = b => !!b.title && ((b.type === 'notice' && b.tone !== 'failed') || (b.type === 'form' && b.fields.some(f => f.kind.type !== 'hidden')));
      const later = rest.filter(further);
      const kids = rest.filter(b => !further(b)).map(b => {
        const el = listed(b, win), head = el && b === first && el.querySelector('.bh');
        if (el) leading(b, el);
        if (head) head.classList.add(title === sc.title ? 'vh' : label === title || !counted ? 'own' : 'its');
        return el && capped(el, counted ? (b === first ? most : LESS) : ROWS, counts(b) ? parseInt(b.title, 10) : 0);
      });
      if (later.length) kids.push(h('section', { class: 'blk' }, h('div', { class: 'rows' }, later.map(b => drawnRow({
        name: b.title, under: b.type === 'notice' ? b.text : null, tight: true, drawn: () => [],
        rest: [() => (b.type === 'form' ? form({ ...b, title: '' }, win) : block({ ...b, title: '', text: b.detail || b.text, detail: b.detail ? null : undefined }, win))],
      }, win)))));
      if (more.length) kids.push(factsOf(more));
      if (inside.length) {
        const box = h('div', { class: 'racts' });
        kids.unshift(box, ...inside.map((a, i) => opens(a) ? (box.append(goes(a, i ? 'btn' : 'btn acc')), null) : form(a, win, box.appendChild(h('div', { class: 'pact' + (i ? ' two' : '') })))));
      }
      if (site && phone && counted) kids.unshift(h('div', { class: 'racts' }, visit(act ? 'btn' : 'btn acc')));
      foot.append(opener('list', win, { class: 'lst', 'aria-label': T.open_list.replace('{n} {things}', label) }, h('span', {}, label), lineSvg('m5 15 7-7 7 7')));
      trays.push(tray('list', label, sc.title, kids, win));
    }
    /* sent by its button, or filled in in a sheet of its own */
    let asks = null;
    if (inside.includes(act)) { /* in its list */ }
    else if (act && kind === 'decks' && !drawn.figure.decks.length) {
      /* with nothing here yet its one field is in sight, under the sentence */
      asks = form({ ...act, title: '' }, win, foot.appendChild(h('div', { class: 'pact' })));
      asks.classList.add('asks');
    }
    else if (opens(act)) foot.append(goes(act, 'btn acc mainb'));
    else if (act && (act.error || act.fields.some(f => f.kind.type !== 'hidden'))) {
      foot.append(opener('act', win, { class: 'btn acc mainb' }, words(act.submit)));
      trays.push(tray('act', act.submit, act.title || act.submit, form({ ...act, title: '', folds: true }, win), win));
    } else if (act) {
      const pact = foot.appendChild(h('div', { class: 'pact' }));
      trays.push(form(act, win, pact));
    }
    if (site && !(phone && counted)) foot.append(visit(act ? 'btn two' : 'btn acc mainb'));
    /* on a phone the lesser ones are words under the sentence */
    const ways = phone ? h('p', { class: 'ways' }) : foot;
    if (opens(also) && !inside.includes(also)) ways.append(goes(also, phone ? 'lnk' : 'btn two'));
    else if (also && !inside.includes(also) && !opens(also)) trays.push(form(also, win, ways.appendChild(h('div', { class: 'pact two' }))));
    if (why.length) { ways.append(opener('why', win, { class: 'lnk whyb' }, T.details)); trays.push(tray('why', T.details, sc.title, why.map(b => block(b, win)), win)); }
    const one = (win.going || {}).kind === 'machine';
    const old = was && was.querySelector(':scope>.fig>svg'), said = old && was.querySelector(':scope>.resp');
    const resp = h('section', { class: 'resp' },
      facts.length > 1 ? h('div', { class: 'par2' }, facts.map(f => h('div', {}, valueOf(f), h('p', { class: 'nt' }, f.label)))) : facts.map(f => valueOf(f, f.label)),
      hero.headline && h('h3', { class: 's' }, hero.headline), hero.eyebrow && h('p', { class: 'nt' }, hero.eyebrow), phone && ways.childNodes.length > 0 && ways, asks, one && tapes(drawn.figure, win));
    if (said) said.next = resp;
    /* what was said stays until the figure is at rest; whoever is on one of its tapes stays on that tape */
    const tapesOf = box => [...box.querySelectorAll('.tps button')];
    const says = () => {
      if (!said || said.next !== resp) return;
      const at = tapesOf(said).indexOf(document.activeElement);
      said.replaceWith(resp);
      if (at >= 0 && tapesOf(resp)[at]) tapesOf(resp)[at].focus({ preventScroll: true });
    };
    const section = /^s:(.+)/.exec(win.key) || (win.key === 'place:updates' && [0, 'updates']);
    const tabbed = win.key === NET || win.key === CODE;
    const node = h('div', { class: 'scr fr' + (open.length ? ' spread s-' + kind : '') + (nothingIn(drawn.figure) ? ' bare0' : '') },
      h('header', { class: 'cab' }, phone ? win.tile.cloneNode(true) : back, h('h2', { class: 'h' + (bar && !tabbed ? ' vh' : sc.title.length > (phone ? 22 : 14) ? ' long' : '') }, sc.title), bar),
      figure(drawn, win, win.going || (here && here.target), sc.module, old, says, section && section[1]),
      /* on a computer the buttons stand over the list that is in sight, and are reached before it */
      said || resp, phone ? open : foot, phone ? foot : open, trays);
    return one ? passes(node, win) : node;
  }
  /* ---------- the places whose list is in sight ---------- */
  const SPREAD = ['playing', 'trace', 'board'];
  /* whether a figure holds nothing: its place is drawn hollow */
  const nothingIn = f => f.kind === 'none' || !(f.title || f.total || f.now || ['things', 'workers', 'decks', 'days', 'points', 'arriving', 'parts', 'pools', 'devices', 'providers', 'nodes', 'spots', 'tasks'].some(k => (f[k] || []).length));
  /* what stands under the answer, and what stands beside the figure or under it */
  function spread(kind, blocks, win) {
    const under = h('div', { class: 'und' }), beside = h('div', { class: 'bes' });
    const lists = blocks.filter(b => b.type === 'cards' && b.style === 'row');
    for (const b of blocks) {
      /* the lanes of a board are its projects already, and say more */
      if (kind === 'board' && b.type === 'cards' && b.cards.every(c => c.target && c.target.kind === 'project')) continue;
      const list = lists.includes(b), host = kind === 'trace' ? beside : list ? under : beside;
      if (kind === 'trace' && list && b.cards.some(c => c.icon)) {
        const rows = h('div', { class: 'reps' }, b.cards.map(repository));
        /* the last of several is of long ago: folded, by its title */
        const far = b === lists[lists.length - 1] && lists.length > 1 && b.cards.length > 3;
        host.append(far ? h('details', { class: 'blk far' }, h('summary', {}, h('span', {}, b.title), lineSvg('m9 5 7 7-7 7')), rows) : h('section', { class: 'blk' }, heading(b.title), rows));
        continue;
      }
      const el = list ? listed(b, win) : block(b, win);
      if (el) host.append(list ? capped(el) : el);
    }
    return [under, beside].filter(el => el.childNodes.length);
  }
  /* a repository: the mark of its host, whose it is, what it is, what is open in it and when it changed */
  function repository(c) {
    const [, owner, name] = /^(.+\/)([^/]+)$/.exec(c.title) || [, '', c.title];
    const href = safeHref(c.url), kids = [c.icon && rowIcon(c.icon), h('span', { class: 'rt' }, h('b', {}, owner && h('i', {}, owner), name), c.subtitle && h('span', {}, c.subtitle)), c.eyebrow && h('span', { class: 'opn' }, c.eyebrow), c.value && h('em', {}, c.value)];
    return href ? h('a', { class: 'rep', href, target: '_blank', rel: 'noopener noreferrer' }, kids) : h('div', { class: 'rep' }, kids);
  }
  /* a place with nothing but a sentence that says so and a form is that sentence, its figure hollow, and the form behind its
     button; null for any other */
  function unbegun(sc) {
    const blocks = sc.blocks || [], frame = blocks[0] && blocks[0].type === 'places' ? [blocks[0]] : [];
    const [said, act, ...others] = blocks.filter(b => b && !['places', 'main'].includes(b.type));
    if (!said || others.length || said.type !== 'notice' || said.tone !== 'empty' || said.code || (act && (act.type !== 'form' || act.command.action === 'open'))) return null;
    /* a few words are said large, as a number is; a sentence is a sentence */
    const words = said.text.replace(/\.$/, ''), few = words.length <= 24;
    const hero = { type: 'hero', eyebrow: said.detail || '', headline: few ? '' : words, health: 'up', facts: few ? [{ value: words, label: '' }] : [] };
    return { ...sc, blocks: [...frame, { type: 'figure', summary: said.text, figure: { kind: 'none' } }, hero, ...(act ? [{ type: 'main' }, act] : [])] };
  }
  /* the exact lines of a device: a system's name stands on its first step, and the others follow. One system is shown at
     a time, and each line has its button. Null where `blocks` do not begin with such steps */
  function guide(sc, ctx) {
    const blocks = sc.blocks || [], end = blocks.findIndex(b => b.type !== 'notice' || b.tone !== 'empty'), sets = [];
    const steps = end < 0 ? blocks : blocks.slice(0, end), rest = blocks.slice(steps.length);
    for (const b of steps) { if (b.title || !sets.length) sets.push([]); sets[sets.length - 1].push(b); }
    if (steps.length < 2 || !steps.some(b => b.code) || !sets.every(set => set[0].title)) return null;
    const step = b => {
      const take = b.code && h('button', { class: 'btn', type: 'button', 'aria-label': T.copy + ': ' + b.text }, T.copy);
      if (take) take.addEventListener('click', () => copy(b.code));
      return h('li', {}, h('div', { class: 'gh' }, h('h4', {}, b.text), take), b.detail && h('p', { class: 'note' }, b.detail), b.code && h('pre', { tabindex: '0' }, b.code));
    };
    const list = h('ol', {}), names = sets.map(set => h('button', { type: 'button' }, set[0].title));
    const show = at => {
      if (ctx) ctx.system = sets[at][0].title;
      names.forEach((b, i) => { if (i === at) b.setAttribute('aria-current', 'true'); else b.removeAttribute('aria-current'); });
      list.setAttribute('aria-label', sets[at][0].title);
      list.replaceChildren(...sets[at].map(step));
    };
    names.forEach((b, i) => b.addEventListener('click', () => show(i)));
    show(Math.max(0, sets.findIndex(set => ctx && set[0].title === ctx.system)));
    return h('div', { class: 'guide' }, sets.length > 1 ? h('nav', { 'aria-label': sc.title }, names) : h('h3', {}, sets[0][0].title),
      h('div', { class: 'gb' }, list, rest.map(b => block(b, ctx))));
  }
  function screen(sc, ctx, over, old) {
    const frame = (sc.blocks || [])[0];
    /* what the one app of a section shows in it says whose it is: its name over it would only say it again */
    const all = sc.blocks || [], named = all[0] && all[0].type === 'cards' && all[0].title === T.installed && all[0].cards.length === 1 && all[0].cards[0];
    if (named && all.length > 1 && !named.target && ctx && /^s:/.test(ctx.key)) return screen({ ...sc, blocks: all.slice(1) }, ctx, over, old);
    const begins = !over && ctx && unbegun(sc);
    if (begins) return figured(begins, ctx, old);
    if (!over && ctx && (sc.blocks || []).some(b => b.type === 'figure')) return figured(sc, ctx, old);
    if (frame && frame.type === 'places') return appScreen(frame, sc, ctx, over);
    const out = h('div', { class: 'scr' });
    const first = (sc.blocks || [])[0];
    const alone = (sc.blocks || []).length === 1 && first.type === 'secret';
    if ((sc.blocks || []).some(b => b && b.type === 'secret')) out.dataset.secret = '1';
    if (!alone && (!first || first.type !== 'hero')) out.append(h('h2', { class: 'h1' }, sc.title));
    /* a block called as the screen is does not say the name again */
    const titled = out.querySelector(':scope>.h1') ? String(sc.title || '').split(' · ').pop() : null;
    const lines = guide(sc, ctx);
    if (lines) out.append(lines);
    else for (const [i, b] of (sc.blocks || []).entries()) {
      /* a form marked as one of switches is drawn so; the mark itself is nothing */
      const marked = i > 0 && b && b.type === 'form' && (sc.blocks[i - 1] || {}).type === 'switches';
      const el = marked ? switches(b, ctx) : block(b, ctx, alone);
      if (!el) continue;
      const said = titled && el.querySelector(':scope>.bh');
      if (said && said.textContent === titled) said.remove();
      out.append(el);
    }
    // A place with nothing in it says so quietly: that is no failure.
    if (!(sc.blocks || []).length && S.failures()) out.append(h('p', { class: 'note' }, S.failures().empty));
    return out;
  }

  /* ---------- commands: asked first, with the consequence written ---------- */
  function ask(cmd, label, subject) {
    const A = T.ask || {};
    /* only what ends something warns: the rest is asked in the button's own word */
    if (cmd.action === 'call' && cmd.confirm) return cmd.danger ? { q: cmd.confirm, hint: T.call_hint || '', yes: T.call_yes || T.confirm, danger: true } : { q: cmd.confirm, hint: '', yes: label, danger: false };
    const N = T.net;
    /* a network action says what it does, in the words of the classic page */
    if (N && ((cmd.action === 'network' && cmd.act) || cmd.action === 'network_form')) {
      const a = cmd.act || { source: cmd.source };
      const words = Object.assign({}, a, { source: subject || a.source, name: a.action === 'revoke_peer' ? subject || a.peer : a.name });
      if (!N[a.action]) words.source = a.source;
      return { q: (N[a.action] || N.other).replace(/\{(\w+)\}/g, (all, key) => words[key] != null ? words[key] : all), hint: N.hint, yes: N.yes, danger: a.action !== 'resume_filtering' };
    }
    const pick = { restart_workload: 'restart_workload', cancel_task: 'cancel_task', retry_task: 'retry_task' }[cmd.action] || (cmd.action === 'drain_machine' ? (cmd.drain ? 'drain' : 'resume') : null);
    const target = cmd.action === 'restart_workload' ? `${cmd.namespace}/${cmd.name}` : subject || (cmd.machine != null ? '#' + cmd.machine : '');
    if (pick && A[pick]) return { q: A[pick][0].replace('{target}', target).replace('{task}', cmd.task), hint: A[pick][1], yes: A[pick][2], danger: pick !== 'resume' };
    return { q: label + (subject ? ' ' + subject : '') + '?', hint: '', yes: T.confirm, danger: false };
  }
  /* A press draws the window anew, and the second tap of a double tap then
     lands on whatever came under the finger. For HELD after that, a pointer's
     press sends nothing but what was pressed, in the place it was pressed.
     Keys and screen readers are not held back: they press what they are on. */
  const HELD = 1000;
  function strayed(win, button, what, e) {
    if (!win || !e.detail) return false;
    const { left, top } = button.getBoundingClientRect(), last = win.pressed;
    if (last && last.drawn && performance.now() - last.drawn < HELD
      && !(last.what === what && Math.abs(last.left - left) < 8 && Math.abs(last.top - top) < 8)) return true;
    win.pressed = { what, left, top, drawn: 0 };
    return false;
  }
  /* a press drew the window anew: a command's, or one that led to a view */
  const redrawn = win => { if (win) (win.pressed = win.pressed || {}).drawn = performance.now(); };
  /* The row of the button `b` of the view `old`, or `b` itself outside a
     table, and where they are in `node`, the view drawn anew: by the command
     it held, else by the row's first cell. When fewer are alike than before,
     nobody knows which of them is gone. */
  const rowOf = b => b.closest('tr') || b;
  function foundAgain(b, old, node) {
    const nth = (of, same, one) => { const list = root => [...root.querySelectorAll(of)].filter(same); const was = list(old), now = list(node); return now.length < was.length ? null : now[was.indexOf(one)]; };
    const button = nth('button', x => x.what === b.what, b);
    if (button) return { row: rowOf(button), button };
    const was = b.closest('tr'), named = tr => tr.cells[0] ? tr.cells[0].textContent : '';
    const row = was && named(was) && nth('tbody tr', tr => named(tr) === named(was), was);
    return row ? { row, button: row.querySelectorAll('button')[[...was.querySelectorAll('button')].indexOf(b)] } : null;
  }
  function bindCommand(b, cmd, label, ctx, subject) {
    const what = b.what = JSON.stringify(cmd);
    b.addEventListener('click', e => {
      if (strayed(ctx, b, what, e)) return;
      if (ctx) ctx.held = b;
      // A call of the catalog without a question is sent at once (ADR 32).
      if (cmd.action === 'call' && !cmd.confirm) { run(cmd, {}, ctx, b); return; }
      question(ask(cmd, label, subject), b.closest('td,th,.cw,.card,.rw,.blk') || b.parentElement, b, () => run(cmd, {}, ctx, b), ctx);
    });
    return b;
  }
  function command(cmd, label, ctx, subject) {
    if (!cmd || cmd.action === 'unknown') return document.createTextNode(label);
    const b = h('button', { class: 'btn sm', type: 'button', 'aria-label': subject ? `${label} ${subject}` : label }, label);
    return bindCommand(b, cmd, label, ctx, subject);
  }
  /* the question `a` at the end of `host`, in the window `win`; its answer
     yes does `go`, and either gives the focus back to `from` */
  function question(a, host, from, go, win) {
    const old = host.querySelector(':scope > .confirm');
    if (old) old.remove();
    const yes = h('button', { class: 'btn ' + (a.danger ? 'danger' : 'acc'), type: 'button' }, a.yes);
    const no = h('button', { class: 'btn', type: 'button' }, T.cancel);
    const box = h('div', { class: 'confirm', role: 'alertdialog', 'aria-label': a.q }, h('p', { class: 'cq' }, a.q), a.hint ? h('p', { class: 'note' }, a.hint) : null, h('div', { class: 'acts' }, yes, no));
    host.append(box);
    no.addEventListener('click', () => { box.remove(); from.focus(); });
    yes.addEventListener('click', e => { if (strayed(win, yes, a.q, e)) return; box.remove(); from.focus({ preventScroll: true }); go(); });
    yes.focus();
  }
  /* a call that names no place ran where the person is: its sentence, without
     the operation's id, and the view is read again */
  function stayed(cmd, fields, r) {
    if (cmd.action !== 'call' || cmd.then || !r.ok || fields.dry_run === 'true') return null;
    const blocks = r.body.screen.blocks || [];
    const n = blocks.length === 1 ? blocks[0] : null;
    if (!n || n.type !== 'notice' || n.tone !== 'good' || n.code) return null;
    return String(n.detail || '').split(' · ').slice(1).join(' · ') || n.text;
  }
  /* a form to fill in again stands where it was sent from, and the rest of
     the view stays: false when it is not there any more */
  function formAgain(sc, from, ctx) {
    const b = (sc.blocks || []).length === 1 && sc.blocks[0];
    const old = from && from.isConnected && (from.form || from.closest('form'));
    if (!old || !b || b.type !== 'form') return false;
    const foot = from.closest('.pact');
    if (foot) foot.replaceChildren();
    /* under the heading it stands under: only the screen knows whose it is */
    const head = old.closest('.blk').querySelector('.bh');
    if (old.closest('.scr.place,.fr')) b.title = head ? head.textContent : '';
    const next = form(b, ctx, foot), f = next.querySelector('form');
    // Nothing is read over it.
    f.dataset.touched = '1';
    old.closest('.blk').replaceWith(next);
    // A yes or no is a group: what takes the focus is the one chosen.
    (f.querySelector('[aria-invalid]:not(.seg),.seg[aria-invalid] :checked') || f.querySelector('[type=submit]') || foot.querySelector('[type=submit]')).focus();
    redrawn(ctx);
    return true;
  }
  async function run(cmd, fields, ctx, from) {
    if (!S.csrf && !S.bearer) { S.toast(T.no_session); return; }
    const r = await api('POST', '/api/v1/commands', { command: cmd, fields }).catch(() => null);
    if (!r || !r.body) { S.toast(S.wrong(r, ctx && ctx.name)); return; }
    // What the server took and has not finished is looked at again soon.
    if (r.status === 202 && ctx) ctx.soon = Date.now() + SOON;
    /* what was typed was sent */
    const sent = () => { const f = from && from.closest && (from.form || from.closest('form')); if (f) delete f.dataset.touched; };
    if (r.body.outcome === 'done') { sent(); S.toast(r.body.message || T.done); openPlace(r.body.target, ctx, true); return; }
    const said = r.body.outcome === 'screen' && r.body.screen && stayed(cmd, fields, r);
    if (said) {
      sent(); S.toast(said);
      if (ctx && ctx.views.length && traysOf(topView(ctx).node).some(el => el.from)) fold(ctx);
      // The views under this one may show what changed: old, whenever they come back.
      if (ctx) { ctx.views.forEach(v => { if (v !== topView(ctx)) v.at = 0; }); reread(ctx); }
      return;
    }
    if (r.body.outcome === 'screen' && r.body.screen) {
      const again = r.status === 422, call = cmd.action === 'call';
      if (again && call && formAgain(r.body.screen, from, ctx)) return;
      show(ctx, r.body.screen.title, screen(r.body.screen, ctx, !!(ctx && ctx.box)), again && !call);
      redrawn(ctx);
      return;
    }
    S.toast(S.wrong(r, ctx && ctx.name));
    if (from && from.focus) from.focus();
  }
  async function openPlace(target, ctx, replace) {
    if (!target) return;
    if (FILED.test(target.kind)) { S.openFiles(target, document.activeElement); return; }
    if (target.kind === 'module' && target.module && !replace) { S.open('module:' + target.module, null, null); return; }
    if (target.kind === 'app_screen') { appPlace(target, ctx, replace); return; }
    if (target.kind === 'topology') target = { kind: 'network', tab: 'map' };
    if (target.kind === 'network' || target.kind === 'code') { tabPlace(target, ctx); return; }
    if (target.kind === 'settings' && !(ctx && ctx.key === 'sys:settings')) {
      const part = typeof target.part === 'string' ? target.part : '';
      if (S.open('settings' + (part ? ':' + part : ''), null, null)) return;
    }
    if (!ctx) return;
    /* these have a figure of their own, which is asked for by the place */
    if (target.kind === 'machine' || target.kind === 'packages') {
      await place(ctx, target, replace);
    } else {
      const ask = () => read('POST', '/api/v1/ui/open', target);
      await fill(ctx, ask, replace);
      const v = topView(ctx);
      if (v && v.ask === ask) v.here = JSON.stringify(target);
    }
    if (target.kind === 'notifications') S.seen(true);
    if (target.kind === 'devices') { if (S.openDevices) S.openDevices(win && win.el); else location.assign('/sessions'); return; }
  }

  /* A screen of an app opens in the window of that app. A place of its bar
     takes the place of all that is shown; any other is a detail, over the list
     it was opened from: a sheet, or in a wide window a panel beside it. */
  const DEEP = 4;
  async function appPlace(target, ctx, replace) {
    if (!ctx || ctx.key !== 'app:' + target.app) { S.go(target, document.activeElement); return; }
    const win = ctx, bar = win.places || [];
    if (!win.views.length || bar.some(p => p.screen === target.screen)) {
      const over = win.views.length - 1;
      unbox(win);
      if (over > 0) { win.views.length = 1; if (S.phone() && S.dropStep) S.dropStep(over); }
      markBar(win, target);
      const was = topView(win);
      await place(win, target, true);
      const v = topView(win);
      // Another place was asked for before this one was here: nothing of it is drawn.
      if (v === was || !samePlace(v && v.target, target)) return;
      win.body.scrollTop = 0;
      const first = !v.over && !win.broken && wide(win) && detailIn(win, v.node);
      if (first) await detail(win, first.place, true);
      return;
    }
    await detail(win, target, false, replace);
  }
  /* a tab of the network or of the code takes the place of all that is shown in its window */
  async function tabPlace(target, ctx) {
    const key = target.kind === 'code' ? CODE : NET;
    if (!ctx || ctx.key !== key) { S.go(target, document.activeElement); return; }
    const over = ctx.views.length - 1;
    unbox(ctx);
    if (over > 0) { ctx.views.length = 1; if (S.phone() && S.dropStep) S.dropStep(over); }
    markBar(ctx, target);
    await place(ctx, target, true);
    ctx.body.scrollTop = 0;
  }
  /* the place of the bar that is shown, or asked for */
  function markBar(win, target) {
    win.el.querySelectorAll('.pbar button').forEach((b, i) => { const p = (win.places || [])[i]; if (p && target && p.kind === target.kind && p.screen === target.screen && p.tab === target.tab) b.setAttribute('aria-current', 'page'); else b.removeAttribute('aria-current'); });
  }
  const wide = win => !S.phone() && !win.el.classList.contains('fw') && win.el.clientWidth >= 900;
  /* the first row of `node` that opens a detail */
  const detailIn = (win, node) => [...node.querySelectorAll('[data-kind=app_screen]')].find(row => row.place && row.place.app === win.key.slice(4) && !(win.places || []).some(p => p.screen === row.place.screen));
  /* what is shown stays until the answer is here, unless the window is empty;
     `quiet`: nobody asked for it, so nobody's focus is taken */
  async function place(win, target, replace, quiet) {
    win.going = target; win.quiet = quiet; win.keep = !win.box && win.views.length > 0;
    await fill(win, () => read('POST', '/api/v1/ui/open', target), replace);
    win.quiet = win.keep = false;
  }
  async function detail(win, target, quiet, replace) {
    const top = topView(win);
    const beside = win.box && win.box.panel && !win.box.el.contains(document.activeElement);
    // Another row of the list takes the place of what is beside it.
    if (beside) win.views = win.views.filter(v => !v.over);
    standBox(win, target);
    await place(win, target, !beside && top && top.over && (replace || win.views.length >= DEEP), quiet);
  }
  /* what stands over the list, or beside it, with its close button */
  function standBox(win, target) {
    const panel = wide(win);
    if (!win.box) {
      const close = h('button', { class: 'wc', type: 'button', 'aria-label': T.close }, xIcon());
      const body = h('div', { class: 'pb' });
      const el = h('section', panel ? { class: 'panel-in', role: 'region', 'aria-label': win.name } : { class: 'psheet', role: 'dialog', 'aria-modal': 'true', 'aria-label': win.name, tabindex: '-1' },
        h('div', { class: 'pgrab' }, close), body);
      close.addEventListener('click', () => up(win));
      win.box = { el: panel ? el : h('div', { class: 'pveil' }, el), box: el, body, panel };
      if (panel) { win.body.classList.add('duo'); win.body.append(el); }
      else {
        for (const kid of win.el.children) kid.inert = true;
        win.el.append(win.box.el);
        S.pull(el.querySelector('.pgrab'), el, () => up(win));
        win.box.el.addEventListener('pointerdown', e => { if (e.target === win.box.el) { e.preventDefault(); up(win); } });
        el.addEventListener('keydown', e => hold(e, el));
        el.focus({ preventScroll: true });
      }
    }
    if (panel) markRow(win, target);
  }
  function unbox(win) {
    if (!win.box) return;
    win.box.el.remove(); win.box = null;
    win.body.classList.remove('duo');
    for (const kid of win.el.children) kid.inert = false;
    markRow(win, null);
  }
  /* where the window draws now, and the view under what stands over it */
  const host = win => win.stage || win.body;
  const area = win => win.box ? win.box.body : host(win);
  /* puts the view in the stage; a window with a stage lets go of what it kept there first */
  function put(win, ...nodes) {
    if (!win.box && win.park) win.park();
    area(win).replaceChildren(...nodes);
  }
  const under = win => win.views.filter(v => !v.over).pop();
  const rowTo = (win, target) => [...win.body.querySelectorAll('[data-kind=app_screen]')].find(row => samePlace(row.place, target));
  function markRow(win, target) {
    win.body.querySelectorAll('[data-kind=app_screen][aria-current],.reading-word[aria-current]').forEach(row => row.removeAttribute('aria-current'));
    const row = target && rowTo(win, target);
    if (row) row.setAttribute('aria-current', 'true');
    const word = target && [...win.body.querySelectorAll('.reading-word')].find(w => w.place && (samePlace(w.place, target) || JSON.stringify(w.place) === JSON.stringify(target)));
    if (word) word.setAttribute('aria-current', 'true');
  }
  /* Tab stays inside a sheet */
  function hold(e, el) {
    if (e.key !== 'Tab') return;
    const all = [...el.querySelectorAll('a[href],button:not([disabled]),input:not([type=hidden]),select,textarea,[tabindex="0"]')].filter(x => x.offsetParent !== null);
    if (!all.length) return;
    const at = document.activeElement, first = all[0], last = all[all.length - 1];
    if (e.shiftKey && (at === first || !all.includes(at))) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && at === last) { e.preventDefault(); first.focus(); }
  }
  /* one level up by a button or a key: on a phone the step it took goes with it */
  function up(win) {
    const took = S.phone() && !win.broken && topView(win) && topView(win).over;
    if (backIn(win) && took && S.dropStep) S.dropStep();
  }
  /* what is asked for over the list and is not here yet */
  const coming = win => !!win.box && !win.broken && !(topView(win) || {}).over;
  /* While a keyboard is open the window of a place ends above it: its main
     button stands there, and its bar is away. */
  if (window.visualViewport) {
    const fitKeys = () => {
      const keys = Math.round(innerHeight - visualViewport.height - visualViewport.offsetTop);
      const open = keys > 120 && visualViewport.scale === 1;
      os.classList.toggle('keys', open);
      if (open) os.style.setProperty('--keys', keys + 'px'); else os.style.removeProperty('--keys');
    };
    visualViewport.addEventListener('resize', fitKeys);
    visualViewport.addEventListener('scroll', fitKeys);
  }

  /* ---------- a window: a stack of views, back goes up one ---------- */
  function views(win) { return win.views; }
  function show(win, title, node, replace, unasked) {
    if (!win) return;
    // A secret is left behind for good: nothing is drawn over it and kept.
    const top = win.views[win.views.length - 1], took = steps(win);
    if (top) top.scroll = (top.over && win.box ? win.box.body : win.body).scrollTop;
    if (top && (replace || top.node.dataset.secret)) win.views.pop();
    win.views.push({ title, node, over: !!win.box, target: win.going });
    win.going = null;
    // A failure drawn over a view took a step of the phone's history
    // already: the view that comes in its place keeps it, or gives it back.
    // So does one whose list was open.
    win.stepped = false;
    const by = steps(win) - took;
    if (S.phone() && by > 0) S.pushStep(); else if (S.phone()) S.dropStep(-by);
    paint(win, unasked);
  }
  /* the steps of a phone's history a window holds: one a view, a list that is open, a failure over a view */
  const steps = win => Math.max(1, win.views.length) + (win.own ? win.own.steps() : 0) + win.views.filter(v => trayOf(v.node)).length + (win.stepped ? 1 : 0);
  /* whether the person is in this window, and not in another or in a layer */
  const holds = win => win.el.classList.contains('on') && (!document.activeElement || document.activeElement === document.body || win.el.contains(document.activeElement));
  const topView = win => win.views[win.views.length - 1];
  /* the window's name over a view, and its heading: the one thing to focus */
  function dress(win, v) {
    // A window of a place is called by what it shows, not by its key.
    const tab = v.target && (v.target.kind === 'network' || v.target.kind === 'code');
    if ((win.key.startsWith('place:') || ((win.key === NET || win.key === CODE) && tab)) && v.title) win.name = v.title;
    // So is the window of an app, by its own name; Settings keeps its name.
    win.title.textContent = win.key === 'sys:settings' ? T.settings : win.key.startsWith('app:') || win.key === NET || win.key === CODE ? win.name : v.title || win.name;
    const head = v.node.querySelector('h1,h2,.lead');
    if (head) {
      head.setAttribute('tabindex', '-1');
      // The name is in the window's bar: not twice.
      if (head.classList.contains('h1') && head.textContent === win.title.textContent) head.classList.add('vh');
    }
    return head;
  }
  /* when what the window shows was read, at its foot */
  function foot(win) {
    const v = topView(win);
    const text = v && v.ask && !win.broken ? (v.lost ? T.read_failed : T.read_at).replace('{time}', S.fmt(new Date(v.at))) : '';
    win.foot.textContent = text; win.foot.hidden = !text;
    win.foot.classList.toggle('lost', !!(v && v.lost));
  }
  function paint(win, unasked) {
    const v = win.views[win.views.length - 1];
    settle(win); win.broken = null;
    // A window that came back by itself takes nobody out of another one.
    const focus = !win.quiet && (!unasked || holds(win));
    if (!v.over) unbox(win);
    const base = v.over && under(win);
    // One with a figure has no window round it.
    win.el.classList.toggle('fw', (base || v).node.classList.contains('fr'));
    if (base && !base.node.isConnected) win.body.prepend(base.node);
    if (v.over || host(win).firstChild !== v.node || host(win).childNodes.length > 1) put(win, v.node);
    tabsUp(win, (base || v).node);
    if (v.restore) { (v.over && win.box ? win.box.body : win.body).scrollTop = v.scroll || 0; v.restore = false; }
    // A place that did not come leaves the bar at the one still shown.
    markBar(win, (under(win) || v).target);
    // A tab further on in a bar that slides is brought in sight.
    const tab = (win.key === NET || win.key === CODE) && win.el.querySelector('.pbar [aria-current]');
    if (tab) tab.parentNode.scrollLeft = tab.offsetLeft - (tab.parentNode.clientWidth - tab.offsetWidth) / 2;
    const head = dress(win, v);
    if (v.over) {
      if (head) { head.id = head.id || 'd-' + Math.random().toString(36).slice(2); win.box.box.removeAttribute('aria-label'); win.box.box.setAttribute('aria-labelledby', head.id); }
      if (win.box.panel) markRow(win, v.target);
    }
    foot(win);
    if (!v.node.querySelector(':scope>.fig')) land();
    if (win.cfg) win.cfg.dataset.view = S.phone() && win.views.length <= 1 ? 'list' : 'page';
    // On a phone the app fills the screen: back is always there, and at
    // the first view it closes the app.
    win.back.hidden = !S.phone() && (win.views.length < 2 || v.over);
    win.el.setAttribute('aria-label', win.name);
    if (win.el.classList.contains('on')) $('#appname').textContent = win.name;
    if (head && focus) head.focus({ preventScroll: true });
  }
  /* The tabs of the network and of the code stand on the line of the title, where a page that scrolls does not take them along. */
  function tabsUp(win, top) {
    if ((win.key !== NET && win.key !== CODE) || S.phone()) return;
    const held = win.el.querySelector(':scope>.tb>.pbar'), bar = top.querySelector(':scope>.ph>.pbar');
    if (held && (bar || held.of !== top)) held.remove();
    if (bar) { bar.of = top; win.title.after(bar); }
  }
  /* A view read from the server is read again: when its window comes to the
     front and it is older than STALE, every EVERY while it is in front (OFTEN
     for SOON after a command that goes on by itself), and
     after a command that names no place. Never over what a person is doing: a
     form they touched or are typing in, a question, a secret. */
  const STALE = 15000, EVERY = 30000, OFTEN = 3000, SOON = 180000;
  function still(win, v) {
    const at = document.activeElement;
    // A list is still read with a panel beside it, and not under a sheet.
    const seen = topView(win) === v || (win.box && win.box.panel && under(win) === v);
    return W.get(win.key) === win && !win.el.hidden && !win.broken && document.visibilityState === 'visible'
      && seen && win.el.contains(v.node) && !v.node.dataset.secret
      && !v.node.querySelector('form[data-touched],.confirm,[data-tray=one]')
      && !(at && v.node.contains(at) && /^(input|textarea|select)$/i.test(at.tagName));
  }
  async function reread(win, age = 0, v = topView(win)) {
    if (v && v.over && win.box && win.box.panel) reread(win, age, under(win));
    if (!v || !v.ask || Date.now() - v.at < age || !still(win, v)) return;
    // What is being read may be from before the command that asks for this.
    if (v.reading) { if (!age) v.again = true; return; }
    v.reading = true;
    v.tried = Date.now();
    const turn = win.turn;
    const r = await v.ask();
    const again = v.again;
    v.reading = v.again = false;
    if (win.turn !== turn || !still(win, v)) return;
    if (again) { reread(win, 0, v); return; }
    // What is shown stays when the reading fails, and the foot says so.
    v.lost = !r.body || !Array.isArray(r.body.blocks);
    if (!v.lost) {
      v.at = Date.now() - (r.age || 0) * 1000;
      v.old = r.age > 0;
      const sig = JSON.stringify(r.body);
      if (sig !== v.sig) { v.sig = sig; redraw(win, v, r.body); if (!age) redrawn(win); } else flow(figOf(v));
    }
    foot(win);
  }
  /* the same view drawn anew: what was pressed last, when it is in sight,
     stays at its height, else the scroll does; the focus stays on it, or in
     its place among what takes it; nobody is taken out of another window */
  const FOCUSABLE = 'a[href],button,input,select,textarea,summary,[tabindex]';
  function redraw(win, v, sc) {
    const old = v.node, at = document.activeElement;
    const inside = old.contains(at);
    const place = inside ? [...old.querySelectorAll(FOCUSABLE)].indexOf(at) : -1;
    const area = v.over ? win.box.body : win.body, scroll = area.scrollTop;
    // And what scrolls inside it: a wide table on a phone, a log.
    const inner = [...old.querySelectorAll('.tw,.log,.pb')].map(el => [el.scrollLeft, el.scrollTop]);
    const held = win.held && old.contains(win.held) ? win.held : null;
    const spot = held && rowOf(held).getBoundingClientRect(), box = area.getBoundingClientRect();
    const list = node => node.querySelectorAll('.tray>.pb>*'), stood = trayOf(old);
    const whole = [...list(old)].map(el => el.dataset.whole);
    const going = win.going;
    win.going = v.target;
    v.node = screen(sc, win, v.over, old);
    win.going = going;
    list(v.node).forEach((el, i) => { if (whole[i] && el.whole) el.whole(); });
    const folds = v.node.querySelectorAll('details');
    old.querySelectorAll('details').forEach((el, i) => { if (el.open && folds[i]) folds[i].open = true; });
    // Without what stood open, its step of the phone's history goes too.
    if (stood && topView(win) === v && !stand(win, stood.dataset.tray, true) && S.phone()) S.dropStep();
    v.title = sc.title || v.title;
    old.replaceWith(v.node);
    if (!v.over) tabsUp(win, v.node);
    const head = dress(win, v);
    if (win.box && win.box.panel) markRow(win, topView(win).target);
    area.scrollTop = scroll;
    v.node.querySelectorAll('.tw,.log,.pb').forEach((el, i) => { if (inner[i]) [el.scrollLeft, el.scrollTop] = inner[i]; });
    const found = held && foundAgain(held, old, v.node);
    if (found && spot.bottom > box.top && spot.top < box.bottom) area.scrollTop += found.row.getBoundingClientRect().top - spot.top;
    win.held = (found && found.button) || null;
    if (!inside) return;
    const next = (at === held && win.held) || [...v.node.querySelectorAll(FOCUSABLE)][place] || head;
    if (next) next.focus({ preventScroll: true });
  }
  const front = () => [...W.values()].find(w => w.el.classList.contains('on') && !w.el.hidden);
  /* a moment later, so that the click that brought it forward lands first */
  const came = win => setTimeout(() => reread(win, STALE), 300);
  setInterval(() => {
    /* one shown from its last reading is being read again on the server: the new one is asked for soon */
    const win = front(), v = win && topView(win), every = win && (win.soon > Date.now() || (v && v.old)) ? OFTEN : EVERY;
    if (v && Date.now() - (v.tried || v.at) >= every) reread(win, every);
    /* so is one that stands behind another window: it says that it is being read again, and must not go on saying it */
    for (const other of W.values()) { const o = topView(other); if (other !== win && o && o.old && Date.now() - (o.tried || o.at) >= OFTEN) reread(other, OFTEN); }
  }, OFTEN);
  document.addEventListener('visibilitychange', () => { const win = front(); if (win && document.visibilityState === 'visible') came(win); });
  /* ---------- what a window shows is asked for here, and so is what went wrong ---------- */
  const PATIENCE = 45000, SLOW = 6000, AGAIN = [5000, 10000, 30000];
  const read = (method, path, body) => api(method, path, body, PATIENCE).catch(e => ({ status: 0, body: null, lost: e.name === 'TimeoutError' ? 'slow' : 'unreachable', said: String(e.message || e) }));
  /* nothing asked before may draw in the window any more */
  function settle(win) { clearTimeout(win.again); win.turn = (win.turn || 0) + 1; return win.turn; }
  /* The place of what is asked for, at once: the name of the window, a hollow disc with an arc that goes round, and what is
     being read. In a sheet or a panel, the words alone. */
  function quietLine(win, text) {
    const line = h('p', { class: 'note', role: 'status' }, text);
    if (win.box) { put(win, line); return; }
    win.el.classList.remove('fw');
    if (!win.title.textContent && win.name !== win.key) win.title.textContent = win.name;
    const svg = document.createElementNS(ns, 'svg');
    svg.setAttribute('viewBox', '0 0 390 390'); svg.setAttribute('class', 'waits'); svg.setAttribute('aria-hidden', 'true');
    for (const [cls, d] of [['hole', 'M55 195a140 140 0 1 1 280 0a140 140 0 1 1 -280 0z'], ['goes', 'M195 55A140 140 0 0 1 335 195'], ['dot', 'M335 195h.01']]) { const p = document.createElementNS(ns, 'path'); p.setAttribute('class', cls); p.setAttribute('d', d); svg.append(p); }
    put(win, svg, line);
  }
  /* what is read, in the words of the place when it has some */
  const reading = win => { const [, own] = /^(?:m|s|place):(.+)/.exec(win.key) || [], { tab } = win.going || {}, id = tab === 'machines' ? 'infra' : own; return (win.views.length < 1 && S.DATA.reading[id]) || T.loading; };
  /* asks, and draws the screen or the failure; `unasked` when the window asks
     again by itself, and what is drawn stays until there is an answer */
  async function fill(win, ask, replace, tries = 0, unasked = false) {
    const turn = settle(win);
    if (!unasked && !win.keep) quietLine(win, reading(win));
    const late = unasked ? 0 : setTimeout(() => { if (win.turn === turn && S.failures()) quietLine(win, S.failures().slow); }, SLOW);
    const r = await ask();
    clearTimeout(late);
    const gone = () => win.turn !== turn || W.get(win.key) !== win;
    if (gone()) return;
    const drawn = r.body && Array.isArray(r.body.blocks);
    /* a browser that never had the words for failures asks for them first */
    if (!drawn && r.status && !S.failures()) { await S.readFailures(); if (gone()) return; }
    if (drawn) {
      const was = win.broken;
      show(win, r.body.title, screen(r.body, win, !!win.box), replace, unasked);
      if (!unasked) redrawn(win);
      // How it was read, to read it again.
      Object.assign(topView(win), { ask, at: Date.now() - (r.age || 0) * 1000, old: r.age > 0, tried: 0, sig: JSON.stringify(r.body) });
      foot(win);
      if (was) S.poll();
      return;
    }
    failed(win, r, tries, unasked, (n, self) => fill(win, ask, replace, n, self));
  }
  function failed(win, r, tries, unasked, again) {
    land();
    const f = S.failure(r, win.name);
    if (f ? f.recovers : !r.status || [502, 503, 504].includes(r.status)) win.again = setTimeout(() => { if (W.get(win.key) === win) again(tries + 1, true); }, AGAIN[Math.min(tries, AGAIN.length - 1)]);
    const mark = f ? f.code : 'unnamed';
    if (unasked && win.broken === mark) return;
    const under = win.views.length > 0;
    if (S.phone() && under && !win.stepped && S.pushStep) { win.stepped = true; S.pushStep(); }
    const held = holds(win);
    win.broken = mark;
    if (!win.box) win.el.classList.remove('fw');
    win.back.hidden = !S.phone() && !under;
    if (!r.status) S.poll();
    if (!f) { if (!r.status) S.readFailures(); put(win, h('p', { class: 'note', role: 'alert' }, T.failed)); return; }
    const words = S.failures().do;
    const at = new Date().toISOString();
    const does = {
      retry: () => again(0, false),
      back: () => { if (!backOut(win)) closeWin(win); },
      sign_in: () => { location.href = '/login?next=/shell'; },
      // The state of the services is not among what a member reads.
      status: S.DATA.lab ? e => S.services(e.currentTarget) : null,
      report: S.failures().reports ? e => S.report(win, f, at, e.currentTarget) : null,
    };
    const keys = [...f.remedies, 'report'].filter(k => does[k]).map((k, i) => {
      const b = h('button', { class: i ? 'btn' : 'btn acc', type: 'button', 'data-do': k }, words[k]);
      b.addEventListener('click', does[k]);
      return b;
    });
    const said = h('pre', { class: 'said', tabindex: '0', hidden: true }, [r.status ? 'HTTP ' + r.status : null, (r.body && r.body.error) || (r.said || '').trim().slice(0, 600)].filter(Boolean).join('\n'));
    const details = h('button', { class: 'btn', type: 'button', 'data-do': 'details', 'aria-expanded': 'false' }, words.details);
    details.addEventListener('click', () => { said.hidden = !said.hidden; details.setAttribute('aria-expanded', String(!said.hidden)); });
    keys.push(details);
    const acts = h('div', { class: 'acts' }, keys);
    /* a remote has only arrows: they walk the actions */
    acts.addEventListener('keydown', e => {
      const by = { ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 }[e.key];
      const at = keys.indexOf(document.activeElement);
      if (!by || e.altKey || at < 0) return;
      e.preventDefault();
      keys[(at + by + keys.length) % keys.length].focus();
    });
    foot(win);
    put(win, h('div', { class: 'fail', role: 'alert', 'data-kind': f.kind },
      h('h2', { class: 'h1' }, f.title), h('p', {}, f.text), acts, h('p', { class: 'fcode' }, S.failures().code + ' ', h('code', {}, f.code)), said));
    if (held && !win.quiet) keys[0].focus({ preventScroll: true });
  }
  /* ---------- reporting a failure (ADR 60): the person sees all that would be
     sent, may add a line, and sends it to their own server ---------- */
  /* the last ten windows opened, as words of the application: never a name of
     the house or of what a window held */
  const trail = [];
  function placeOf(key) {
    const own = /^(?:m:|sys:|place:)([a-z_]+)$/.exec(key);
    if (own) return own[1];
    return { s: 'section', app: 'app', svc: 'service' }[key.split(':')[0]] || 'window';
  }
  /* a browser and a system, short: a user agent holds more than is needed */
  function system() {
    const ua = navigator.userAgent;
    const found = ['Edg', 'OPR', 'Firefox', 'Chrome', 'Version'].map(n => [n, new RegExp(n + '/(\\d+)').exec(ua)]).find(x => x[1]);
    const browser = found ? `${{ Edg: 'Edge', OPR: 'Opera', Version: 'Safari' }[found[0]] || found[0]} ${found[1][1]}` : 'Browser';
    const on = [['Tizen', /Tizen/], ['webOS', /Web0S|webOS/], ['Android', /Android/], ['iOS', /iPhone|iPad/], ['Windows', /Windows/], ['ChromeOS', /CrOS/], ['macOS', /Mac OS X/], ['Linux', /Linux/]].find(x => x[1].test(ua));
    return on ? `${browser}, ${on[0]}` : browser;
  }
  S.report = (win, f, at, opener) => {
    const words = S.failures();
    const sent = { client: 'web', version: words.version, system: system(), place: placeOf(win.key), code: f.code, at, steps: trail.slice() };
    const lines = [['application', T.report_web], ['version', sent.version], ['system', sent.system], ['place', sent.place], ['code', sent.code], ['time', sent.at], ['steps', sent.steps.join(' → ')]];
    const note = h('textarea', { id: 'r-note', rows: '3', maxlength: '500' });
    const send = h('button', { class: 'btn acc', type: 'submit' }, words.do.send);
    const cancel = h('button', { class: 'btn', type: 'button' }, T.cancel);
    const said = h('p', { class: 'note', role: 'status' });
    const form = h('form', { class: 'frm report', novalidate: true }, h('h2', {}, words.do.report), h('p', { class: 'note' }, T.report_preview),
      h('dl', {}, lines.map(([name, value]) => h('div', {}, h('dt', {}, T['report_' + name]), h('dd', { 'data-field': name }, value)))),
      h('div', { class: 'fl' }, h('label', { for: 'r-note' }, T.report_note), note), said, h('div', { class: 'acts' }, send, cancel));
    S.layer('panel glass', form, opener, { label: words.do.report, modal: true });
    cancel.addEventListener('click', () => S.closeLayer());
    form.addEventListener('submit', async e => {
      e.preventDefault();
      if (!S.csrf && !S.bearer) { S.toast(T.no_session); return; }
      send.disabled = true;
      const line = note.value.trim();
      const r = await api('POST', '/api/v1/reports', line ? Object.assign({ note: line }, sent) : sent, PATIENCE).catch(() => null);
      if (r && r.status === 201) { if (form.isConnected) S.closeLayer(); S.toast(words.sent); return; }
      send.disabled = false;
      said.textContent = [T.report_not_sent, r && r.body && r.body.error].filter(Boolean).join(' ');
    });
    send.focus();
  };
  /* from a failure to the view it was drawn over */
  function backOut(win) {
    if (!win.broken || !win.views.length) return false;
    if (win.stepped && S.dropStep) S.dropStep();
    win.stepped = false;
    paint(win); return true;
  }
  /* back from what a figure led to, the focus is where it left: a machine's row, or the part */
  function led(win, target) {
    const { node, left } = topView(win), to = target && target.kind === 'machine' ? 'machine:' + target.machine : left;
    if (!to) return;
    const own = `[data-open="${CSS.escape(to)}"]`, open = trayOf(node);
    const one = (open && open.querySelector('.rw' + own)) || node.querySelector('.alvos ' + own);
    if (!one) return;
    if (!open) stop(partsOf(node), one);
    one.focus({ preventScroll: !open });
  }
  function backIn(win) {
    const to = win && win.box && ((topView(win) || {}).over ? topView(win).target : win.going);
    const row = () => { const one = to && rowTo(win, to); if (one && !win.box) one.focus({ preventScroll: true }); };
    if (win && coming(win)) { win.going = null; paint(win); row(); return true; }
    if (win && backOut(win)) { row(); return true; }
    if (!win || win.views.length < 2) return false;
    if (!mayLeave(win, () => backIn(win))) return true;
    const left = win.views.pop();
    if (topView(win)) topView(win).restore = true;
    paint(win); row(); came(win);
    const part = partTo(topView(win), left.here);
    if (part) { stop(partsOf(topView(win).node), part); part.focus({ preventScroll: true }); }
    else led(win, left.target);
    return true;
  }

  function dockMark() {
    $$('#dock .di.tmp').forEach(d => d.remove());
    $$('#dock .di[data-key]').forEach(d => d.classList.toggle('open', W.has(d.dataset.key)));
    const caps = $('#dock .caps');
    for (const [key, win] of W) {
      if ($(`#dock .di[data-key="${CSS.escape(key)}"]`)) continue;
      const d = h('button', { class: 'di tmp open', 'data-key': key, 'aria-label': win.name }, win.tile.cloneNode(true), h('span', { class: 'tip', 'aria-hidden': 'true' }, win.name), h('i', { class: 'run' }));
      d.addEventListener('click', () => restore(win));
      caps.append(d);
    }
    $$('#dock .di[data-key]').forEach(d => { if (!d.querySelector('.run')) d.append(h('i', { class: 'run' })); });
  }
  function focusWin(win) {
    if (!win.el.classList.contains('on')) came(win);
    for (const w of W.values()) w.el.classList.toggle('on', w === win);
    win.el.style.zIndex = ++Z;
    $('#appname').textContent = win.name;
    settled();
  }
  /* which window is in front, or how many there are, has changed */
  const settled = () => { if (S.settled) S.settled(); };
  function restore(win) { win.el.hidden = false; focusWin(win); win.el.focus(); came(win); }
  /* out of an app that a group opened, back is that group: `up` says so. `swap`: on a phone another window
     takes its place, and its step of the history */
  function closeWin(win, sure, up, swap) {
    if (sure !== true && !mayLeave(win, () => closeWin(win, true, up, swap))) return;
    W.delete(win.key);
    win.el.remove();
    dockMark();
    const top = [...W.values()].filter(w => !w.el.hidden).sort((a, b) => b.el.style.zIndex - a.el.style.zIndex)[0];
    if (top) focusWin(top); else { $('#appname').textContent = ''; settled(); }
    const group = up === true && toGroup(win);
    if (S.phone()) { const kept = swap && !S.carry; if (kept) S.carry = true; S.dropStep(steps(win) - (group ? 1 : 0) - (kept ? 1 : 0)); }
    if (win.from && win.from.isConnected) win.from.focus({ preventScroll: true });
    if (group) group(S.phone());
  }
  function toGroup(win) {
    if (!win.within || W.size || !document.getElementById('group-' + win.within)) return null;
    return carried => S.openGroup(win.within, $(`#pages [data-group="${CSS.escape(win.within)}"]`) || $('#pages'), carried);
  }
  /* one level up by a button or a key, or out of the window: the step it took goes with it */
  const level = win => (win.own && win.own.back()) || away(win, () => {
    const views = win.views.length;
    if (!backIn(win)) closeWin(win, false, true);
    else if (win.views.length < views && S.phone() && S.dropStep) S.dropStep();
  });
  /* back, by a key or by a finger from the left edge: what stands over the screen first */
  const reads = win => win.views.length && !win.box && win.body.querySelector(':scope>.waits');
  function goBack(win) {
    if (win.box) up(win);
    /* a screen still being read is given up: the one it was asked for from is there again */
    else if (reads(win)) paint(win);
    else if (!fold(win)) level(win);
  }
  $('#wins').addEventListener('touchstart', e => {
    const win = front();
    if (win && S.phone() && e.touches[0].clientX <= EDGE) S.finger(e, (dx, dy) => { if (dx >= 60 && dx > Math.abs(dy) && W.get(win.key) === win) goBack(win); });
  }, { passive: true });
  function backButton(win) {
    const b = h('button', { class: 'wc bk', type: 'button', 'aria-label': T.back }, backIcon());
    b.addEventListener('click', () => level(win));
    return b;
  }
  function minimize(win) {
    win.el.hidden = true;
    const top = [...W.values()].filter(w => !w.el.hidden).sort((a, b) => b.el.style.zIndex - a.el.style.zIndex)[0];
    if (top) focusWin(top); else { $('#appname').textContent = ''; settled(); }
    const d = $(`#dock .di[data-key="${CSS.escape(win.key)}"]`);
    if (d) d.focus();
  }
  /* a window no icon opens has the sign of its action, or the mark of the system */
  const signed = key => h('span', { class: 'ic sys g-app' }, S.actionIcon((S.DATA.actions.find(a => a.id === key) || {}).icon));
  function tileOf(el, key) {
    const own = el && el.querySelector && el.querySelector('.ic:not(.dl)');
    if (own) return own.cloneNode(true);
    /* its icon in the launcher, before the small dial it has in a group */
    const any = [...document.querySelectorAll('template#launcher, template')].map(t => t.content.querySelector(`[data-key="${CSS.escape(key)}"] .ic:not(.dl), [data-open="${CSS.escape(key)}"] .ic:not(.dl)`)).find(Boolean);
    return any ? any.cloneNode(true) : signed(key);
  }
  function nameOf(el, key) {
    if (el && el.dataset && el.dataset.name) return el.dataset.name;
    const any = [...document.querySelectorAll('template')].map(t => t.content.querySelector(`[data-key="${CSS.escape(key)}"]`)).find(Boolean);
    return any ? any.dataset.name : key;
  }
  function makeWin(key, name, tile, from) {
    const close = h('button', { class: 'wc', 'aria-label': T.close }, S.glyph('#b-done svg'));
    close.replaceChildren(xIcon());
    const min = h('button', { class: 'wc', 'aria-label': T.minimize }, minusIcon());
    const half = h('button', { class: 'wc', 'aria-label': T.half, 'data-place': 'half' }, lineSvg('M4 5h16v14H4zM12 5v14'));
    const full = h('button', { class: 'wc', 'aria-label': T.full, 'data-place': 'full' }, lineSvg('M5 5h14v14H5z'));
    const win = { key, id: ++made, name, tile, from, within: S.within, views: [] }, phone = S.phone();
    const back = backButton(win);
    const title = h('span', { class: 'tt' });
    /* on a phone the title stands beside the icon of its app, and the way back is under the thumb */
    const tb = h('div', { class: 'tb' }, tile.cloneNode(true), phone ? null : back, title, phone ? null : h('div', { class: 'ctl2' }, min, half, full, close));
    const body = h('div', { class: 'wb' });
    const read = h('p', { class: 'foot', 'aria-live': 'off', hidden: true });
    const tabbed = key === NET || key === CODE;
    const el = h('section', { class: (S.phone() ? 'mapp' : 'win v') + (key.startsWith('app:') || tabbed ? ' appw' : '') + (tabbed ? ' netw' : ''), role: 'dialog', 'aria-label': name, tabindex: '-1' }, phone ? null : h('i', { class: 'gl' }), tb, body, read, phone ? h('div', { class: 'pe' }, back) : null);
    Object.assign(win, { el, body, title, back, foot: read });
    close.addEventListener('click', () => closeWin(win));
    min.addEventListener('click', () => minimize(win));
    back.hidden = !phone;
    el.addEventListener('pointerdown', () => { if (!el.classList.contains('on')) focusWin(win); });
    el.addEventListener('focusin', () => { if (!el.classList.contains('on')) focusWin(win); });
    el.addEventListener('keydown', e => {
      const by = { PageDown: 1, PageUp: -1 }[e.key];
      if (by && !/^(input|select|textarea)$/i.test(e.target.tagName) && turn(win, by)) e.preventDefault();
    });
    $('#wins').append(el);
    if (!phone) {
      if (S.placed) S.placed(win, tb);
    } else if (S.carry) S.carry = false;
    else if (S.pushStep) S.pushStep();
    W.set(key, win);
    focusWin(win);
    dockMark();
    el.focus({ preventScroll: true });
    return win;
  }
  const ns = 'http://www.w3.org/2000/svg';
  function lineSvg(d) { const s = document.createElementNS(ns, 'svg'); s.setAttribute('viewBox', '0 0 24 24'); s.setAttribute('fill', 'none'); s.setAttribute('stroke', 'currentColor'); s.setAttribute('stroke-width', '3'); s.setAttribute('stroke-linecap', 'round'); s.setAttribute('aria-hidden', 'true'); const p = document.createElementNS(ns, 'path'); p.setAttribute('d', d); s.append(p); return s; }
  const xIcon = () => lineSvg('M6 6l12 12M18 6 6 18');
  const minusIcon = () => lineSvg('M5 12h14');
  const backIcon = () => lineSvg('m15 5-7 7 7 7');
  async function loadScreen(win, path) {
    win.views = [];
    await fill(win, () => read('GET', path), true);
  }

  /* ---------- Services: by function or by machine, then the sheet of one service ---------- */
  function services(win, pick) {
    const node = $('#services').content.cloneNode(true);
    const root = node.querySelector('.svc');
    const aside = root.querySelector('.sfi');
    const grid = root.querySelector('.svg');
    const title = root.querySelector('.svh .h1');
    root.querySelectorAll('.sb').forEach(b => b.addEventListener('click', () => {
      root.querySelectorAll('.sb').forEach(x => x.setAttribute('aria-current', String(x === b)));
      const f = b.dataset.filter;
      title.textContent = b.querySelector('span:last-child').textContent;
      grid.querySelectorAll('.sv').forEach(s => {
        s.hidden = !(f === 'all' || (f.startsWith('f:') && s.dataset.f.split(' ').includes(f.slice(2))) || (f.startsWith('m:') && (s.dataset.m || '').split('|').includes(f.slice(2))));
      });
    }));
    root.querySelectorAll('[data-look]').forEach(b => b.addEventListener('click', () => {
      root.querySelectorAll('[data-look]').forEach(x => x.setAttribute('aria-pressed', String(x === b)));
      grid.classList.toggle('as-list', b.dataset.look === 'list');
    }));
    const sheet = id => {
      const tpl = document.getElementById('svc-' + id);
      if (!tpl) return;
      grid.querySelectorAll('.sv').forEach(s => s.setAttribute('aria-pressed', String(s.dataset.svc === id)));
      const content = tpl.content.cloneNode(true);
      content.querySelectorAll('a[data-open]').forEach(a => a.addEventListener('click', e => { e.preventDefault(); S.activate(a, a); }));
      if (S.phone()) { const n = h('div', { class: 'sheet' }, content); show(win, nameOf(null, 'svc:' + id) || '', n); return; }
      aside.replaceChildren(content); aside.hidden = false;
      const head = aside.querySelector('.h1'); if (head) { head.setAttribute('tabindex', '-1'); head.focus(); }
    };
    grid.querySelectorAll('.sv[data-svc]').forEach(s => s.addEventListener('click', () => sheet(s.dataset.svc)));
    show(win, T.services, root, true);
    if (pick) sheet(pick);
  }

  /* ---------- what an app opens ---------- */
  /* a phone shows one window: the others leave, and what was touched in one of them gives way to what opened it */
  function clear(key, from) {
    if (!S.phone()) return from;
    for (const w of [...W.values()]) if (w.key !== key) { if (from && w.el.contains(from)) from = w.from; closeWin(w, false, false, true); }
    if (S.carry && W.has(key)) { S.carry = false; S.dropStep(); }
    return from;
  }
  /* the files have a window that draws itself: files.js, and what goes with it, read when it is first opened */
  const FILED = /^(folder|file|file_search)$/, FILES = ['files-parts.js', 'files.js', 'files-do.js', 'files-send.js', 'files-see.js'];
  let filing = null;
  const asset = (tag, attrs) => new Promise((yes, no) => { const el = h(tag, attrs); el.onload = yes; el.onerror = no; document.head.append(el); });
  const readFiles = () => filing || (filing = Promise.all([asset('link', { rel: 'stylesheet', href: '/shell/assets/files.css' }), FILES.reduce((all, name) => all.then(() => asset('script', { src: '/shell/assets/' + name })), Promise.resolve())]).catch(() => { filing = null; }));
  /* `target`: a shared folder, a folder in it or a file, as a block names it; without it, where they were left */
  S.openFiles = async (target, from) => {
    const key = 's:files';
    from = clear(key, from);
    const reopen = { open: 'section:files', files: target ? JSON.parse(JSON.stringify(target)) : null };
    let win = W.get(key);
    if (win) { win.reopen = reopen; restore(win); } else { win = makeWin(key, S.DATA.files.home, tileOf(null, key), from); win.reopen = reopen; quietLine(win, T.loading); }
    await readFiles();
    if (W.get(key) !== win) return;
    if (S.files) S.files.open(win, target);
    else failed(win, { status: 0, lost: 'unreachable' }, 0, false, () => { closeWin(win); S.openFiles(target, from); });
  };
  S.open = (open, el, from) => {
    if (!open || open === 'url') return false;
    if (open === 'section:files' || open.startsWith('folder:')) { S.openFiles(open.startsWith('folder:') ? { kind: 'folder', source: open.slice(7), path: '' } : null, from || el); return true; }
    if (open.startsWith('settings:')) {
      const part = open.slice(9);
      if (!S.settings || !part) return false;
      if (!S.open('settings', el, from)) return false;
      const win = W.get('sys:settings'), root = win && win.el.querySelector('.cfg');
      const button = root && root.querySelector(`.sb[data-place="${CSS.escape(part)}"]`);
      if (button) button.click();
      return !!button;
    }
    if (open === 'settings' && !S.settings) return false;
    const tab = tabOf(open);
    if (tab) { S.go(tab, from || el); return true; }
    const key = open.startsWith('service:') || open === 'services' ? 'sys:services' : open === 'settings' ? 'sys:settings' : (el && el.dataset.key) || open.replace('module:', 'm:').replace('section:', 's:').replace(/^(app:[^/]+)\/.*/, '$1');
    from = clear(key, from);
    trail.push(placeOf(key));
    if (trail.length > 10) trail.shift();
    let win = W.get(key);
    if (win) { win.reopen = { open }; restore(win); if (open.startsWith('service:')) services(win, open.slice(8)); return true; }
    win = makeWin(key, key === 'sys:services' ? T.services : key === 'sys:settings' ? T.settings : nameOf(el, key), tileOf(el, key), from || el);
    win.reopen = { open };
    if (open.startsWith('module:')) loadScreen(win, '/api/v1/ui/' + encodeURIComponent(open.slice(7)));
    else if (open.startsWith('section:')) loadScreen(win, '/api/v1/sections/' + encodeURIComponent(open.slice(8)) + '/screen');
    else if (open === 'services' || open.startsWith('service:')) services(win, open.startsWith('service:') ? open.slice(8) : null);
    else if (open === 'settings') S.settings(win);
    else if (open.startsWith('place:')) openPlace({ kind: open.slice(6) }, win, true);
    else if (open.startsWith('app:')) { const [app, first] = open.slice(4).split('/'); openPlace({ kind: 'app_screen', app, screen: first, item: null }, win, true); }
    return true;
  };
  S.services = from => S.open('services', null, from);
  /* a place a notice names, in a window of its own */
  S.go = (target, from) => {
    if (target.kind === 'devices') { if (S.openDevices) S.openDevices(from); else location.assign('/sessions'); return; }
    if (FILED.test(target.kind)) { S.openFiles(target, from); return; }
    if (target.kind === 'module' && target.module) { S.open('module:' + target.module, tabOf('module:' + target.module) ? null : tileOf(null, 'm:' + target.module), from); return; }
    if (target.kind === 'settings') { const part = typeof target.part === 'string' ? target.part : ''; S.open('settings' + (part ? ':' + part : ''), null, from); return; }
    if (target.kind === 'topology') target = { kind: 'network', tab: 'map' };
    const net = target.kind === 'network', code = target.kind === 'code', own = net || code || target.kind === 'app_screen', key = net ? NET : code ? CODE : own ? 'app:' + target.app : 'place:' + target.kind;
    from = clear(key, from);
    if (net || code) { trail.push(placeOf(key)); if (trail.length > 10) trail.shift(); }
    const reopen = { target: JSON.parse(JSON.stringify(target)) };
    let win = W.get(key);
    if (win) { win.reopen = reopen; restore(win); }
    else { win = makeWin(key, own ? nameOf(null, key) : T.notice, own ? tileOf(null, key) : signed(key), from); win.reopen = reopen; }
    openPlace(target, win, true);
  };
  const fromHash = () => { if (location.hash === '#settings') S.open('settings', null, $('#b-brand')); };
  addEventListener('hashchange', fromHash);
  /* the window is wider or narrower than its figure was drawn for */
  const fitted = win => { const v = topView(win); if (v && figOf(v)) { v.sig = ''; reread(win); } };
  S.window = { show, screen, paint, closeWin, W, focusWin, makeWin, openPlace, minimize, front, fitted };
  S.dockMark = dockMark;
  new MutationObserver(all => {
    for (const m of all) {
      if (m.type === 'childList' && [...m.addedNodes, ...m.removedNodes].some(n => n.nodeType === 1 && n.matches && n.matches('.win,.mapp'))) { queueSave(); return; }
      if (m.type === 'attributes' && m.target.nodeType === 1 && m.target.matches && m.target.matches('.win,.mapp')) { queueSave(); return; }
    }
  }).observe($('#wins'), { childList: true, subtree: true, attributes: true, attributeFilter: ['hidden', 'class', 'style', 'data-place'] });
  addEventListener('pagehide', () => { clearTimeout(saving); saving = null; saveWindows(); });
  addEventListener('beforeunload', () => { clearTimeout(saving); saving = null; saveWindows(); });
  document.addEventListener('submit', e => {
    const form = e.target;
    if (form && form.matches && form.matches('form[action="/logout"]')) forgetWindows();
  }, true);
  const start = () => { restoreWindows(); fromHash(); };
  if (document.readyState === 'complete') start();
  else addEventListener('DOMContentLoaded', start, { once: true });
  /* the dock: an open app's icon brings its window back */
  $('#dock').addEventListener('click', e => {
    const d = e.target.closest('.di[data-key]');
    if (!d || d.classList.contains('tmp')) return;
    const win = W.get(d.dataset.key);
    if (win && !(S.editing && S.editing())) { e.preventDefault(); e.stopPropagation(); if (win.el.hidden || !win.el.classList.contains('on')) restore(win); else minimize(win); }
  }, true);
  /* `moved`: the browser drew the way back itself */
  S.back = moved => {
    done();
    const win = [...W.values()].sort((a, b) => b.el.style.zIndex - a.el.style.zIndex)[0];
    if (!win) return;
    // What draws its own places goes back among them first.
    if (win.own && win.own.back(true)) return;
    // Closed before it was here, a detail gives its window the step back.
    if (coming(win)) { if (S.phone() && S.pushStep) S.pushStep(); backIn(win); return; }
    /* So does a screen that is still being read: it is given up, and the one it was asked for from is there again. */
    if (reads(win)) { if (S.phone() && S.pushStep) S.pushStep(); paint(win); return; }
    if (fold(win, true)) return;
    win.stepped = false; // the browser took the step back itself
    if (unread(win)) {
      // Asked first: the step stays until the person says to leave.
      if (S.phone() && S.pushStep) S.pushStep();
      mayLeave(win, () => { if (!backIn(win)) closeWin(win, true); else if (S.phone() && S.dropStep) S.dropStep(); });
      return;
    }
    const go = () => { if (!backIn(win)) { W.delete(win.key); win.el.remove(); dockMark(); $('#appname').textContent = ''; settled(); if (win.from && win.from.isConnected) win.from.focus(); const group = toGroup(win); if (group) group(); } };
    if (moved) go(); else away(win, go);
  };
  S.escape = () => {
    const win = [...W.values()].filter(w => !w.el.hidden && w.el.classList.contains('on'))[0];
    if (!win) return;
    /* While a screen is read what held the focus is gone, and nothing holds it: the key is for the window in front. */
    const at = document.activeElement;
    if (at && at !== document.body && !win.el.contains(at)) return;
    goBack(win);
  };
  /* Study: space shows the answer and 1 to 4 grade the card, while no field has the focus. */
  document.addEventListener('keydown', e => {
    const at = document.activeElement;
    if (e.ctrlKey || e.metaKey || e.altKey || S.layered() || (at && (/^(input|textarea|select)$/i.test(at.tagName || '') || at.isContentEditable))) return;
    const win = [...W.values()].filter(w => !w.el.hidden && w.el.classList.contains('on')).sort((a, b) => b.el.style.zIndex - a.el.style.zIndex)[0];
    if (!win) return;
    const node = win.box ? win.box.body : topView(win) ? topView(win).node : win.body;
    const click = b => { if (b) { e.preventDefault(); b.click(); return true; } return false; };
    const by = { '1': 'again', '2': 'hard', '3': 'good', '4': 'easy' }[e.key];
    const find = match => [...node.querySelectorAll('button')].find(b => {
      let c; try { c = JSON.parse(b.what || 'null'); } catch (_) { return false; }
      return c && match(c);
    });
    if (by) return void click(find(c => c.action === 'call' && c.id === 'study_review' && c.arguments && c.arguments.grade === by));
    if (e.key === ' ' || e.key === 'Spacebar') click(find(c => c.action === 'open' && c.target && c.target.kind === 'study_review' && c.target.card != null));
  });
})();

/* ---------- Settings: Appearance and the theme editor ----------
   Every choice goes to the server, which reads it with the core's strict
   reader; colours, contrast and fixes are computed there, never here. */
(() => {
  const S = window.paapeosShell;
  if (!S || !S.window) return;
  const { h, api, $, T } = S;
  let BUILT = null;
  const builtIns = async () => {
    if (!BUILT) { const r = await api('GET', '/api/v1/shell/themes').catch(() => null); BUILT = r && r.ok ? r.body : { built_in: [] }; }
    return BUILT;
  };
  const night = () => matchMedia('(prefers-color-scheme: dark)').matches;
  const base = () => getComputedStyle(document.documentElement).getPropertyValue('--base').trim() || 'light';
  const check = body => api('POST', '/api/v1/shell/themes/check', body).catch(() => null);
  const nextId = p => { for (let n = 1; n < 1000; n++) if (!(p.themes || []).some(t => t.id === 't' + n)) return 't' + n; return null; };

  async function save(change) {
    const ok = await S.savePrefs(change);
    if (ok) await S.reloadTheme();
    return ok;
  }

  function sync(root) {
    const p = S.prefs();
    root.querySelectorAll('[data-pane="appearance"] .tm').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.theme === p.theme)));
    const accent = p.accent || '';
    root.querySelectorAll('[data-accent]').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.accent === 'theme' ? !accent : accent === b.dataset.accent)));
    const pick = root.querySelector('[data-accent-pick]');
    if (pick && accent && pick.value.toLowerCase() !== accent.toLowerCase()) pick.value = accent;
    root.querySelectorAll('[data-wall]').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.wall === 'theme' ? !p.wallpaper : p.wallpaper === b.dataset.wall)));
    const tr = p.transparency;
    root.querySelectorAll('[data-tr]').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.tr === 'theme' ? tr == null : tr != null && +b.dataset.tr === tr)));
    const fine = root.querySelector('#tr-fine');
    const shown = getComputedStyle(document.documentElement).getPropertyValue('--ga');
    if (fine) fine.value = tr != null ? tr : Math.round((1 - parseFloat(shown || '0.5')) / 0.62 * 100);
    root.querySelectorAll('img[data-dark]').forEach(img => { const want = img.dataset[base()]; if (want && img.getAttribute('src') !== want) img.src = want; });
    warn(root);
  }
  async function warn(root) {
    const box = root.querySelector('.ctw');
    const r = await check({ night: night() });
    if (!box || !r || !r.ok) return;
    box.hidden = r.body.passes;
    if (!r.body.passes) {
      const bad = r.body.contrast.filter(c => !c.passes).map(c => (T.pairs || {})[c.pair] || c.pair).join(', ');
      box.querySelector('span').textContent = `${T.unreadable} (${bad})`;
    }
  }

  S.settings = win => {
    const node = $('#settings').content.cloneNode(true);
    const root = node.querySelector('.cfg');
    const pane = root.querySelector('.pane');
    const rest = h('div', { class: 'cfg-rest', hidden: true });
    root.append(rest);
    const panes = new Map();
    [...pane.querySelectorAll(':scope>[data-pane]')].forEach(p => {
      p.hidden = false;
      panes.set(p.dataset.pane, p);
      rest.append(p);
    });
    win.body.replaceChildren(root);
    win.stage = pane;
    win.cfg = root;
    win.park = () => { for (const p of panes.values()) if (p.parentNode === pane) rest.append(p); };
    const current = button => {
      root.querySelectorAll('.sb').forEach(b => b.setAttribute('aria-current', String(b === button)));
      // The list beside the part scrolls by itself: the chosen one is in sight.
      if (!S.phone()) button.scrollIntoView({ block: 'nearest' });
    };
    // A part begins at its title, however far down the last one was read.
    const top = () => { win.body.scrollTop = 0; };
    const showPane = name => {
      const view = panes.get(name);
      if (!view) return;
      const button = name === 'themes' ? root.querySelector('.sb[data-cat="appearance"]') : root.querySelector(`.sb[data-cat="${CSS.escape(name)}"]`);
      if (button) current(button);
      if (!S.phone()) win.views.length = 0;
      S.window.show(win, T.settings, view, !S.phone());
      top();
      if (name === 'appearance') sync(root);
    };
    root.querySelectorAll('.sb[data-cat]').forEach(b => b.addEventListener('click', () => showPane(b.dataset.cat)));
    root.querySelectorAll('[data-act="devices"],[data-act="approve"],[data-act="password"]').forEach(b => b.addEventListener('click', () => S.action(b.dataset.act, b)));
    // The server's settings: each part is a place it draws, in this window.
    root.querySelectorAll('.sb[data-place]').forEach(b => b.addEventListener('click', () => {
      current(b);
      const target = { kind: 'settings', part: b.dataset.place };
      if (!S.phone()) win.views.length = 0;
      S.window.openPlace(target, win, !S.phone()).then(top);
    }));
    const app = panes.get('appearance');
    app.querySelectorAll('.tm').forEach(b => b.addEventListener('click', async () => { if (await save(p => { p.theme = b.dataset.theme; })) sync(root); }));
    app.querySelectorAll('[data-accent]').forEach(b => b.addEventListener('click', async () => {
      const choice = b.dataset.accent;
      if (await save(p => { p.accent = choice === 'theme' ? null : p.accent === choice ? null : choice; })) sync(root);
    }));
    const pick = app.querySelector('[data-accent-pick]');
    pick.addEventListener('change', async () => { if (await save(p => { p.accent = pick.value; })) sync(root); });
    app.querySelectorAll('[data-wall]').forEach(b => b.addEventListener('click', async () => {
      const choice = b.dataset.wall;
      if (await save(p => { p.wallpaper = choice === 'theme' ? null : choice; })) sync(root);
    }));
    app.querySelectorAll('[data-tr]').forEach(b => b.addEventListener('click', async () => {
      const choice = b.dataset.tr;
      if (await save(p => { p.transparency = choice === 'theme' ? null : +choice; })) sync(root);
    }));
    const fine = app.querySelector('#tr-fine');
    fine.addEventListener('change', async () => { if (await save(p => { p.transparency = +fine.value; })) sync(root); });
    app.querySelector('[data-act="themes"]').addEventListener('click', () => showPane('themes'));
    app.querySelector('[data-act="fix"]').addEventListener('click', async () => {
      const r = await check({ night: night(), fix: true });
      if (!r || !r.ok) return;
      const doc = r.body.theme;
      if (await save(p => { const id = nextId(p); p.themes = [...(p.themes || []), { id, doc }]; p.theme = id; p.accent = null; p.wallpaper = null; p.transparency = null; })) location.reload();
    });
    panes.get('home').querySelector('[data-act="edit"]').addEventListener('click', () => { if (S.edit) { S.window.closeWin([...S.window.W.values()].find(w => w.key === 'sys:settings')); S.edit(); } });
    const organize = panes.get('home').querySelector('[data-act="organize"]');
    if (organize) organize.addEventListener('click', () => { if (S.organize) { S.window.closeWin([...S.window.W.values()].find(w => w.key === 'sys:settings')); S.organize(); } });
    panes.get('home').querySelector('[data-act="restore"]').addEventListener('click', async () => {
      if (await S.savePrefs(p => { p.arrangement = {}; })) { S.toast(T.restored); setTimeout(() => location.reload(), 600); }
    });
    editor(root);
    if (S.phone()) S.window.show(win, T.settings, h('div', { class: 'cfg-list' }), true);
    else S.window.show(win, T.settings, panes.get('appearance'), true);
    sync(root);
  };

  /* ---------- the theme editor ---------- */
  function editor(root) {
    const pane = root.querySelector('[data-pane="themes"]');
    const form = pane.querySelector('.ted');
    const pv = form.querySelector('.pv');
    const ctl = form.querySelector('.ctl');
    const err = form.querySelector('.err');
    let editing = null, doc = null, timer = null;
    const field = name => form.elements[name];
    function fill(d) {
      doc = d;
      field('name').value = d.name;
      field('base').value = d.base;
      for (const [k, v] of Object.entries(d.colors)) if (field('c.' + k)) field('c.' + k).value = v;
      form.querySelector('#ed-transparency').value = d.transparency;
      form.querySelector('#ed-corners').value = d.corners;
      form.querySelector('#ed-glow').value = d.glow.strength;
      field('glow.color').value = d.glow.color; field('glow.color2').value = d.glow.color2;
      field('motion').value = d.motion;
      const w = d.wallpaper;
      field('wallpaper').value = w.kind === 'gradient' ? 'gradient' : w.name;
      form.querySelector('.grad').hidden = w.kind !== 'gradient';
      if (w.kind === 'gradient') (w.colors || []).forEach((c, i) => { if (field('g.' + i)) field('g.' + i).value = c; });
      form.querySelector('#ed-veil').value = w.veil;
    }
    function read() {
      const colors = {};
      for (const el of form.querySelectorAll('input[name^="c."]')) colors[el.name.slice(2)] = el.value;
      const kind = field('wallpaper').value;
      const wallpaper = kind === 'gradient'
        ? { kind: 'gradient', colors: [field('g.0').value, field('g.1').value, field('g.2').value], angle: (doc && doc.wallpaper.angle) || 180, veil: +form.querySelector('#ed-veil').value }
        : { kind: 'built_in', name: kind, veil: +form.querySelector('#ed-veil').value };
      return {
        format: 'paapeos.theme', version: 1, name: field('name').value, base: field('base').value, colors,
        transparency: +form.querySelector('#ed-transparency').value, corners: +form.querySelector('#ed-corners').value,
        glow: { strength: +form.querySelector('#ed-glow').value, color: field('glow.color').value, color2: field('glow.color2').value },
        motion: field('motion').value, wallpaper,
      };
    }
    function show(body) {
      for (const [k, v] of Object.entries(body.variables)) pv.style.setProperty(k, v);
      ctl.replaceChildren(...body.contrast.map(c => h('span', { class: 'cr ' + (c.passes ? 'ok' : 'no') }, `${(T.pairs || {})[c.pair] || c.pair}: ${c.ratio.toFixed(1)}:1 ${c.passes ? '✓' : '✗'}`)));
    }
    async function refresh(extra = {}, refill = false) {
      const r = await check(Object.assign({ theme: read() }, extra));
      if (!r) return;
      if (!r.ok) { err.hidden = false; err.textContent = S.wrong(r); return; }
      err.hidden = true;
      if (refill) fill(r.body.theme); else doc = r.body.theme;
      show(r.body);
    }
    async function open(id) {
      const p = S.prefs();
      const own = (p.themes || []).find(t => t.id === id);
      const built = (await builtIns()).built_in.find(t => t.id === id);
      editing = own ? id : null;
      form.querySelector('.ro').hidden = !!own;
      form.querySelector('[data-act="delete"]').hidden = !own;
      form.hidden = false;
      fill(JSON.parse(JSON.stringify((own || built).doc)));
      await refresh();
      field('name').focus();
    }
    pane.querySelectorAll('.tm').forEach(b => b.addEventListener('click', () => open(b.dataset.theme)));
    pane.querySelector('[data-act="new"]').addEventListener('click', async () => {
      const r = await check({ night: night() });
      if (!r || !r.ok) return;
      editing = null; form.hidden = false; form.querySelector('.ro').hidden = true; form.querySelector('[data-act="delete"]').hidden = true;
      fill(r.body.theme); show(r.body); field('name').focus();
    });
    const imp = pane.querySelector('.imp');
    pane.querySelector('[data-act="import"]').addEventListener('click', () => { imp.hidden = !imp.hidden; if (!imp.hidden) imp.querySelector('textarea').focus(); });
    imp.querySelector('[data-act="import-go"]').addEventListener('click', async () => {
      let parsed;
      try { parsed = JSON.parse(imp.querySelector('textarea').value); } catch (e) { S.toast(T.failed); return; }
      const r = await check({ theme: parsed });
      if (!r || !r.ok) { S.toast(S.wrong(r)); return; }
      editing = null; imp.hidden = true; form.hidden = false; form.querySelector('.ro').hidden = true;
      fill(r.body.theme); show(r.body); field('name').focus();
    });
    form.addEventListener('input', e => {
      if (e.target.name === 'wallpaper') form.querySelector('.grad').hidden = e.target.value !== 'gradient';
      if (e.target.name === 'base') return;
      clearTimeout(timer); timer = setTimeout(() => refresh(), 160);
    });
    field('base').addEventListener('change', () => { const b = field('base').value; field('base').value = doc.base; refresh({ base: b }, true); });
    form.querySelector('[data-act="fixit"]').addEventListener('click', () => refresh({ fix: true }, true));
    form.querySelector('[data-act="export"]').addEventListener('click', () => {
      const blob = new Blob([JSON.stringify(doc || read(), null, 2) + '\n'], { type: 'application/json' });
      const a = h('a', { href: URL.createObjectURL(blob), download: (field('name').value || 'theme').replace(/[^\w-]+/g, '-') + '.json' });
      document.body.append(a); a.click(); a.remove();
    });
    form.querySelector('[data-act="delete"]').addEventListener('click', async () => {
      if (!editing) return;
      const id = editing;
      if (await save(p => { p.themes = p.themes.filter(t => t.id !== id); if (p.theme === id) p.theme = 'default'; if (p.auto.light === id) p.auto.light = 'light'; if (p.auto.dark === id) p.auto.dark = 'dark'; })) location.reload();
    });
    form.addEventListener('submit', async e => {
      e.preventDefault();
      const r = await check({ theme: read() });
      if (!r || !r.ok) { err.hidden = false; err.textContent = S.wrong(r); return; }
      const d = r.body.theme;
      let id = editing;
      const ok = await save(p => {
        p.themes = p.themes || [];
        if (id) p.themes = p.themes.map(t => t.id === id ? { id, doc: d } : t);
        else { id = nextId(p); p.themes.push({ id, doc: d }); }
        p.theme = id;
      });
      if (ok) location.reload();
    });
  }
})();

/* ---------- edit mode: the person arranges the home screen ----------
   Nothing moves by itself. Every change is sent at once to the server, which
   checks it and keeps it; the home is then drawn again by the server. Every
   drag has an alternative in the icon's menu, for the keyboard and screen readers. */
(() => {
  const S = window.paapeosShell;
  if (!S || !S.h) return;
  const { h, $, $$, T } = S;
  const os = $('#os');
  let ED = false;
  S.editing = () => ED;

  /* the arrangement as it is drawn now: what the person sees is what is kept */
  function current() {
    const a = JSON.parse(JSON.stringify(S.prefs().arrangement || {}));
    a.pages = [];
    for (const g of $$('#pages .group-entry')) (a.pages[+g.dataset.p] = a.pages[+g.dataset.p] || []).push(g.querySelector('[data-group]').dataset.group);
    a.pages = a.pages.filter(Boolean);
    /* the places of every day stand in the dock by themselves: only what the person put there is theirs */
    a.dock = $$('#dock .di.mv:not(.day)[data-key]').map(d => d.dataset.key);
    for (const k of ['groups', 'hidden', 'undocked']) a[k] = a[k] || [];
    for (const k of ['names', 'places', 'order']) a[k] = a[k] || {};
    return a;
  }
  const groupItems = id => { const t = document.getElementById('group-' + id); return t ? [...t.content.querySelectorAll('[data-key]')].map(x => x.dataset.key) : []; };
  async function change(fn) {
    const a = current();
    if (fn(a) === false) return;
    if (await S.savePrefs(p => { p.arrangement = a; })) await redraw();
  }
  S.change = change;

  /* the server draws the home again; the shell swaps it in */
  async function redraw() {
    const r = await fetch('/shell', { credentials: 'same-origin', headers: { accept: 'text/html' } }).catch(() => null);
    if (!r || !r.ok) return;
    const doc = new DOMParser().parseFromString(await r.text(), 'text/html');
    /* the same icon in the home drawn anew: for the focus, and for each window, whose way back leads to what opened it */
    const same = el => {
      const at = el && el.isConnected && el.closest('#pages, #dock'), { group, key } = at ? el.dataset : {};
      return group || key ? `#${at.id} [data-${group ? 'group' : 'key'}="${CSS.escape(group || key)}"]` : null;
    };
    const held = document.activeElement, again = same(held);
    const opened = [...S.window.W.values()].map(win => [win, same(win.from)]).filter(([, from]) => from);
    for (const sel of ['#pages', '#dock', '#dials']) { const fresh = doc.querySelector(sel); if (fresh) $(sel).replaceChildren(...[...fresh.childNodes].map(n => document.adoptNode(n))); }
    /* these come and go with what they hold */
    for (const sel of ['#glasses', '#everyday']) { const fresh = doc.querySelector(sel), old = $(sel); if (old && fresh) old.replaceWith(document.adoptNode(fresh)); else if (old) old.remove(); else if (fresh) $('.page-heading').before(document.adoptNode(fresh)); }
    $('.page-heading').hidden = !$('#pages [data-group]');
    os.dataset.home = doc.querySelector('#os').dataset.home;
    $$('template[id^="group-"], template#launcher, template#organize, template#found, template#same, template#health').forEach(t => t.remove());
    doc.querySelectorAll('template[id^="group-"], template#launcher, template#organize, template#found, template#same, template#health').forEach(t => $('#os').append(document.adoptNode(t)));
    if (S.dockMark) S.dockMark();
    if (S.dressed) S.dressed();
    if (S.drawDots) S.drawDots();
    if (S.syncGrids) S.syncGrids();
    mark();
    if (again && !held.isConnected) { const one = $(again); if (one) one.focus({ preventScroll: true }); }
    for (const [win, from] of opened) if (!win.from.isConnected) win.from = $(from) || win.from;
  }
  S.redraw = redraw;
  function mark() {
    $$('#dock .mv, #pages .mv, #everyday .mv, #layers .pop .mv').forEach((el, i) => {
      el.classList.toggle('wobble', ED);
      if (ED) el.setAttribute('aria-describedby', 'ed-help'); else el.removeAttribute('aria-describedby');
      const rm = el.querySelector('.rm');
      if (rm) rm.hidden = !ED || (el.dataset.group && !el.dataset.group.startsWith('own:'));
      el.dataset.i = i % 7;
    });
  }

  function enter() {
    if (!S.DATA.kept) { S.toast(T.not_kept); return; }
    ED = true;
    os.classList.add('edit');
    $('#b-done').hidden = false; $('#b-new').hidden = false;
    if (S.closeLayer) S.closeLayer(false);
    S.say(T.editing);
    mark();
    $('#b-done').focus();
  }
  function exit() {
    ED = false;
    os.classList.remove('edit');
    $('#b-done').hidden = true; $('#b-new').hidden = true;
    mark();
  }
  S.edit = enter;
  $('#b-done').addEventListener('click', exit);
  $('#b-new').addEventListener('click', () => change(a => {
    let n = 1; while (a.groups.some(g => g.id === 'own:' + n)) n++;
    a.groups.push({ id: 'own:' + n, name: T.new_group });
    const last = a.pages[a.pages.length - 1];
    if (!last || last.length >= 6) a.pages.push(['own:' + n]); else last.push('own:' + n);
  }));
  const prevEscape = S.escape;
  S.escape = e => { if (ED) { exit(); return; } if (prevEscape) prevEscape(e); };

  /* ---------- what an icon can do, also without dragging ---------- */
  const DOCK = 16;
  /* in the dock by the person's own hand, before `at` of them, or at the end */
  function dock(x, key, at = -1) {
    x.undocked = x.undocked.filter(k => k !== key);
    x.dock = x.dock.filter(k => k !== key);
    x.dock.splice(at < 0 ? x.dock.length : at, 0, key);
  }
  /* off the dock: a place of every day would come back by itself */
  function undock(x, key) {
    x.dock = x.dock.filter(k => k !== key);
    if (!x.undocked.includes(key)) x.undocked.push(key);
  }
  function groupsList() { return $$('#pages [data-group]').map(g => ({ id: g.dataset.group, name: g.querySelector('.nm').textContent })); }
  function menuFor(el) {
    const key = el.dataset.key, gid = el.dataset.group;
    const items = [];
    const add = (label, fn) => items.push([label, fn]);
    if (key) {
      if (!ED) add(T.open, () => el.matches('.sv') ? el.click() : S.activate(el, el));
      const a = S.prefs().arrangement || {};
      const docked = $$('#dock .di.mv[data-key]').some(d => d.dataset.key === key);
      if (docked) add(T.unpin, () => change(x => undock(x, key)));
      else add(T.pin, () => change(x => { if (x.dock.length >= DOCK) { S.toast(T.dock_full); return false; } dock(x, key); }));
      const hidden = (a.hidden || []).includes(key);
      add(hidden ? T.show : T.hide, () => change(x => { x.hidden = hidden ? x.hidden.filter(k => k !== key) : [...x.hidden, key]; }));
      for (const g of groupsList()) add(`${T.move_to} ${g.name}`, () => change(x => { x.places[key] = g.id; x.hidden = x.hidden.filter(k => k !== key); }));
    }
    if (gid) {
      add(T.move_left, () => change(x => shift(x, gid, -1)));
      add(T.move_right, () => change(x => shift(x, gid, 1)));
      add(T.rename, () => rename(gid));
      if (gid.startsWith('own:')) add(T.delete_group, () => change(x => dropGroup(x, gid)));
    }
    if (!ED) add(T.edit_home, enter);
    return items;
  }
  function shift(a, gid, by) {
    const flat = a.pages.flat(), i = flat.indexOf(gid), j = i + by;
    if (i < 0 || j < 0 || j >= flat.length) return false;
    const sizes = a.pages.map(p => p.length);
    [flat[i], flat[j]] = [flat[j], flat[i]];
    let k = 0; a.pages = sizes.map(n => flat.slice(k, k += n));
  }
  function dropGroup(a, gid) {
    a.groups = a.groups.filter(g => g.id !== gid);
    a.pages = a.pages.map(p => p.filter(x => x !== gid)).filter(p => p.length);
    for (const [k, v] of Object.entries(a.places)) if (v === gid) delete a.places[k];
    delete a.names[gid]; delete a.order[gid];
  }
  function rename(gid) {
    const b = $(`#pages [data-group="${CSS.escape(gid)}"]`);
    const name = b ? b.querySelector('.nm').textContent : '';
    const input = h('input', { class: 'stn', value: name, maxlength: 24, 'aria-label': T.rename });
    const box = S.layer('menu glass ren', h('div', {}, input), b || $('#b-done'), { label: T.rename });
    const r = (b || $('#b-done')).getBoundingClientRect();
    box.style.left = Math.max(8, Math.min(innerWidth - 260, r.left - 60)) + 'px'; box.style.top = Math.max(50, r.top - 70) + 'px';
    input.focus(); input.select();
    input.addEventListener('keydown', e => {
      if (e.key !== 'Enter') return;
      e.preventDefault();
      const v = input.value.trim();
      S.closeLayer();
      if (v) change(x => { if (x.groups.some(g => g.id === gid)) x.groups = x.groups.map(g => g.id === gid ? { id: gid, name: v } : g); else x.names[gid] = v; });
    });
  }
  function openMenu(el) {
    const items = menuFor(el);
    const box = S.layer('menu glass cm', h('div', { role: 'menu' }, items.map(([label, fn]) => {
      const b = h('button', { role: 'menuitem' }, label);
      b.addEventListener('click', () => { S.closeLayer(false); fn(); });
      return b;
    })), el, { role: 'presentation' });
    const r = el.getBoundingClientRect();
    box.style.left = Math.max(8, Math.min(innerWidth - 260, r.left)) + 'px';
    box.style.top = Math.max(50, Math.min(innerHeight - box.offsetHeight - 10, r.bottom + 6)) + 'px';
    const list = $$('[role="menuitem"]', box);
    box.addEventListener('keydown', e => { const i = list.indexOf(document.activeElement); if (e.key === 'ArrowDown') { e.preventDefault(); list[(i + 1) % list.length].focus(); } if (e.key === 'ArrowUp') { e.preventDefault(); list[(i - 1 + list.length) % list.length].focus(); } });
    list[0].focus();
  }
  os.addEventListener('contextmenu', e => {
    const el = e.target.closest('[data-key].gi, [data-key].sv, [data-key].di, [data-group].hi');
    if (!el) return;
    e.preventDefault();
    openMenu(el);
  });
  /* in edit mode a tap on "−" hides or unpins; a tap on an icon opens its menu */
  S.editClick = e => {
    const rm = e.target.closest('.rm');
    const el = e.target.closest('.mv');
    if (!el || e.target.closest('.ly .menu')) return false;
    if (Date.now() - dropped < 300) { e.preventDefault(); return true; }
    if (rm && el.dataset.key) {
      e.preventDefault();
      const key = el.dataset.key, inDock = !!el.closest('#dock');
      change(x => { if (inDock) undock(x, key); else x.hidden = [...x.hidden, key]; });
      return true;
    }
    if (rm && el.dataset.group && el.dataset.group.startsWith('own:')) { e.preventDefault(); change(x => dropGroup(x, el.dataset.group)); return true; }
    if (el.dataset.key) { e.preventDefault(); openMenu(el); return true; }
    return false;
  };

  /* ---------- dragging: mouse and pen by pointer, touch by a long press ---------- */
  let DR = null, dropped = 0;
  function begin(el, x, y) {
    const ic = el.querySelector('.ic, .pile');
    if (!ic) return;
    const ghost = h('div', { class: 'ghost', 'aria-hidden': 'true' }, ic.cloneNode(true));
    document.body.append(ghost);
    DR = { el, ghost, key: el.dataset.key, group: el.dataset.group, from: el.closest('#dock') ? 'dock' : el.closest('.pop') ? 'pop' : el.closest('.lpw') ? 'launcher' : 'home', popGroup: S.openGroupId };
    el.classList.add('held');
    os.classList.add('dragging');
    /* from a group or All apps the destination is the home: get the layer out of the way */
    /* (kept in the page, so a touch that began in it keeps arriving) */
    if (DR.from === 'pop' || DR.from === 'launcher') $$('#layers .ly').forEach(l => l.classList.add('away'));
    move(x, y);
  }
  function move(x, y) {
    if (!DR) return;
    DR.ghost.style.transform = `translate(${x - 30}px,${y - 30}px)`;
    const t = target(x, y);
    $$('.into').forEach(n => n.classList.remove('into'));
    if (t && t.el) t.el.classList.add('into');
  }
  function target(x, y) {
    DR.ghost.hidden = true;
    const under = document.elementFromPoint(x, y);
    DR.ghost.hidden = false;
    if (!under) return null;
    const group = under.closest('#pages [data-group], #dock [data-group]');
    if (group) return { kind: 'group', el: group, id: group.dataset.group };
    const docked = under.closest('#dock .di.mv[data-key]');
    if (docked) return { kind: 'dock', el: docked, before: docked.dataset.key };
    if (under.closest('#dock')) return { kind: 'dock', el: null, before: null };
    const page = under.closest('#pages .pg');
    if (page) return { kind: 'page', el: null, page: +((page.querySelector('.group-entry') || { dataset: {} }).dataset.p || 0) };
    return { kind: 'wall', el: null };
  }
  function finish(x, y) {
    if (!DR) return;
    const t = target(x, y);
    const d = DR; DR = null;
    d.ghost.remove(); d.el.classList.remove('held'); os.classList.remove('dragging');
    if (d.from === 'pop' || d.from === 'launcher') S.closeLayer(false);
    $$('.into').forEach(n => n.classList.remove('into'));
    dropped = Date.now();
    if (!t) return;
    if (d.key) {
      if (t.kind === 'group') return change(a => { a.places[d.key] = t.id; a.hidden = a.hidden.filter(k => k !== d.key); if (d.from === 'dock') undock(a, d.key); });
      if (t.kind === 'dock') return change(a => {
        const day = k => $$('#dock .day').some(x => x.dataset.key === k);
        /* put among the places of every day, or one of them moved: the whole order is the person's from then on */
        if (day(t.before) || day(d.key)) a.dock = $$('#dock .di.mv[data-key]').map(x => x.dataset.key);
        const rest = a.dock.filter(k => k !== d.key);
        if (rest.length >= DOCK) { S.toast(T.dock_full); return false; }
        dock(a, d.key, t.before ? rest.indexOf(t.before) : -1);
      });
      if (d.from === 'dock') return change(a => undock(a, d.key));
      return;
    }
    if (d.group) {
      if (t.kind === 'group' && t.id !== d.group) return change(a => {
        a.pages = a.pages.map(p => p.filter(g => g !== d.group));
        const pi = a.pages.findIndex(p => p.includes(t.id));
        const page = a.pages[pi];
        page.splice(page.indexOf(t.id), 0, d.group);
        if (page.length > 6) { const extra = page.pop(); (a.pages[pi + 1] = a.pages[pi + 1] || []).unshift(extra); }
        a.pages = a.pages.filter(p => p.length);
      });
      if (t.kind === 'page') return change(a => {
        const to = Math.min(t.page, a.pages.length - 1);
        a.pages = a.pages.map(p => p.filter(g => g !== d.group));
        if ((a.pages[to] || []).length >= 6) { S.toast(T.page_full); return false; }
        (a.pages[to] = a.pages[to] || []).push(d.group);
        a.pages = a.pages.filter(p => p.length);
      });
    }
  }
  const draggable = el => ED && el && (el.dataset.key || el.dataset.group) && el.matches('.mv, .lpw .gi');
  /* mouse and pen */
  os.addEventListener('pointerdown', e => {
    if (e.pointerType === 'touch' || e.button !== 0) return;
    const el = e.target.closest('.mv, .lpw .gi');
    if (!draggable(el) || e.target.closest('.rm')) return;
    e.preventDefault(); /* no native link drag: the shell moves it */
    const x0 = e.clientX, y0 = e.clientY;
    const mv = ev => { if (!DR && Math.hypot(ev.clientX - x0, ev.clientY - y0) > 6) begin(el, ev.clientX, ev.clientY); else move(ev.clientX, ev.clientY); };
    const up = ev => { removeEventListener('pointermove', mv); removeEventListener('pointerup', up); if (DR) finish(ev.clientX, ev.clientY); };
    addEventListener('pointermove', mv); addEventListener('pointerup', up);
  });
  /* touch: hold still for a moment, then drag; scrolling before that stays a scroll,
     so an app found below the fold of All apps is dragged out after scrolling */
  let hold = null;
  os.addEventListener('touchstart', e => {
    const el = e.target.closest('.mv, .lpw .gi');
    if (!el || (!ED && !el.matches('.mv')) || e.target.closest('.rm')) return;
    const t = e.touches[0], x0 = t.clientX, y0 = t.clientY;
    clearTimeout(hold && hold.timer);
    hold = { el, x0, y0, timer: setTimeout(() => { if (!ED) enter(); if (ED) begin(el, hold.x0, hold.y0); }, 420) };
  }, { passive: true });
  document.addEventListener('touchmove', e => {
    const t = e.touches[0];
    if (DR) { e.preventDefault(); move(t.clientX, t.clientY); return; }
    if (hold && Math.hypot(t.clientX - hold.x0, t.clientY - hold.y0) > 8) { clearTimeout(hold.timer); hold = null; }
  }, { passive: false });
  document.addEventListener('touchend', e => {
    if (hold) { clearTimeout(hold.timer); hold = null; }
    if (DR) { const t = e.changedTouches[0]; finish(t.clientX, t.clientY); }
  });
  /* renaming in place: the title of an open group is a field in edit mode */
  const prevOpen = S.openGroup;
  S.openGroup = (id, from, carried) => {
    S.openGroupId = id;
    prevOpen(id, from, carried);
    if (!ED) return;
    mark();
    const title = $('#layers .pop h2');
    if (!title) return;
    const input = h('input', { class: 'stn', value: title.textContent, maxlength: 24, 'aria-label': T.rename });
    title.replaceWith(input);
    input.addEventListener('change', () => { const v = input.value.trim(); if (v) change(x => { if (x.groups.some(g => g.id === id)) x.groups = x.groups.map(g => g.id === id ? { id, name: v } : g); else x.names[id] = v; }); });
  };
  /* keep the description the screen reader hears in edit mode */
  if (!$('#ed-help')) $('#os').append(h('span', { id: 'ed-help', class: 'vh' }, T.editing));
})();

/* ---------- other devices and people (ADR 86): a request is answered where the person is, a device
   is added, a person invited, and an approval undone. Every rule is the server's; the words come
   from it too. A program's window asks for none of this: only a browser's session answers ---------- */
(() => {
  const S = window.paapeosShell;
  const D = S && S.DATA && S.DATA.devices;
  if (!D) return;
  const { h, api, $, $$, T } = S;
  const os = $('#os');
  const glyph = name => { const svg = $('#action-icons').content.querySelector(`[data-l="${name}"] svg`); return svg ? svg.cloneNode(true) : ''; };
  const kept = key => { try { return localStorage.getItem('paapeos.shell.' + key); } catch (e) { return null; } };
  const keep = (key, value) => { try { localStorage.setItem('paapeos.shell.' + key, value); } catch (e) { } };
  const at = (...parts) => '/api/v1/device/' + parts.map(encodeURIComponent).join('/');
  /* what the server last said, the panel on the screen, and the requests left for later */
  let now = null, open = null, busy = false;
  const later = new Set(), said = new Set();

  /* ---------- the panel: one skeleton for all of them, over the home ---------- */
  function panel(kind, title, parts, opts = {}) {
    const close = h('button', { class: 'x', type: 'button', 'aria-label': T.close }, glyph('x'));
    close.addEventListener('click', () => S.closeLayer());
    const card = h('section', { class: 'dv-card' },
      h('div', { class: 'dv-head' }, h('h2', {}, title), opts.close ? close : null),
      h('div', { class: 'dv-zone' }, parts.zone), h('div', { class: 'dv-acts' }, parts.acts),
      parts.last && parts.last.some(Boolean) ? h('div', { class: 'dv-last' }, parts.last) : h('div', { class: 'dv-end' }));
    const box = S.layer('dv ' + kind, h('div', { class: 'dv-col' }, h('p', { class: 'wordmark', 'aria-hidden': 'true' }, 'paape', h('span', {}, 'OS')), card), opts.from, { label: title, still: opts.still, gone: opts.gone });
    open = { kind, box, id: opts.id || null };
    if (!opts.still) { box.setAttribute('tabindex', '-1'); const first = opts.focus || (opts.close ? close : box); first.focus({ preventScroll: true }); }
    return box;
  }
  const mine = () => (open && open.box.isConnected ? open : (open = null));
  const button = (text, name, primary, ...more) => h('button', { class: 'dv-b' + (primary ? ' acc' : ''), type: 'button' }, name ? glyph(name) : null, text, more);
  const link = (text, go) => { const b = h('button', { type: 'button' }, text); b.addEventListener('click', go); return b; };
  function problem(box, text, first) {
    const old = $('.dv-wrong', box);
    if (old) old.remove();
    $('.dv-zone', box)[first ? 'prepend' : 'append'](h('p', { class: 'dv-wrong', role: 'alert' }, glyph('alert'), h('span', {}, text)));
  }
  const failed = r => (r && r.body && r.body.error) || S.wrong(r);
  /* the server's code, drawn as nodes: no markup comes from data */
  const ns = 'http://www.w3.org/2000/svg';
  function qr(code, label) {
    const make = (tag, attrs) => { const el = document.createElementNS(ns, tag); for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v); return el; };
    const svg = make('svg', { viewBox: `0 0 ${code.side} ${code.side}`, role: 'img', 'aria-label': label, 'shape-rendering': 'crispEdges' });
    svg.append(make('path', { d: code.path, fill: '#08070f' }));
    return h('div', { class: 'dv-qr' }, svg);
  }
  /* rows to choose one from, as radio buttons */
  function choices(name, list, chosen) {
    return list.map(one => {
      const input = h('input', { type: 'radio', name, value: one.value, disabled: !!one.off });
      input.checked = one.value === chosen;
      return h('label', { class: one.does ? 'dv-row dv-choice' : 'dv-chip' }, input, one.does ? h('span', {}, one.label, h('small', {}, one.does)) : one.label);
    });
  }
  const chosen = (box, name) => (box.querySelector(`input[name="${name}"]:checked`) || {}).value || '';

  /* ---------- a request: it takes no focus, and for a second nothing on it answers: a tap or a
     key meant for the home does not land here ---------- */
  function asleep(box) {
    let awake = false, began = false;
    const parts = $$('button, input', box);
    parts.forEach(b => { b.disabled = true; });
    setTimeout(() => { awake = true; parts.forEach(b => { b.disabled = false; }); }, 1000);
    box.addEventListener('pointerdown', () => { began = awake; }, true);
    box.addEventListener('click', e => { if (!awake || (e.detail && !began)) { e.preventDefault(); e.stopPropagation(); } }, true);
  }
  async function send(request, body, box) {
    if (busy) return;
    busy = true;
    $$('button, input', box).forEach(b => { b.disabled = true; });
    const r = await api('POST', at('requests', request.id), body, 20000).catch(e => ({ lost: e.name === 'TimeoutError' ? 'slow' : 'unreachable' }));
    busy = false;
    const code = r.body && r.body.code;
    if (r.ok) {
      later.add(request.id);
      S.closeLayer(false);
      if (r.body.approved) approved(r.body.approved);
    } else if (code === 'mismatch') {
      later.add(request.id);
      const shut = button(T.close, null, true);
      shut.addEventListener('click', () => S.closeLayer());
      panel('dv-said', T.wrong_title, { zone: h('p', { role: 'alert' }, ...sentences(failed(r))), acts: shut }, { focus: shut });
    } else if (code === 'gone') {
      later.add(request.id);
      S.closeLayer(false);
      S.toast(failed(r));
    } else if (code === 'proof') {
      /* the proof is over since the panel was drawn: its page asks for it */
      location.assign('/device?code=' + encodeURIComponent(request.id));
    } else if (box.isConnected) {
      $$('button, input', box).forEach(b => { b.disabled = false; });
      problem(box, failed(r));
    }
    /* answered: the address that brought it asks nothing more */
    if (request.added && code !== 'too_many') api('DELETE', at('offer')).catch(() => null);
    look();
  }
  /* one sentence, one line */
  const sentences = text => String(text).split(/(?<=\.) (?=\p{Lu})/u).map(s => h('span', { class: 'dv-line' }, s));
  /* a second device opened the address the first one came with */
  function taken(request, box) {
    if (request.added && now && now.offer && now.offer.contested && !$('.dv-wrong', box)) problem(box, T.add_taken, true);
  }
  let handing = false;
  function askAbout(request, set = {}, opts = {}) {
    handing = !!request.added;
    const row = h('div', { class: 'dv-row' }, glyph(request.phone ? 'phone' : 'screen'), h('span', {}, request.whom, h('small', {}, request.access)));
    const change = link(T.change, () => { if (request.change) location.assign(request.change); else changing(request, set); });
    row.append(change);
    const what = Object.assign({}, set.user ? { user: set.user } : {}, set.role ? { role: set.role } : {}, set.today ? { today: true } : {});
    /* each part whole, and the dot between two never at the beginning or the end of a line */
    const zone = [h('p', { class: 'dv-meta' }, ...String(request.meta).split(' \u00b7 ').map(part => h('span', {}, part))), row];
    let acts, box;
    if (request.prove) {
      /* a program that may act: who approves confirms who they are first, on a page of its own */
      zone.push(h('p', { class: 'dv-how' }, request.how));
      acts = button(request.prove.text, null, true);
      acts.addEventListener('click', () => location.assign(request.prove.url));
    } else if (request.answer === 'choose' && request.choices) {
      zone.push(h('p', { class: 'dv-how', id: 'dv-how' }, request.how));
      acts = h('div', { class: 'dv-codes', role: 'group', 'aria-labelledby': 'dv-how' }, request.choices.map(code => {
        const b = h('button', { type: 'button', 'aria-label': code }, code);
        b.addEventListener('click', () => send(request, Object.assign({ answer: code, chosen: true }, what), box));
        return b;
      }));
    } else {
      zone.push(h('label', { class: 'dv-how', for: 'dv-code' }, request.how));
      const input = h('input', { id: 'dv-code', class: 'dv-code' + (request.letters ? ' letters' : ''), type: 'text', autocomplete: 'off', spellcheck: 'false', autocapitalize: 'characters', inputmode: request.letters ? 'text' : 'numeric', maxlength: request.letters ? 12 : request.digits + 1, required: true });
      const yes = h('button', { class: 'dv-b acc', type: 'submit' }, T.approve);
      const form = h('form', {}, input, yes);
      form.addEventListener('submit', e => { e.preventDefault(); if (input.value.trim()) send(request, Object.assign({ answer: input.value }, what), box); });
      acts = form;
    }
    const more = now ? now.requests.filter(r => r.id !== request.id && !later.has(r.id)).length : 0;
    box = panel('dv-ask', T.ask_title, { zone, acts, last: [link(T.refuse, () => send(request, { refuse: true }, box)), more ? h('span', {}, T.more_asks.replace('{count}', more)) : null] },
      { still: true, id: request.id, gone: replaced => { if (!replaced) later.add(request.id); } });
    handing = false;
    asleep(box);
    taken(request, box);
    if (opts.focus) { box.setAttribute('tabindex', '-1'); box.focus({ preventScroll: true }); }
    S.say(T.ask_title + '. ' + request.meta + '. ' + request.whom + '.');
  }
  async function changing(request, set) {
    const asked = set => { const q = new URLSearchParams({ who: set.user || '', role: set.role || '', term: set.today ? 'today' : '' }); return api('GET', at('requests', request.id) + '?' + q, undefined, 10000).catch(() => null); };
    const r = await asked(set);
    if (!r || !r.ok) { S.toast(failed(r)); return; }
    const { users, roles } = r.body, was = r.body.request;
    const form = h('form', { id: 'dv-change' },
      h('p', { class: 'dv-label', id: 'dv-who' }, T.user), h('div', { class: 'dv-chips', role: 'radiogroup', 'aria-labelledby': 'dv-who' }, choices('user', users.map(u => ({ value: u.user, label: u.label })), was.user)),
      h('p', { class: 'dv-label', id: 'dv-as' }, T.role), h('div', { class: 'dv-rows', role: 'radiogroup', 'aria-labelledby': 'dv-as' }, choices('role', roles.map(r => ({ value: r.role, label: r.name, does: r.does, off: r.off })), was.role)),
      h('p', { class: 'dv-label', id: 'dv-term' }, T.term), h('div', { class: 'dv-chips', role: 'radiogroup', 'aria-labelledby': 'dv-term' }, choices('term', [{ value: 'keep', label: T.keep }, { value: 'today', label: T.today_only }], was.today ? 'today' : 'keep')));
    const save = h('button', { class: 'dv-b acc', type: 'submit', form: 'dv-change' }, T.save);
    const box = panel('dv-form dv-tall', T.change_title, { zone: form, acts: save }, { close: true, id: request.id });
    form.addEventListener('submit', async e => {
      e.preventDefault();
      const next = { user: chosen(box, 'user'), role: chosen(box, 'role'), today: chosen(box, 'term') === 'today' };
      const r = await asked(next);
      if (!r || !r.ok) { problem(box, failed(r)); return; }
      later.delete(request.id);
      askAbout(r.body.request, next, { focus: true });
    });
  }

  /* ---------- the line under the home: an approval to undo, a second device to add ---------- */
  let line = null, ends;
  function notice(kind, name, title, text, act, lasts, close) {
    const el = $('#notice');
    clearTimeout(ends);
    line = kind;
    const shut = close ? h('button', { class: 'x', type: 'button', 'aria-label': T.close }, glyph('x')) : null;
    if (shut) shut.addEventListener('click', () => { hush(); close(); });
    el.replaceChildren(glyph(name), h('span', {}, h('b', {}, title), h('small', {}, text)));
    if (act) { const b = h(act.href ? 'a' : 'button', { class: 'dv-in', type: act.href ? null : 'button', href: act.href || null }, act.text); b.addEventListener('click', () => { if (act.go) act.go(b); else { hush(); if (close) close(); } }); el.append(b); }
    if (shut) el.append(shut);
    el.dataset.kind = kind;
    shown(true);
    if (lasts) ends = setTimeout(hush, lasts);
  }
  /* the home makes room for it by the class `told`: a `#os:has()` would style the whole page anew at each change in a window */
  function shown(on) { $('#notice').hidden = !on; $('#os').classList.toggle('told', on); }
  function hush() { clearTimeout(ends); line = null; shown(false); standing(); }
  function approved(one) {
    said.add(one.id);
    notice('approved', 'check', T.approved, one.line, { text: T.undo, go: b => undo(one.id, b) }, 20000);
  }
  async function undo(id, from) {
    if (from) from.disabled = true;
    const r = await api('POST', at('approvals', id, 'undo'), {}, 20000).catch(() => null);
    if (r && r.ok) { said.add(id); notice('removed', 'check', T.removed, r.body.undone.line, null, 8000); }
    else { if (from) from.disabled = false; S.toast(failed(r)); }
    look();
    return !!(r && r.ok);
  }
  /* what stands there until it is done or closed */
  function standing() {
    if (line || !now) return;
    if (D.welcome && !kept('app')) notice('app', 'check', T.approved, T.first_app, { text: T.first_download, href: '/get' }, 0, () => keep('app', '1'));
    else if (D.operator && now.devices === 1 && !now.first_day && !kept('single') && S.phone()) notice('single', 'phone', T.first_single, T.first_another, { text: T.first_add, go: b => adding(b) }, 0, () => keep('single', '1'));
  }

  /* ---------- adding a device: this server's address, and a mark that says whose it is ---------- */
  let offers = 0;
  async function adding(from, still) {
    const turn = ++offers;
    const r = await api('POST', at('offer'), {}, 10000).catch(() => null);
    if (turn !== offers) return;
    if (!r || !r.ok) { if (!still) S.toast(failed(r)); return; }
    /* what somebody opened while the server answered is not taken from them: it comes by itself later, or, when that
       was a window, with the next page */
    if (still && ((S.layered() && !mine()) || $('.win'))) { begun = false; api('DELETE', at('offer')).catch(() => null); return; }
    const { address, qr: code } = r.body;
    const code_ = code ? qr(code, T.add_device) : null;
    const server = () => h('p', { class: 'dv-kv' }, h('span', {}, T.add_server), h('b', {}, address));
    const wide = !S.phone();
    const parts = wide
      ? { zone: h('p', {}, T.add_camera), acts: h('div', { class: 'dv-pair' }, code_, h('div', {}, server(), h('p', {}, T.add_qr_only))) }
      : { zone: [h('p', {}, h('span', { class: 'dv-line' }, T.add_open), h('span', { class: 'dv-line' }, T.add_qr_only)), h('div', { class: 'dv-well' }, code_)], acts: server() };
    parts.last = [D.operator ? link(T.invite_user, () => inviting(from)) : null];
    const single = () => { if (now && now.devices === 1) keep('single', '1'); };
    panel('dv-add' + (wide ? '' : ' dv-tall'), T.add_device, parts, {
      from, still, close: true,
      gone: replaced => { offers++; if (!replaced) single(); if (!handing) api('DELETE', at('offer')).catch(() => null); },
    });
    open.address = r.body.url;
    look();
  }

  /* ---------- inviting a person: a name, a role, one button ---------- */
  function inviting(from) {
    const name = h('input', { type: 'text', name: 'name', required: true, maxlength: 40, autocomplete: 'off', autocapitalize: 'words', spellcheck: 'false' });
    const form = h('form', { id: 'dv-invite' }, h('label', { class: 'dv-field' }, name, h('span', {}, T.name)),
      h('p', { class: 'dv-label', id: 'dv-as' }, T.role), h('div', { class: 'dv-rows', role: 'radiogroup', 'aria-labelledby': 'dv-as' }, choices('role', D.roles.map(r => ({ value: r.role, label: r.name, does: r.does, off: r.off })), 'member')));
    const make = h('button', { class: 'dv-b acc', type: 'submit', form: 'dv-invite' }, T.invite_create);
    const box = panel('dv-form', T.invite_user, { zone: form, acts: make }, { from, close: true, focus: name });
    form.addEventListener('submit', async e => {
      e.preventDefault();
      make.disabled = true;
      const r = await api('POST', at('invitations'), { name: name.value, role: chosen(box, 'role') }, 20000).catch(() => null);
      if (!box.isConnected) return;
      make.disabled = false;
      if (!r || !r.ok) { problem(box, failed(r)); return; }
      invited(r.body, from);
    });
  }
  function invited(one, from) {
    const copy = () => navigator.clipboard ? navigator.clipboard.writeText(one.url).then(() => S.toast(T.copied), () => S.toast(T.failed)) : S.toast(T.failed);
    const shares = typeof navigator.share === 'function';
    let act = null;
    if (one.url) {
      act = button(shares ? T.invite_send : T.invite_copy, shares ? 'share' : 'copy', true);
      act.addEventListener('click', () => { if (shares) navigator.share({ url: one.url }).catch(e => { if (e && e.name !== 'AbortError') copy(); }); else copy(); });
    }
    const last = [one.url && shares ? link(T.invite_copy, copy) : null, link(T.invite_cancel, async () => { if (await cancel(one.id)) S.closeLayer(); })];
    /* used, it has no place here any more: the line of the approval takes it */
    panel('dv-made dv-tall', one.title, { zone: [h('p', {}, one.terms), h('div', { class: 'dv-well' }, one.qr ? qr(one.qr, one.title) : null)], acts: act, last }, { from, close: true, focus: act });
    open.invitation = one.id;
    look();
  }
  async function cancel(id) {
    const r = await api('DELETE', at('invitations', id)).catch(() => null);
    if (!r || !(r.ok || r.status === 404)) { S.toast(failed(r)); return false; }
    look();
    return true;
  }

  /* ---------- looking: every three seconds while the page is seen, never while it is hidden ---------- */
  let asking = false, again = false, begun = false;
  async function look() {
    if (document.hidden) return;
    if (asking) { again = true; return; }
    asking = true;
    const r = await api('GET', at('requests'), undefined, 10000).catch(() => null);
    asking = false;
    if (again) { again = false; look(); return; }
    if (r && r.status === 401) { over(); return; }
    if (!r || !r.ok || !r.body) return;
    now = r.body;
    draw();
  }
  /* an approval that was undone: this device's own page says so */
  let left = false;
  async function over() {
    if (left) return;
    const r = await api('GET', '/login/device/state').catch(() => null);
    if (r && r.ok && r.body && r.body.state === 'removed') { left = true; location.assign('/login'); }
  }
  const typing = () => /^(input|textarea|select)$/i.test((document.activeElement || {}).tagName || '');
  function draw() {
    const on = mine();
    const waits = now.requests;
    const its = on && on.id && waits.find(r => r.id === on.id);
    if (its) taken(its, on.box);
    else if (on && on.id && !busy) S.closeLayer(false);
    if (on && on.invitation) {
      /* seen waiting once: an answer from before it was made does not count */
      if (now.invitations.some(i => i.id === on.invitation)) on.waited = true;
      else if (on.waited) S.closeLayer(false);
    }
    const added = waits.find(r => r.added && !later.has(r.id));
    const here = mine();
    if (here && here.kind.indexOf('dv-add') === 0) {
      if (added) { askAbout(added, {}, { focus: true }); return; }
      /* its ten minutes went by */
      if (!now.offer) adding(null, here.box.parentElement.classList.contains('still'));
      return;
    }
    now.approvals.forEach(a => { if (a.mine && !said.has(a.id)) { if (Date.now() - new Date(a.at) < 20000) approved(a); else said.add(a.id); } });
    if (line === 'single' && now.devices > 1) hush();
    standing();
    if (S.layered() || typing() || busy) return;
    const next = waits.find(r => !later.has(r.id));
    if (next) { askAbout(next); return; }
    /* on a computer with a single device the address stands on the home from the start */
    if (!begun) {
      begun = true;
      if (D.operator && now.devices === 1 && !now.first_day && !kept('single') && !S.phone() && !$('.win')) adding(null, true);
    }
  }
  setInterval(look, 3000);
  document.addEventListener('visibilitychange', look);
  setTimeout(look, 400);

  /* ---------- the ways in: the bar, search, the bell ---------- */
  Object.assign(S, {
    look, undo, cancel,
    addDevice: from => adding(from),
    inviteUser: from => inviting(from),
    /* a request left for later, or one a notification tells of */
    answer(id) { later.clear(); const one = now && now.requests.find(r => !id || r.id === id); if (one) askAbout(one, {}, { focus: true }); else S.toast(T.no_asks); },
    /* what of `approvals` and `invitations` the bell offers to take back */
    waiting: () => (now ? { approvals: now.approvals, invitations: now.invitations } : { approvals: [], invitations: [] }),
  });
})();

/* ---------- the account's own places, in windows of the shell: devices, approving one and the
   password (ADR 89, 90). Their rules stay on the server; the windows only ask and show ---------- */
(() => {
  const S = window.paapeosShell;
  if (!S || !S.window) return;
  const { h, api, $, T } = S, W = S.window.W;
  const tile = icon => h('span', { class: 'ic sys g-interface' }, S.actionIcon(icon));
  const when = iso => {
    const at = new Date(iso);
    return Number.isNaN(at.getTime()) ? String(iso || '') : at.toLocaleString(S.DATA.lang, { dateStyle: 'medium', timeStyle: 'short' });
  };
  const deviceName = one => {
    const device = String(one.device || '').trim();
    if (one.kind === 'device') {
      const program = device.split(' \u00b7 ')[0].trim();
      return program || device || one.name || T.sessions_unknown;
    }
    return device || T.sessions_unknown;
  };
  S.openDevices = from => {
    const key = 'sys:devices';
    let win = W.get(key);
    if (win) { S.window.focusWin(win); return; }
    win = S.window.makeWin(key, T.sessions_title, tile('phone'), from);
    const scr = h('div', { class: 'scr' }, h('section', { class: 'blk' }, h('p', { class: 'lead' }, T.sessions_lead), h('p', { class: 'note' }, T.loading)));
    S.window.show(win, T.sessions_title, scr, true);
    const load = async () => {
      const r = await api('GET', '/api/v1/sessions').catch(() => null);
      if (!W.has(key)) return;
      const next = h('div', { class: 'scr' });
      const section = h('section', { class: 'blk' }, h('p', { class: 'lead' }, T.sessions_lead));
      next.append(section);
      if (!r || !r.ok || !r.body) {
        section.append(h('p', { class: 'note', role: 'alert' }, T.failed));
      } else {
        const list = r.body.sessions || {};
        if (list.state === 'not_configured') section.append(h('p', { class: 'note' }, T.sessions_no_store));
        else if (list.state !== 'ready') section.append(h('p', { class: 'note', role: 'alert' }, T.failed));
        else {
          const sessions = list.data || [];
          if (!sessions.length) section.append(h('p', { class: 'note' }, T.sessions_none));
          const grouped = list => {
            const out = [], keys = [];
            for (const one of list) {
              const device = one.kind === 'device' && !String(one.device || '').trim()
                ? '/' + String(one.name || '').split('/').pop()
                : String(one.device || '').trim().toLowerCase();
              const key = `${String(one.name || '').toLowerCase()}|${one.kind}|${device}`;
              let at_ = keys.indexOf(key);
              if (at_ < 0) {
                keys.push(key);
                out.push({ sessions: [], last_used_at: one.last_used_at, expires_at: one.expires_at, current: false });
                at_ = out.length - 1;
              }
              const group = out[at_];
              group.sessions.push(one);
              group.current = group.current || !!one.current;
              if (Date.parse(one.last_used_at) > Date.parse(group.last_used_at)) {
                group.last_used_at = one.last_used_at;
                group.expires_at = one.expires_at;
              }
            }
            return out;
          };
          const groups = Array.isArray(r.body.groups) && r.body.groups.length ? r.body.groups : grouped(sessions);
          const revoke = async (ids, button) => {
            button.disabled = true;
            for (const id of ids) {
              const answer = await api('DELETE', '/api/v1/sessions/' + encodeURIComponent(id)).catch(() => null);
              if (!answer || !answer.ok) {
                button.disabled = false;
                S.toast((answer && answer.body && answer.body.error) || T.sessions_revoke_failed);
                return false;
              }
            }
            return true;
          };
          const idle = sessions.filter(session => {
            const at = Date.parse(session.last_used_at);
            return !session.current && !Number.isNaN(at) && Date.now() - at >= 7 * 86400000;
          });
          if (idle.length) {
            const question = T.sessions_revoke_idle_question.replace('{count}', String(idle.length));
            const open = h('button', { class: 'btn danger', type: 'button' }, T.sessions_revoke_idle);
            const yes = h('button', { class: 'btn danger', type: 'button' }, T.sessions_revoke_yes);
            const no = h('button', { class: 'btn', type: 'button' }, T.cancel);
            const box = h('div', { class: 'confirm', role: 'alertdialog', hidden: true, 'aria-label': question },
              h('p', { class: 'cq' }, question),
              h('div', { class: 'acts' }, yes, no));
            open.addEventListener('click', () => { box.hidden = false; open.disabled = true; yes.focus(); });
            no.addEventListener('click', () => { box.hidden = true; open.disabled = false; open.focus(); });
            yes.addEventListener('click', async () => {
              yes.disabled = true;
              no.disabled = true;
              if (await revoke(idle.map(session => session.id), yes)) load();
              else { yes.disabled = false; no.disabled = false; }
            });
            section.append(h('div', { class: 'idle' }, open, box));
          }
          const rows = h('div', { class: 'rows' });
          for (const group of groups) {
            const one = (group.sessions || [])[0] || {};
            const others = (group.sessions || []).filter(session => !session.current);
            const title = deviceName(one);
            const info = h('span', { class: 'nm' },
              h('b', {}, title),
              h('small', {}, `${one.name || ''}${group.current ? ' \u00b7 ' + T.sessions_this : ''}`),
              h('small', {}, `${T.sessions_who}: ${one.name || ''} \u00b7 ${T.sessions_last_used}: ${when(group.last_used_at)} \u00b7 ${T.sessions_expires}: ${when(group.expires_at)}`));
            const acts = h('span', { class: 'acts' });
            if (group.current) {
              const out = h('button', { class: 'btn', type: 'button' }, T.sign_out || 'Sign out');
              out.addEventListener('click', () => S.action('sign-out', out));
              acts.append(out);
            }
            if (others.length) {
              const button = h('button', { class: 'btn', type: 'button' }, T.sessions_revoke);
              button.addEventListener('click', async () => {
                if (await revoke(others.map(session => session.id), button)) load();
              });
              acts.append(button);
            }
            rows.append(h('div', { class: 'rw' }, info, acts));
          }
          section.append(rows);
        }
      }
      S.window.show(win, T.sessions_title, next, true);
    };
    load();
  };
  S.openPassword = from => {
    const key = 'sys:password';
    let win = W.get(key);
    if (win) { S.window.focusWin(win); return; }
    const has = !!S.DATA.password;
    const title = has ? T.password_change : T.password_create;
    win = S.window.makeWin(key, title, tile('shield'), from);
    const current = has ? h('div', { class: 'fl' }, h('label', { for: 'pw-current' }, T.password_current), h('input', { id: 'pw-current', name: 'current', type: 'password', autocomplete: 'current-password' })) : null;
    const fresh = h('div', { class: 'fl' }, h('label', { for: 'pw-new' }, T.password_new_rule), h('input', { id: 'pw-new', name: 'password', type: 'password', autocomplete: 'new-password', required: true }));
    const err = h('p', { class: 'problem', role: 'alert', hidden: true });
    const save = h('button', { class: 'btn acc', type: 'submit' }, T.save);
    const cancel = h('button', { class: 'btn', type: 'button' }, T.cancel);
    cancel.addEventListener('click', () => S.window.closeWin(win));
    const form = h('form', { class: 'frm', novalidate: true }, current, fresh, err, h('div', { class: 'acts' }, save, cancel));
    const scr = h('div', { class: 'scr' }, h('section', { class: 'blk' }, form));
    S.window.show(win, title, scr, true);
    form.addEventListener('submit', async e => {
      e.preventDefault();
      if (!S.csrf && !S.bearer) { S.toast(T.no_session); return; }
      const body = new URLSearchParams();
      body.set('csrf', S.csrf || '');
      body.set('next', '/shell');
      if (current) body.set('current', current.querySelector('input').value);
      body.set('password', fresh.querySelector('input').value);
      save.disabled = true;
      const answer = await fetch('/password', { method: 'POST', headers: { 'content-type': 'application/x-www-form-urlencoded', accept: 'text/html' }, credentials: 'same-origin', body }).catch(() => null);
      save.disabled = false;
      if (!answer) { err.hidden = false; err.textContent = T.password_unavailable; return; }
      const text = await answer.text().catch(() => '');
      let at = '/password';
      try { at = new URL(answer.url, location.href).pathname; } catch (_) { }
      if (answer.ok && at !== '/password') {
        S.DATA.password = true;
        S.window.closeWin(win, true);
        S.toast(has ? T.password_changed : T.password_created);
        return;
      }
      let said = T.password_unavailable;
      try {
        const doc = new DOMParser().parseFromString(text, 'text/html');
        const problem = doc.querySelector('.problem span, .problem');
        if (problem && problem.textContent.trim()) said = problem.textContent.trim();
      } catch (_) { }
      err.hidden = false;
      err.textContent = said;
    });
    if (current) current.querySelector('input').focus({ preventScroll: true });
    else fresh.querySelector('input').focus({ preventScroll: true });
  };
  S.approve = async from => {
    const key = 'sys:approve';
    let win = W.get(key);
    if (win) { S.window.focusWin(win); return; }
    win = S.window.makeWin(key, T.ask_title, tile('shield'), from);
    const waiting = h('div', { class: 'scr' }, h('section', { class: 'blk' }, h('p', { class: 'note' }, T.loading)));
    S.window.show(win, T.ask_title, waiting, true);
    if (S.look) await S.look();
    const r = await api('GET', '/api/v1/device/requests').catch(() => null);
    if (!W.has(key)) return;
    const scr = h('div', { class: 'scr' });
    const section = h('section', { class: 'blk' });
    scr.append(section);
    if (!r || !r.ok || !r.body) {
      section.append(h('p', { class: 'note', role: 'alert' }, T.failed));
    } else {
      const list = r.body.requests || [];
      if (!list.length) section.append(h('p', { class: 'note' }, T.no_asks));
      else {
        const rows = h('div', { class: 'rows' });
        for (const one of list) {
          const info = h('span', { class: 'nm' }, h('b', {}, one.whom || ''), h('small', {}, one.meta || ''), h('small', {}, one.access || ''));
          const yes = h('button', { class: 'btn acc', type: 'button' }, T.approve);
          yes.addEventListener('click', () => { S.window.closeWin(win); if (S.answer) S.answer(one.id); });
          rows.append(h('div', { class: 'rw' }, info, h('span', { class: 'acts' }, yes)));
        }
        section.append(rows);
      }
    }
    S.window.show(win, T.ask_title, scr, true);
  };
})();
