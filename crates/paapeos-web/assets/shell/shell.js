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
  const mqPhone = matchMedia('(max-width: 720px)');
  const mqDark = matchMedia('(prefers-color-scheme: dark)');
  const mqStill = matchMedia('(prefers-reduced-motion: reduce)');
  const phone = () => os.classList.contains('mobile');

  /* h('div', {class: 'x'}, 'text', child): an element with text nodes only */
  function h(tag, attrs, ...kids) {
    const el = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs || {})) {
      if (v == null || v === false) continue;
      if (k === 'class') el.className = v;
      else if (k === 'text') el.textContent = v;
      else el.setAttribute(k, v === true ? '' : String(v));
    }
    for (const kid of kids.flat()) if (kid != null && kid !== false) el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
    return el;
  }
  const svgNS = 'http://www.w3.org/2000/svg';
  /* a copy of a line icon already on the page (drawn by the server) */
  const glyph = sel => { const g = $(sel); return g ? g.cloneNode(true) : document.createTextNode(''); };

  function api(method, path, body) {
    const headers = { accept: 'application/json' };
    if (body !== undefined) headers['content-type'] = 'application/json';
    if (csrf) headers['x-csrf-token'] = csrf;
    const lang = DATA.lang;
    if (lang) headers['accept-language'] = lang;
    return fetch(path, { method, headers, credentials: 'same-origin', body: body === undefined ? undefined : JSON.stringify(body) })
      .then(async r => ({ status: r.status, ok: r.ok, body: await r.json().catch(() => null) }));
  }

  /* ---------- form factor, clock, tooltips ---------- */
  function fit() { os.classList.toggle('mobile', mqPhone.matches); os.classList.toggle('desktop', !mqPhone.matches); drawDots(); }
  mqPhone.addEventListener('change', fit);
  const clock = $('#clock');
  const fmt = d => d.toLocaleTimeString(DATA.lang, { hour: '2-digit', minute: '2-digit' });
  function tick() { const d = new Date(); clock.textContent = fmt(d); clock.dateTime = d.toISOString(); }
  tick(); setInterval(tick, 15000);

  let tipEl = null;
  function tip(el) {
    untip();
    const t = el.querySelector('.tip');
    if (!t || phone()) return;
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
    const { el, opener, step } = LY;
    LY = null;
    if (step && !fromHistory && SHELL.dropStep) SHELL.dropStep();
    el.remove();
    $$('[aria-expanded="true"]').forEach(b => b.setAttribute('aria-expanded', 'false'));
    if (refocus && opener && opener.isConnected) opener.focus({ preventScroll: true });
  }
  function layer(cls, content, opener, opts = {}) {
    let reuse = false;
    if (LY) { reuse = LY.step; LY.el.remove(); LY = null; $$('[aria-expanded="true"]').forEach(b => b.setAttribute('aria-expanded', 'false')); }
    const veil = h('div', { class: 'ly' + (opts.dim ? ' dim' : '') });
    const box = h('div', { class: cls, role: opts.role || 'dialog', 'aria-modal': opts.modal ? 'true' : null, 'aria-label': opts.label || null });
    box.append(content);
    veil.append(box);
    veil.addEventListener('pointerdown', e => { if (e.target === veil) { e.preventDefault(); closeLayer(); } });
    $('#layers').append(veil);
    LY = { el: veil, box, opener, step: reuse || !!SHELL.pushStep };
    if (!reuse && SHELL.pushStep) SHELL.pushStep();
    if (opener && opener.hasAttribute('aria-expanded')) opener.setAttribute('aria-expanded', 'true');
    return box;
  }
  /* keep Tab inside the open layer */
  function trap(e) {
    if (!LY || e.key !== 'Tab') return;
    const f = $$('a[href],button:not([disabled]),input,select,textarea,[tabindex="0"]', LY.box).filter(x => x.offsetParent !== null);
    if (!f.length) return;
    const first = f[0], last = f[f.length - 1];
    if (e.shiftKey && document.activeElement === first) { e.preventDefault(); last.focus(); }
    else if (!e.shiftKey && document.activeElement === last) { e.preventDefault(); first.focus(); }
  }

  /* ---------- groups: one icon, a glass balloon with the apps in a grid ---------- */
  function place(pop, from) {
    const r = from.getBoundingClientRect(), o = os.getBoundingClientRect();
    const w = pop.offsetWidth, hgt = pop.offsetHeight;
    let left = r.left + r.width / 2 - w / 2 - o.left;
    left = Math.max(10, Math.min(o.width - w - 10, left));
    let top = from.closest('#dock') ? r.top - o.top - hgt - 14 : r.bottom - o.top + 10;
    if (top + hgt > o.height - 10) top = Math.max(54, r.top - o.top - hgt - 10);
    pop.style.left = left + 'px';
    pop.style.top = Math.max(54, top) + 'px';
  }
  function openGroup(id, from) {
    const tpl = document.getElementById('group-' + id);
    if (!tpl) return;
    const content = tpl.content.cloneNode(true);
    const name = (content.querySelector('h2') || {}).textContent || '';
    const pop = layer('pop glass', content, from, { label: name });
    const all = pop.querySelector('.all');
    if (all) all.addEventListener('click', () => { pop.classList.add('all'); place(pop, from); const m = pop.querySelector('.gi.more'); if (m) m.focus(); });
    place(pop, from);
    const first = pop.querySelector('.gi');
    if (first) first.focus();
  }

  /* ---------- All apps: by function, or A to Z ---------- */
  function openLauncher(from) {
    const content = $('#launcher').content.cloneNode(true);
    const box = layer('lp', content, from, { label: T.all_apps, modal: true });
    box.parentElement.classList.add('lp');
    box.className = 'lpw';
    const q = box.querySelector('#lp-q');
    const views = box.querySelectorAll('.fgs');
    box.querySelectorAll('.lpm button').forEach(b => b.addEventListener('click', () => {
      box.querySelectorAll('.lpm button').forEach(x => x.setAttribute('aria-pressed', String(x === b)));
      views.forEach(v => { v.hidden = v.dataset.view !== b.dataset.view; });
      filter();
    }));
    const filter = () => {
      const words = norm(q.value).split(' ').filter(Boolean);
      box.querySelectorAll('.gi').forEach(g => { g.hidden = !words.every(w => norm(g.dataset.name + ' ' + g.dataset.words).includes(w)); });
      box.querySelectorAll('.fg').forEach(f => { f.hidden = !f.querySelector('.gi:not([hidden])'); });
    };
    q.addEventListener('input', filter);
    box.querySelector('.grab')?.addEventListener('click', () => closeLayer());
    if (!phone()) q.focus(); else box.querySelector('.lpm button').focus();
  }

  /* ---------- search: apps, groups and actions, grouped by kind, the best already chosen ---------- */
  const norm = s => String(s || '').toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '').replace(/\s+/g, ' ').trim();
  const RECENT = 'paapeos.shell.recent';
  const recents = () => { try { return JSON.parse(localStorage.getItem(RECENT)) || []; } catch (e) { return []; } };
  const remember = key => { try { localStorage.setItem(RECENT, JSON.stringify([key, ...recents().filter(k => k !== key)].slice(0, 3))); } catch (e) { } };
  function index() {
    const out = [], seen = new Set();
    $$('#launcher').forEach(t => t.content.querySelectorAll('.gi').forEach(a => {
      if (seen.has(a.dataset.key)) return; seen.add(a.dataset.key);
      out.push({ kind: 'app', key: a.dataset.key, name: a.dataset.name, words: a.dataset.words, el: a });
    }));
    $$('#pages [data-group]').forEach(b => out.push({ kind: 'group', key: 'group:' + b.dataset.group, name: b.querySelector('.nm').textContent, words: '', el: b }));
    DATA.actions.forEach(a => out.push({ kind: 'action', key: 'act:' + a.id, name: a.name, words: a.words, id: a.id }));
    return out;
  }
  function score(entry, words) {
    const name = norm(entry.name), all = name + ' ' + norm(entry.words);
    if (!words.every(w => all.includes(w))) return 0;
    return words.reduce((s, w) => s + (name.startsWith(w) ? 3 : name.includes(' ' + w) ? 2 : 1), 0);
  }
  function openSearch(from) {
    const input = h('input', { type: 'search', 'aria-label': T.search, placeholder: T.search, autocomplete: 'off', spellcheck: 'false', role: 'combobox', 'aria-expanded': 'true', 'aria-controls': 'search-res', 'aria-autocomplete': 'list' });
    const q = h('label', { class: 'q' }, glyph('#b-search svg'), input);
    const res = h('div', { class: 'res', id: 'search-res', role: 'listbox', 'aria-label': T.search });
    const box = layer('box glass', h('div', {}, q, res), from, { label: T.search, modal: true });
    const entries = index();
    let rows = [], sel = 0;
    const select = i => {
      if (!rows.length) return;
      sel = (i + rows.length) % rows.length;
      rows.forEach((r, k) => r.setAttribute('aria-selected', String(k === sel)));
      input.setAttribute('aria-activedescendant', rows[sel].id);
      rows[sel].scrollIntoView({ block: 'nearest' });
    };
    const row = (entry, n) => {
      const icon = entry.el ? (entry.el.querySelector('.ic') || h('span')).cloneNode(true) : h('span', { class: 'ac' }, glyph('#b-brand svg'));
      icon.classList && icon.classList.remove('rm');
      const r = h('button', { class: 'r', role: 'option', id: 'sr-' + n, 'aria-selected': 'false', tabindex: '-1' }, icon, h('span', {}, entry.name), h('span', { class: 'hint' }, entry.kind === 'action' ? '↵' : T.open));
      r.addEventListener('click', () => run(entry));
      return r;
    };
    function draw() {
      const words = norm(input.value).split(' ').filter(Boolean);
      res.replaceChildren(); rows = [];
      let groups;
      if (!words.length) {
        const recent = recents().map(k => entries.find(e => e.key === k)).filter(Boolean).slice(0, 3);
        const suggested = entries.filter(e => e.kind === 'action' && !recent.includes(e)).slice(0, 3);
        groups = [[T.recent, recent], [T.suggested, suggested]];
      } else {
        const found = entries.map(e => [score(e, words), e]).filter(x => x[0] > 0).sort((a, b) => b[0] - a[0]).map(x => x[1]);
        groups = [[T.kind_app, 'app'], [T.kind_group, 'group'], [T.kind_action, 'action']].map(([t, k]) => [t, found.filter(e => e.kind === k).slice(0, 3)]);
        let left = 8;
        groups = groups.map(([t, l]) => { const cut = l.slice(0, left); left -= cut.length; return [t, cut]; });
      }
      for (const [title, list] of groups) {
        if (!list.length) continue;
        res.append(h('h3', { 'aria-hidden': 'true' }, title));
        list.forEach(e => { const r = row(e, rows.length); rows.push(r); res.append(r); });
      }
      if (!rows.length && words.length) {
        const all = h('button', { class: 'lnk' }, T.all_apps);
        all.addEventListener('click', () => openLauncher(from));
        res.append(h('p', { class: 'none' }, T.nothing_for.replace('{query}', input.value.trim()), ' '), all);
      }
      sel = 0; select(0);
    }
    input.addEventListener('input', draw);
    input.addEventListener('keydown', e => {
      if (e.key === 'ArrowDown') { e.preventDefault(); select(sel + 1); }
      else if (e.key === 'ArrowUp') { e.preventDefault(); select(sel - 1); }
      else if (e.key === 'Enter' && rows[sel]) { e.preventDefault(); rows[sel].click(); }
    });
    draw();
    input.focus();
    function run(entry) {
      remember(entry.key);
      closeLayer(false);
      if (entry.kind === 'app') activate(entry.el, from);
      else if (entry.kind === 'group') { const b = $(`#pages [data-group="${CSS.escape(entry.key.slice(6))}"]`); const r = phone() ? b : $(`#dock [data-group="${CSS.escape(entry.key.slice(6))}"]`); openGroup(entry.key.slice(6), r || b || from); }
      else action(entry.id, from);
    }
  }

  /* ---------- actions the shell runs for the person (never on the lab) ---------- */
  const SHELL = window.paapeosShell = window.paapeosShell || {};
  function action(id, from) {
    if (id === 'theme-dark' || id === 'theme-light') return setTheme(id === 'theme-dark' ? 'dark' : 'light');
    if (id === 'theme-toggle') return setTheme(getComputedStyle(document.documentElement).getPropertyValue('--base').trim() === 'dark' ? 'light' : 'dark');
    if (id === 'classic') { location.href = '/'; return; }
    if (SHELL[id]) return SHELL[id](from);
    if (id === 'settings') { location.href = '/shell#settings'; return; }
    if (id === 'services') { location.href = '/services'; return; }
    if (id.startsWith('place:')) { location.href = id === 'place:task_form' ? '/pool/tasks/new' : '/pool/enrol'; return; }
  }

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
  function syncMotion() {
    const m = getComputedStyle(document.documentElement).getPropertyValue('--motion').trim();
    if (m) os.dataset.motion = mqStill.matches ? 'none' : m;
  }
  mqStill.addEventListener('change', syncMotion);
  mqDark.addEventListener('change', syncMotion);
  async function setTheme(base) {
    if (await savePrefs(p => { p.theme = 'auto' === p.theme ? (p.auto ? p.auto[base] : base) : base; if (!['light', 'dark'].includes(p.theme)) p.theme = base; })) await reloadTheme();
  }
  SHELL.setTheme = setTheme;

  /* ---------- opening an app ---------- */
  function activate(el, from) {
    if (!el) return;
    remember(el.dataset.key);
    const open = el.dataset.open || '';
    if (open === 'url') { window.open(el.getAttribute('href'), '_blank', 'noopener,noreferrer'); return; }
    if (SHELL.open && SHELL.open(open, el, from)) return;
    location.href = el.getAttribute('href');
  }

  /* ---------- the health sentence ---------- */
  function openHealth(from) {
    const box = layer('hb glass', $('#health').content.cloneNode(true), from, { label: T.health });
    const r = from.getBoundingClientRect(), o = os.getBoundingClientRect();
    box.style.right = Math.max(10, o.right - r.right) + 'px';
    const first = box.querySelector('a,button');
    (first || box).focus();
    if (!first) box.setAttribute('tabindex', '-1');
  }

  /* ---------- system menu ---------- */
  function openMenu(from) {
    const box = layer('menu glass', $('#menu').content.cloneNode(true), from, { role: 'presentation' });
    const items = $$('[role="menuitem"]', box);
    const dark = getComputedStyle(document.documentElement).getPropertyValue('--base').trim() === 'dark';
    const toggle = box.querySelector('[data-act="theme-toggle"] span');
    if (toggle && dark) toggle.textContent = DATA.actions.find(a => a.id === 'theme-light').name;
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
      case 'task_finished': return `#${e.task} · ${e.state}`;
      case 'app_event': return `${e.app}: ${e.text || e.event}`;
      case 'message': return e.subject || e.text || '';
      default: return e.kind || '';
    }
  }
  const when = at => { const d = new Date(at); return isNaN(d) ? '' : (Date.now() - d < 864e5 ? fmt(d) : d.toLocaleDateString(DATA.lang, { day: 'numeric', month: 'short' })); };
  async function openBell(from) {
    const list = h('div', { class: 'nl' }, h('p', { class: 'none' }, T.loading));
    const box = layer('panel glass', h('div', {}, h('h2', {}, $('#b-bell').getAttribute('aria-label')), list), from, { label: $('#b-bell').getAttribute('aria-label') });
    box.setAttribute('tabindex', '-1'); box.focus();
    let limit = 5;
    async function load() {
      const r = await api('GET', '/api/v1/notifications?limit=' + (limit + 1)).catch(() => null);
      list.replaceChildren();
      if (!r || !r.ok) { list.append(h('p', { class: 'none' }, r && r.status === 404 ? T.no_centre : T.failed)); return; }
      const all = (r.body.notifications || []);
      if (!all.length) { list.append(h('p', { class: 'none' }, T.nothing_new)); return; }
      all.slice(0, limit).forEach(n => {
        const t = h('time', { datetime: n.event.at }, when(n.event.at));
        list.append(h('div', { class: 'n' + (n.read ? '' : ' unread') }, h('span', { class: 'tx' }, eventText(n)), t));
      });
      if (all.length > limit) {
        const more = h('button', { class: 'lnk' }, T.show_more);
        more.addEventListener('click', () => { limit = 50; load(); });
        list.append(more);
      }
    }
    await load();
    if (unread) { api('POST', '/api/v1/notifications/read', {}).catch(() => null); unread = 0; bellDot(); }
  }
  function bellDot() { $('#b-bell .dot').hidden = !unread; }

  /* ---------- staying current: health and notifications; "no data since HH:MM" when the server is silent ---------- */
  let lastOk = Date.now(), quiet = false;
  async function poll() {
    const [n, o] = await Promise.all([
      api('GET', '/api/v1/notifications?unread=true&limit=1').catch(() => null),
      api('GET', '/api/v1/overview').catch(() => null),
    ]);
    const alive = (n && n.status < 500) || (o && o.ok);
    if (!alive) {
      if (!quiet) { quiet = true; os.dataset.health = 'unknown'; }
      const off = $('#offline');
      off.textContent = T.no_data_since.replace('{time}', fmt(new Date(lastOk)));
      off.hidden = false;
      healthIcon('unknown');
      return;
    }
    lastOk = Date.now();
    if (quiet) { quiet = false; $('#offline').hidden = true; }
    if (n && n.ok && n.body) { unread = n.body.unread || 0; bellDot(); }
    if (o && o.ok && o.body && o.body.health) healthIcon(o.body.health);
  }
  function healthIcon(state) {
    if (os.dataset.health === state && !quiet) return;
    os.dataset.health = state;
    const b = $('#b-health');
    const svg = b.querySelector('svg');
    const make = (tag, attrs) => { const el = document.createElementNS(svgNS, tag); for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v); return el; };
    svg.replaceChildren(...({
      degraded: [make('circle', { class: 'hw', cx: 12, cy: 12, r: 10 }), make('path', { class: 'hi', d: 'M12 6.6v6.4' }), make('circle', { class: 'hd', cx: 12, cy: 17, r: 1.6 })],
      down: [make('circle', { class: 'hx', cx: 12, cy: 12, r: 10 }), make('path', { class: 'hi', d: 'm8.6 8.6 6.8 6.8M15.4 8.6l-6.8 6.8' })],
      unknown: [make('circle', { class: 'hn', cx: 12, cy: 12, r: 8.4 })],
    }[state] || [make('circle', { class: 'ho', cx: 12, cy: 12, r: 8.4 }), make('path', { class: 'ho', d: 'm8.4 12.3 2.5 2.5 4.7-5' })]));
    b.setAttribute('aria-label', T.health + ': ' + (T['health_' + state] || state));
  }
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
  setInterval(events, 10000);
  events();

  /* ---------- pages and dots (phone) ---------- */
  const pages = $('#pages');
  function drawDots() {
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

  /* ---------- the one hint of the first run ---------- */
  const HINT = 'paapeos.shell.hint';
  try { if (!localStorage.getItem(HINT)) { const hint = $('#hint'); if (phone()) hint.textContent = hint.dataset.phone; hint.hidden = false; } } catch (e) { }
  const dropHint = () => { if (!$('#hint').hidden) { $('#hint').hidden = true; try { localStorage.setItem(HINT, '1'); } catch (e) { } } };

  /* ---------- events ---------- */
  os.addEventListener('click', e => {
    const t = e.target;
    const group = t.closest('[data-group]');
    const sys = t.closest('[data-sys]');
    const app = t.closest('a[data-open]');
    if (SHELL.editing && SHELL.editing() && SHELL.editClick && SHELL.editClick(e)) return;
    if (group && !t.closest('.ly')) { e.preventDefault(); dropHint(); openGroup(group.dataset.group, group); return; }
    if (sys) { e.preventDefault(); dropHint(); if (sys.dataset.sys === 'launcher') openLauncher(sys); else openSearch(sys); return; }
    if (app) {
      if (e.ctrlKey || e.metaKey || e.shiftKey || e.button) return;
      e.preventDefault(); dropHint();
      const from = LY ? LY.opener : app;
      if (app.dataset.open !== 'url' || !LY) closeLayer(false);
      activate(app, from || app);
      return;
    }
  });
  $('#b-search').addEventListener('click', e => openSearch(e.currentTarget));
  $('#b-brand').addEventListener('click', e => openMenu(e.currentTarget));
  $('#b-health').addEventListener('click', e => openHealth(e.currentTarget));
  $('#b-bell').addEventListener('click', e => openBell(e.currentTarget));
  document.addEventListener('keydown', e => {
    trap(e);
    if (e.key === 'Escape') { if (LY) { e.preventDefault(); closeLayer(); } else if (SHELL.escape) SHELL.escape(e); return; }
    const typing = /^(input|textarea|select)$/i.test((document.activeElement || {}).tagName || '') || (document.activeElement || {}).isContentEditable;
    if ((e.key === 'k' || e.key === 'K') && (e.ctrlKey || e.metaKey)) { e.preventDefault(); openSearch($('#b-search')); }
    else if (e.key === '/' && !typing && !LY) { e.preventDefault(); openSearch($('#b-search')); }
  });
  /* ---------- phone gestures: swipe up for All apps, pull the bar down for notifications,
     pull the wallpaper down for search; the system's back closes what is on top ---------- */
  function swipe(el, handlers) {
    let start = null;
    el.addEventListener('touchstart', e => { const t = e.touches[0]; start = { x: t.clientX, y: t.clientY, at: Date.now() }; }, { passive: true });
    el.addEventListener('touchend', e => {
      if (!start || !phone()) { start = null; return; }
      const t = e.changedTouches[0], dx = t.clientX - start.x, dy = t.clientY - start.y;
      start = null;
      if (Math.abs(dy) < 60 || Math.abs(dy) < Math.abs(dx) * 1.4) return;
      if (dy < 0 && handlers.up) handlers.up(); else if (dy > 0 && handlers.down) handlers.down();
    }, { passive: true });
  }
  swipe($('#dock'), { up: () => openLauncher($('#dock [data-sys="launcher"]')) });
  swipe(pages, { up: () => openLauncher($('#dock [data-sys="launcher"]')), down: () => openSearch($('#dock [data-sys="search"]')) });
  swipe($('#bar'), { down: () => openBell($('#b-bell')) });
  /* a sheet goes away when pulled down by its grip */
  $('#layers').addEventListener('touchstart', e => {
    const grab = e.target.closest('.grab');
    if (!grab) return;
    const y0 = e.touches[0].clientY;
    const end = ev => { grab.removeEventListener('touchend', end); if (ev.changedTouches[0].clientY - y0 > 60) closeLayer(); };
    grab.addEventListener('touchend', end, { passive: true });
  }, { passive: true });
  /* back: each layer, window or sheet opened is one step of the browser's history */
  let depth = 0, own = 0;
  SHELL.pushStep = () => { depth++; history.pushState({ shell: depth }, ''); };
  SHELL.dropStep = () => { if (depth > 0) { depth--; own++; history.back(); } };
  addEventListener('popstate', () => {
    if (own > 0) { own--; return; }
    if (depth > 0) depth--;
    if (LY) { closeLayer(true, true); return; }
    if (SHELL.back) SHELL.back();
  });

  Object.assign(SHELL, { h, api, layer, closeLayer, toast, say, glyph, activate, openGroup, openSearch, openLauncher, phone, DATA, T, $, $$, csrf, fmt });
  fit();
  syncMotion();
  if (location.hash === '#settings' && SHELL.settings) SHELL.settings();
})();
