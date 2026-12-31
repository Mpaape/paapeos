/* The files (ADR 93): one window, one tree whose first level is the shared folders, and what is in the one that is
   open. Read after files-parts.js, and before files-do.js and files-send.js, which change things, and files-see.js, which
   shows them. The order, the filter and the rights are the server's: a page of a folder comes in the order asked for,
   and what may not be done is not drawn. */
'use strict';
(() => {
  const S = window.paapeosShell, F = S && S.files;
  if (!F || F.open) return;
  const { h, $, $$, phone } = S;
  const { t, count, size, when, daysAgo, glyph, button, chip, drawing, mini, madeOf, badge, kindOf, root, idOf, parentOf, nameOf, address, ask, keep, menu, makeTree } = F;
  const KEY = 's:files', PAGE = 100, MOST = 200, STALE = 20000;
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const shown = () => !!F.win && S.window.W.get(KEY) === F.win;
  const chosen = () => F.entries.filter(one => F.sel.has(idOf(one)));
  /* an entry of a folder and one of a search are the same thing here: where it is, and what it is */
  const inFolder = (service, entry) => ({ service, entry });

  /* ---------- going to a place ---------- */
  const titleOf = (p = F.place) => p.kind === 'folder' ? (p.path ? nameOf(p.path) : (root(p.source) || {}).name || p.source) : t(p.kind);
  /* the steps of the browser's history that the files hold on a phone: a place, a preview, a selection */
  let held = 0;
  function steps(taken) {
    if (taken) held = Math.max(0, held - 1);
    const want = phone() ? F.past.length + (F.seeing ? 1 : 0) + (F.picking ? 1 : 0) : 0;
    for (; held < want; held++) S.pushStep();
    if (held > want) { S.dropStep(held - want); held = want; }
  }
  /* `how`: a new place, or one of the past or of the future */
  function go(place, how = 'new') {
    if (F.stopSeeing) F.stopSeeing();
    if (how === 'new' && !same(place, F.place)) { F.past.push(F.place); F.future = []; }
    F.place = place;
    choose([]);
    if (place.kind !== 'folder') F.only = null;
    steps();
    draw();
    return read();
  }
  function back(taken) {
    if (F.seeing) { F.stopSeeing(); steps(taken); return true; }
    if (F.sel.size || F.picking) { choose([]); steps(taken); return true; }
    if (!phone() || !F.past.length) return false;
    F.future.push(F.place);
    const to = F.past.pop();
    if (taken) held = Math.max(0, held - 1);
    go(to, 'past');
    return true;
  }
  const backward = () => { if (F.past.length) { F.future.push(F.place); go(F.past.pop(), 'past'); } };
  const forward = () => { if (F.future.length) { F.past.push(F.place); go(F.future.pop(), 'future'); } };
  function up() {
    const p = F.place;
    if (p.kind === 'folder' && p.path) go({ kind: 'folder', source: p.source, path: parentOf(p.path) });
    else if (p.kind !== 'home') go({ kind: 'home' });
  }

  /* ---------- reading a place ---------- */
  let asked = 0;
  async function readRoots() {
    const r = await ask('GET', '/api/v1/files');
    if (!r.ok || !r.body) return r;
    F.roots = r.body.roots; F.configured = r.body.configured; F.person = r.body.person;
    return r;
  }
  const pageOf = (p, offset, limit = PAGE) => address(p.source, '', { path: p.path, offset, limit, sort: F.sort, ...(F.desc ? { dir: 'desc' } : {}), ...(F.only ? { only: F.only } : {}) });
  /* `quiet`: what is shown stays until the answer is here, and when there is none */
  let looking = null;
  async function read(quiet) {
    const turnOf = ++asked, p = F.place;
    /* a search nobody waits for any more is given up: the server walks the folders for as long as it is asked to */
    if (looking) { looking.abort(); looking = null; }
    if (!quiet) { F.state = 'reading'; F.entries = []; F.total = 0; F.more = false; body(); }
    const late = () => {
      /* nothing is drawn anew under a hand that drags, nor under a name that is being written */
      if (quiet && (F.dragging || F.renaming)) { F.missed = true; return true; }
      return turnOf !== asked || !shown();
    };
    let r;
    if (p.kind === 'home') {
      r = await readRoots();
      if (late()) return;
      if (r.ok) F.entries = F.roots.map(one => ({ service: one.service, root: one, entry: { name: one.name, path: '', kind: 'folder', media: 'folder' } }));
      F.total = F.entries.length;
    } else if (p.kind === 'folder') {
      /* read again, as far as it was read */
      const size = quiet && F.entries.length > PAGE ? MOST : PAGE, pages = quiet ? Math.max(1, Math.ceil(F.entries.length / size)) : 1, all = [];
      for (let i = 0; i < pages; i++) {
        r = await ask('GET', pageOf(p, i * size, size));
        if (late()) return;
        if (!r.ok) break;
        all.push(...r.body.listing.entries.map(entry => inFolder(p.source, entry)));
        if (all.length >= r.body.listing.total) break;
      }
      if (r.ok) { F.entries = all; taken(r.body.listing); }
    } else if (p.kind === 'recent') {
      r = await ask('GET', '/api/v1/files/recent?limit=100');
      if (late()) return;
      if (r.ok) { F.entries = r.body.recent; F.failed = r.body.failed; F.total = F.entries.length; }
    } else if (p.kind === 'search') {
      if (!p.q) { F.state = 'ready'; F.entries = []; body(); return; }
      const stop = looking = new AbortController();
      for (let tries = 0; tries < 8; tries++) {
        r = await ask('GET', `/api/v1/files/search?${new URLSearchParams({ q: p.q, ...(p.source ? { source: p.source } : {}) })}`, undefined, stop.signal);
        if (late()) return;
        /* a person reads a few things at a time: this one waits for its turn */
        if (r.status !== 429) break;
        await new Promise(go => setTimeout(go, 1200));
        if (late()) return;
      }
      if (r.ok) { F.entries = r.body.found; F.failed = r.body.failed; F.complete = r.body.complete; F.total = F.entries.length; }
    } else r = await F.readTrash(late, quiet);
    if (late() || !r) return;
    if (!r.ok) { if (quiet) return; F.state = 'failed'; F.answer = r; body(); again(); return; }
    F.state = 'ready'; F.at_ = Date.now();
    for (const id of [...F.sel]) if (!F.entries.some(one => idOf(one) === id)) F.sel.delete(id);
    if (!F.sel.size) F.picking = false;
    body();
    if (!quiet) { S.say(F.entries.length ? count('items', F.total) : t('empty.title')); if (F.after) { const after = F.after; F.after = null; after(); } }
  }
  function taken(listing) { F.total = listing.total; F.truncated = listing.truncated; F.leftOut = listing.left_out || 0; F.more = F.entries.length < listing.total; }
  let reading = null;
  /* answers whether something came */
  const readMore = size => reading || (reading = more(size).finally(() => { reading = null; }));
  async function more(size) {
    if (!F.more) return false;
    const turnOf = asked;
    if (F.place.kind === 'trash') { const came = await F.moreTrash(() => turnOf !== asked || !shown()); if (came) { F.at_ = Date.now(); body(); } return came; }
    if (F.place.kind !== 'folder') return false;
    const from = F.entries.length, r = await ask('GET', pageOf(F.place, from, size));
    if (turnOf !== asked || !shown() || !r.ok) return false;
    const news = r.body.listing.entries.map(entry => inFolder(F.place.source, entry));
    F.entries.push(...news);
    taken(r.body.listing);
    if (!news.length) F.more = false;
    F.at_ = Date.now();
    body(from);
    return news.length > 0;
  }
  /* all there is in the folder, not only what was read of it: the rest is read, and the count goes up meanwhile */
  async function chooseAll() {
    const ids = () => F.entries.filter(one => !one.root).map(idOf), turnOf = asked;
    choose(ids(), true);
    for (let had = F.sel; F.more; had = F.sel) {
      if (!await readMore(MOST) || turnOf !== asked || F.sel !== had) return;
      choose(ids(), true);
    }
  }
  /* a storage that did not answer is asked again by itself */
  let later = 0;
  function again() {
    clearTimeout(later);
    if ([0, 502, 503, 504].includes((F.answer || {}).status)) later = setTimeout(() => { if (shown() && F.state === 'failed') read(); }, 20000);
  }
  F.caughtUp = () => { if (F.missed) { F.missed = false; read(true); } };
  /* after a change: what is shown, and the tree */
  const refresh = () => Promise.all([read(true), F.tree && F.tree.reread()]);
  const stale = () => { if (shown() && !F.win.el.hidden && document.visibilityState === 'visible' && F.state === 'ready' && Date.now() - F.at_ > STALE * Math.max(1, F.entries.length / MOST) && !F.renaming && !F.seeing && !S.layered()) read(true); };
  document.addEventListener('visibilitychange', stale);
  addEventListener('focus', stale);
  setInterval(stale, STALE);

  /* ---------- the window ---------- */
  const openOne = source => { go({ kind: 'folder', source, path: '' }); };
  /* what the shell calls to open the files, at a shared folder or at a place a block names */
  F.open = async (win, target) => {
    if (F.win !== win) {
      F.win = win; F.past = []; F.future = []; F.sel.clear(); F.picking = false; F.seeing = null; F.renaming = null; held = 0; F.place = { kind: 'home' };
      win.own = { back, steps: () => held, title: titleOf };
      win.el.classList.add('fxw');
      spread();
      build();
      if (!F.ready()) { win.body.replaceChildren(h('p', { class: 'note', role: 'status' }, S.T.loading)); await F.readGlyphs(); if (!shown()) return; }
      build();
      if (F.drawJobs) F.drawJobs();
    }
    const at = target && ({ folder: { kind: 'folder', source: target.source, path: target.path || '' }, file: { kind: 'folder', source: target.source, path: parentOf(target.path || '') }, file_search: { kind: 'search', q: target.q || '', source: target.source || null } }[target.kind]);
    const r = await readRoots();
    if (!shown()) return;
    if (!r.ok) { F.state = 'failed'; F.answer = r; draw(); again(); return; }
    F.tree.paint();
    if (target && target.kind === 'file') F.after = () => { const one = F.entries.find(e => e.entry.path === target.path); if (one) F.see(one); };
    if (at) go(at, F.state ? 'new' : 'past'); else if (!F.state) go(F.roots.length === 1 ? { kind: 'folder', source: F.roots[0].service, path: '' } : { kind: 'home' }, 'past');
    if (at && at.kind === 'folder') F.tree.reveal(at.source, at.path);
  };

  /* the files take the width there is, where the shell does not place its windows by itself */
  const SPREAD = { width: 'auto', left: '16px', right: '16px', top: '52px', bottom: '104px', maxHeight: 'none' };
  function spread() {
    const { el } = F.win;
    if (!el.dataset.place) for (const [k, v] of Object.entries(SPREAD)) if (!phone()) el.style[k] = v; else if (el.style[k] === v) el.style[k] = '';
  }
  /* a phone on its side is as wide as a computer: the window is made for the other one, at the place where it was */
  let drawnFor = null;
  addEventListener('resize', () => requestAnimationFrame(() => {
    if (!shown() || !F.ready() || drawnFor === null || drawnFor === phone()) return;
    if (F.stopSeeing) F.stopSeeing();
    F.renaming = null;
    const { el } = F.win, small = phone();
    el.classList.toggle('mapp', small);
    for (const wide of ['win', 'glass']) el.classList.toggle(wide, !small);
    for (const b of $$('.tb>.wc:not(.bk)', el)) b.hidden = small;
    spread(); build();
    if (F.drawJobs) F.drawJobs();
    go(F.place, 'same');
  }));

  const P = {};
  F.parts = P;
  function build() {
    const { win } = F;
    drawnFor = phone();
    F.state = null;
    F.tree = makeTree({ label: t('home'), heads: true, pick: (source, path) => go({ kind: 'folder', source, path }), chosen: () => F.place.kind === 'folder' ? `${F.place.source}:${F.place.path}` : '' });
    P.crumbs = h('nav', { class: 'glass-breadcrumbs fx-crumbs', 'aria-label': t('path') });
    P.scroll = h('div', { class: 'fx-scroll' });
    P.bar = h('div', { class: 'fx-bar' });
    P.note = h('div', { class: 'fx-notes' });
    P.foot = h('div', { class: 'fx-foot' });
    P.info = h('aside', { class: 'fx-info', 'aria-label': t('details') });
    P.acts = h('div', { class: 'fx-acts', role: 'toolbar', 'aria-label': t('actions') });
    P.field = h('input', { class: 'glass-input', type: 'search', placeholder: t('search_in'), 'aria-label': t('search_in'), autocomplete: 'off', enterkeyhint: 'search' });
    const search = h('div', { class: 'glass-search fx-search' }, h('span', { class: 'glass-search__icon', 'aria-hidden': 'true' }, glyph('magnifying-glass')), P.field);
    P.field.addEventListener('input', typed);
    P.field.addEventListener('keydown', e => {
      if (e.key === 'Escape' && P.field.value) { e.preventDefault(); e.stopPropagation(); P.field.value = ''; typed(); }
      else if (e.key === 'ArrowDown' || e.key === 'Enter') { e.preventDefault(); focusItem(F.entries[0]); }
    });
    P.mid = h('section', { class: 'fx-mid', 'aria-label': t('content') }, P.bar, P.note, P.scroll, P.foot, P.acts);
    $$('.fx-cab', win.el).forEach(el => el.remove());
    if (phone()) {
      P.top = h('header', { class: 'fx-top' });
      P.search = h('div', { class: 'fx-find' }, search);
      P.pe = h('div', { class: 'fx-pe' });
      win.body.replaceChildren(h('div', { class: 'fx fone' }, P.top, P.search, P.crumbs, P.mid, P.pe));
    } else {
      P.back = button('arrow-left', t('back'), backward, { cls: 'secondary', quiet: true });
      P.fwd = button('arrow-right', t('forward'), forward, { cls: 'secondary', quiet: true });
      P.title = h('b', { class: 'fx-name' }, t('home'));
      win.title.after(h('div', { class: 'fx-cab' }, P.back, P.fwd, P.crumbs, h('span', { class: 'sp' }), search));
      P.side = h('nav', { class: 'fx-side', 'aria-label': t('places') });
      win.body.replaceChildren(h('div', { class: 'fx' }, P.side, P.mid, P.info));
    }
    P.fx = $('.fx', win.body);
    P.scroll.addEventListener('scroll', () => { if (P.scroll.scrollTop + P.scroll.clientHeight > P.scroll.scrollHeight - 600) readMore(); }, { passive: true });
    if (F.wire) F.wire();
    wire();
  }
  let typing = 0;
  function typed() {
    clearTimeout(typing);
    const q = P.field.value.trim();
    typing = setTimeout(() => {
      if (!shown()) return;
      const p = F.place;
      if (p.kind === 'search') { if (q || phone()) go({ ...p, q }, 'same'); else if (F.past.length) go(F.past.pop(), 'past'); }
      else if (q) go({ kind: 'search', q, source: null });
    }, 420);
  }

  /* ---------- what is drawn round the content ---------- */
  function draw() {
    if (!shown()) return;
    const p = F.place, { win } = F;
    win.title.textContent = phone() ? titleOf() : t('home');
    const crumbs = [{ name: t('home'), to: { kind: 'home' } }];
    if (p.kind === 'folder') {
      crumbs.push({ name: titleOf({ kind: 'folder', source: p.source, path: '' }), to: { kind: 'folder', source: p.source, path: '' } });
      const parts = p.path ? p.path.split('/') : [];
      parts.forEach((name, i) => crumbs.push({ name, to: { kind: 'folder', source: p.source, path: parts.slice(0, i + 1).join('/') } }));
    } else if (p.kind !== 'home') crumbs.push({ name: titleOf(), to: p });
    /* a phone writes the name of the folder at the top: here, the way to it */
    const way = phone() ? crumbs.slice(0, -1) : crumbs;
    P.crumbs.hidden = !way.length || (phone() && p.kind !== 'folder');
    P.crumbs.replaceChildren(h('ol', { class: 'glass-breadcrumbs__list' }, way.map((c, i) => {
      const last = c === crumbs[crumbs.length - 1];
      const el = last ? h('span', { class: 'glass-breadcrumbs__current', 'aria-current': 'page' }, c.name) : h('button', { type: 'button', class: 'glass-breadcrumbs__crumb' }, c.name);
      if (!last) { el.addEventListener('click', () => go(c.to)); if (F.takes && c.to.kind === 'folder') F.takes(el, () => c.to); }
      return h('li', { class: 'glass-breadcrumbs__item' }, el);
    })));
    P.crumbs.scrollLeft = P.crumbs.scrollWidth;
    if (p.kind !== 'search') P.field.value = ''; else if (document.activeElement !== P.field) P.field.value = p.q;
    if (phone()) drawPhone(); else drawSide();
    if (F.tree) { F.tree.paint(); if (p.kind === 'folder' && !phone()) F.tree.reveal(p.source, p.path); }
  }
  const anyWrites = () => F.roots.some(r => (r.rights || []).length);
  /* the applications of the files are places beside the tree */
  const apps = () => $$('template').flatMap(tpl => [...tpl.content.querySelectorAll('.gi[data-key^="app:"]')]).filter((a, i, all) => a.dataset.in === F.win.name && all.findIndex(b => b.dataset.key === a.dataset.key) === i);
  const appPlaces = () => apps().map(a => {
    const icon = a.querySelector('.ic');
    const b = h('button', { type: 'button', class: 'fx-place app' }, icon ? icon.cloneNode(true) : null, h('span', {}, a.dataset.name));
    b.addEventListener('click', () => S.activate(a, b));
    return b;
  });
  function place(icon, label, to, on = same(F.place.kind, to.kind)) {
    const b = h('button', { type: 'button', class: 'fx-place', 'aria-current': on ? 'page' : null }, glyph(icon), h('span', {}, label));
    b.addEventListener('click', () => go(to));
    return b;
  }
  function drawSide() {
    P.back.disabled = !F.past.length; P.fwd.disabled = !F.future.length;
    P.side.replaceChildren(place('clock-counter-clockwise', t('recent'), { kind: 'recent' }), F.tree.el,
      h('span', { class: 'fx-fill' }),
      ...appPlaces(),
      ...(anyWrites() ? [place('trash', t('trash'), { kind: 'trash' })] : []));
  }
  function drawPhone() {
    const p = F.place, n = F.sel.size, deep = p.kind === 'folder' || p.kind === 'trash';
    P.search.hidden = p.kind !== 'search';
    P.fx.classList.toggle('picking', F.picking);
    if (F.picking) {
      const out = button('x', t('unselect'), () => { choose([]); steps(); }, { cls: 'secondary', quiet: true });
      const all = h('button', { type: 'button', class: 'fx-tb fx-all' }, t('all'));
      all.addEventListener('click', chooseAll);
      P.top.replaceChildren(out, h('h2', { 'aria-live': 'polite' }, n ? count('selected', n) : t('select')), h('span', { class: 'sp' }), all);
    } else {
      const quiet = (icon, label, run) => { const b = h('button', { type: 'button', class: 'fx-tb', 'aria-label': label }, glyph(icon)); b.addEventListener('click', e => run(e, b)); return b; };
      const views = p.kind === 'folder' && F.state !== 'failed' && (F.total || F.only) ? [F.look === 'grid' ? quiet('rows', t('as_list'), () => look('list')) : quiet('squares-four', t('as_grid'), () => look('grid')), quiet(F.desc ? 'sort-descending' : 'sort-ascending', t('order'), (e, b) => orderMenu(b))] : [];
      const more = p.kind === 'home' && anyWrites() ? [quiet('trash', t('trash'), () => go({ kind: 'trash' }))] : [];
      P.top.replaceChildren(deep ? button('arrow-left', t('up'), up, { quiet: true }) : F.win.tile.cloneNode(true), h('h2', { tabindex: '-1' }, titleOf()), h('span', { class: 'sp' }), ...views, ...more);
    }
    const tab = (label, on, run) => { const b = h('button', { type: 'button', class: 'glass-segmented__item', 'aria-pressed': String(on) }, label); b.addEventListener('click', run); return b; };
    const out = h('button', { type: 'button', class: 'fx-drop', 'aria-label': t('back') }, glyph('caret-left'));
    out.addEventListener('click', () => { if (!back()) S.window.closeWin(F.win); });
    const make = F.makes ? F.makes() : [];
    const plus = make.length ? h('button', { type: 'button', class: 'fx-drop fx-new', 'aria-label': t('add') }, glyph('plus')) : h('span', { class: 'fx-drop none' });
    if (make.length) plus.addEventListener('click', () => menu(make, plus, t('add')));
    P.pe.replaceChildren(out, h('div', { class: 'glass-segmented', role: 'group', 'aria-label': t('places') },
      tab(t('recent'), p.kind === 'recent', () => go({ kind: 'recent' })), tab(t('folders'), ['home', 'folder', 'trash'].includes(p.kind), () => go({ kind: 'home' })),
      tab(t('search_tab'), p.kind === 'search', () => { go({ kind: 'search', q: '', source: null }); P.field.focus(); })), plus);
  }

  /* ---------- the bar over the content: what is shown, in which order, and what may be made here ---------- */
  const ONLY = [null, 'folders', 'pictures', 'videos', 'documents'];
  function drawBar() {
    const p = F.place, kids = [];
    if (p.kind === 'folder' && (F.total || F.only)) kids.push(h('div', { class: 'fx-chips', role: 'group', 'aria-label': t('only') }, ONLY.map(one => chip(t(`only.${one || 'all'}`), F.only === one, () => { F.only = one; choose([]); read(); }))));
    if (p.kind === 'search' && p.q) kids.push(h('div', { class: 'fx-chips', role: 'group', 'aria-label': t('search_where') }, chip(t('everywhere'), !p.source, () => go({ ...p, source: null }, 'same')), ...F.roots.map(r => chip(r.name, p.source === r.service, () => go({ ...p, source: r.service }, 'same')))));
    if (!phone()) {
      kids.push(h('span', { class: 'sp' }));
      if ((p.kind === 'folder' || p.kind === 'home') && F.state !== 'failed' && (F.total || F.state === 'reading')) {
        if (p.kind === 'folder' && F.look === 'grid') kids.push(button(F.desc ? 'sort-descending' : 'sort-ascending', t(`by.${F.sort}`), (e, b) => orderMenu(b), { 'aria-haspopup': 'menu', 'aria-label': `${t('order')}: ${t(`by.${F.sort}`)}` }));
        const seen = (name, icon, label) => { const b = h('button', { type: 'button', class: 'glass-segmented__item', 'aria-pressed': String(F.look === name), 'aria-label': label, title: label }, glyph(icon)); b.addEventListener('click', () => look(name)); return b; };
        kids.push(h('div', { class: 'glass-segmented fx-looks', role: 'group', 'aria-label': t('look') }, seen('grid', 'squares-four', t('as_grid')), seen('list', 'rows', t('as_list'))));
      }
      if (p.kind !== 'home' && p.kind !== 'trash' && F.state !== 'failed' && (F.total || F.state === 'reading')) kids.push(button('sidebar-simple', t('details'), () => { F.info = !F.info; keep(); drawBar(); drawInfo(); }, { quiet: true, 'aria-pressed': String(F.info), 'data-for': 'details' }));
      if (F.tools) kids.push(...F.tools());
    }
    P.bar.replaceChildren(...kids);
    P.bar.hidden = !kids.some(k => !k.classList.contains('sp'));
  }
  function look(name) { F.look = name; keep(); draw(); body(); }
  function order(by, desc = by === F.sort ? !F.desc : by === 'modified' || by === 'size') { F.sort = by; F.desc = desc; keep(); if (F.place.kind === 'folder') read(); draw(); }
  function orderMenu(from) {
    menu([...['name', 'modified', 'size', 'kind'].map(by => ({ label: t(`by.${by}`), on: F.sort === by, radio: true, run: () => order(by, by === F.sort ? F.desc : undefined) })), null,
      { label: t('ascending'), on: !F.desc, radio: true, run: () => order(F.sort, false) }, { label: t('descending'), on: F.desc, radio: true, run: () => order(F.sort, true) },
      ...(phone() ? [null, { icon: 'check-circle', label: t('select'), run: () => { F.picking = true; steps(); marks(); } }] : [])], from, t('order'));
  }

  /* ---------- the content ---------- */
  const label = one => { const { entry, root: r } = one; return [entry.name, t(`kind.${kindOf(entry)}`), size(entry.size), when(entry.modified), r && r.top.state !== 'ready' ? t('no_answer') : ''].filter(Boolean).join(', '); };
  const words = one => one.root ? (one.root.top.state !== 'ready' ? t('no_answer') : t(one.root.shared ? 'shared_one' : 'yours_one')) : one.entry.kind === 'folder' ? when(one.entry.modified, true) : size(one.entry.size);
  const where = one => [(root(one.service) || {}).name, ...parentOf(one.entry.path).split('/')].filter(Boolean).join(' › ');
  /* the name, with what was looked for lit in it */
  function lit(name) {
    const q = F.place.kind === 'search' && S.norm(F.place.q);
    if (!q) return [name];
    /* macOS writes a letter and then its accent */
    const chars = [...name.normalize()], at = chars.map(c => S.norm(c)[0] || ' ').join('').indexOf(q), n = [...q].length;
    return at < 0 ? [name] : [chars.slice(0, at).join(''), h('mark', {}, chars.slice(at, at + n).join('')), chars.slice(at + n).join('')];
  }
  /* on a phone a long press chooses, and drags nothing */
  const drags = one => (one.root || phone() ? null : 'true');
  const tick = () => h('i', { class: 'fx-ck', 'aria-hidden': 'true' }, glyph('check'));
  function tile(one) {
    return h('div', { class: 'fx-it', role: 'option', 'data-id': idOf(one), 'data-pic': madeOf(one), draggable: drags(one), 'aria-label': label(one), tabindex: '-1' }, tick(), mini(one),
      h('span', { class: 'fx-n' }, one.entry.name), h('span', { class: 'fx-m' + (one.root && one.root.top.state !== 'ready' ? ' bad' : '') }, words(one)));
  }
  /* a line with its picture: what a phone and the recent files show */
  function line(one, second) {
    const dots = h('button', { type: 'button', class: 'fx-dots', tabindex: '-1', 'aria-label': t('actions_of', { name: one.entry.name }) }, glyph('dots-three'));
    dots.addEventListener('click', e => { e.stopPropagation(); if (F.sheetOf) F.sheetOf(one, dots); });
    return h('div', { class: 'fx-ln', role: 'option', 'data-id': idOf(one), 'data-pic': madeOf(one), draggable: drags(one), 'aria-label': `${label(one)}, ${where(one)}`, tabindex: '-1' }, tick(), mini(one),
      h('span', { class: 'fx-two' }, h('b', { class: 'fx-n' }, lit(one.entry.name)), h('em', {}, second)), one.root ? '' : dots);
  }
  const COLUMNS = { folder: ['modified', 'size', 'kind'], home: ['kind'], search: ['where', 'modified', 'size'] };
  function row(one, columns) {
    const { entry } = one, dots = button('dots-three', t('actions_of', { name: entry.name }), (e, b) => { e.stopPropagation(); if (!F.sel.has(idOf(one))) choose([idOf(one)]); F.menuOf(b); }, { cls: 'tertiary', quiet: true, tabindex: '-1' });
    const cell = { modified: () => when(entry.modified), size: () => size(entry.size), kind: () => one.root ? words(one) : t(`kind.${kindOf(entry)}`), where: () => where(one) };
    return h('tr', { role: 'row', class: 'fx-r', 'data-id': idOf(one), draggable: drags(one), tabindex: '-1' },
      h('td', { role: 'gridcell', class: 'glass-table__select' }, one.root ? '' : tick()),
      h('td', { role: 'gridcell' }, h('span', { class: 'fx-l' }, badge(entry), h('b', { class: 'fx-n' }, lit(entry.name)))),
      columns.map(c => h('td', { role: 'gridcell', class: c === 'size' ? 'glass-table__num' : 'glass-table__muted' }, cell[c]())),
      h('td', { role: 'gridcell', class: 'glass-table__actions' }, one.root || !F.menuOf ? '' : dots));
  }
  function table(entries) {
    const p = F.place, columns = COLUMNS[p.kind], sorts = p.kind === 'folder';
    const head = (by, cls) => {
      if (!sorts || by === 'where') return h('th', { role: 'columnheader', scope: 'col', class: cls }, t(`by.${by}`));
      const on = F.sort === by, b = h('button', { type: 'button', class: 'glass-table__sort' }, t(`by.${by}`), h('span', { class: 'glass-table__sort-icon', 'aria-hidden': 'true' }, on ? (F.desc ? '↓' : '↑') : ''));
      b.addEventListener('click', () => order(by));
      return h('th', { role: 'columnheader', scope: 'col', class: cls, 'aria-sort': on ? (F.desc ? 'descending' : 'ascending') : 'none' }, b);
    };
    P.every = h('input', { type: 'checkbox', class: 'glass-checkbox__input', 'aria-label': t('all') });
    P.every.addEventListener('change', () => (P.every.checked ? chooseAll() : choose([])));
    const box = h('span', { class: 'glass-checkbox__box' }, S.lineIcon('M20 6 9 17l-5-5'));
    return h('table', { class: 'glass-table glass-table--sticky', role: 'grid', 'aria-multiselectable': 'true', 'aria-label': titleOf(), 'aria-rowcount': F.total },
      h('thead', { role: 'rowgroup' }, h('tr', { role: 'row' }, h('th', { role: 'columnheader', class: 'glass-table__select' }, p.kind === 'home' ? '' : h('label', { class: 'glass-checkbox' }, P.every, box)), head('name', ''), columns.map(c => head(c, c === 'size' ? 'glass-table__num' : c)), h('th', { role: 'columnheader', class: 'glass-table__actions' }, h('span', { class: 'vh' }, t('actions'))))),
      h('tbody', { role: 'rowgroup' }, entries.map(one => row(one, columns))));
  }
  const group = (cls, kids) => h('div', { class: cls, role: 'listbox', 'aria-multiselectable': 'true', 'aria-label': titleOf() }, kids);

  function empty(icon, title, text, acts = []) {
    return h('div', { class: 'glass-empty fx-empty' }, icon instanceof Element ? icon : h('span', { class: 'glass-empty__icon', 'aria-hidden': 'true' }, glyph(icon)), h('p', { class: 'glass-empty__title' }, title), text ? h('p', { class: 'glass-empty__text' }, text) : '', acts.length ? h('div', { class: 'glass-empty__action' }, acts) : '');
  }
  function failed() {
    const p = F.place, r = F.answer, lost = r.status === 502 || r.status === 503 || r.status === 504, retry = button('arrows-clockwise', t('retry'), () => read(), { cls: 'primary' });
    if (p.kind === 'folder' && lost) {
      const name = titleOf({ kind: 'folder', source: p.source, path: '' });
      const others = F.roots.filter(one => one.service !== p.source && one.top.state === 'ready').slice(0, 3);
      return empty('plugs', t('lost.title'), t('lost.text', { name }), [retry, ...others.map(one => button(one.shared ? 'users-three' : 'folder-user', t('open_name', { name: one.name }), () => openOne(one.service)))]);
    }
    if (r.status === 429) return empty('warning', S.T.failed, F.why(r.body || {}), [retry]);
    if (r.status === 404) return empty('folder', t('gone.title'), t('gone.text'), [button('arrow-left', t('up'), up)]);
    const f = S.failure(r, t('home'));
    return empty('warning', f ? f.title : S.T.failed, f ? f.text : '', r.status === 401 ? [button(null, S.T.sign_in, () => { location.href = '/login?next=/shell'; }, { cls: 'primary' })] : [retry]);
  }
  function none() {
    const p = F.place;
    if (p.kind === 'home') return empty(drawing('folder'), t(F.configured ? 'none.title' : 'unset.title'), t(F.configured ? 'none.text' : 'unset.text'));
    if (p.kind === 'recent') return empty('clock-counter-clockwise', t('recent.none'), t('recent.none_text'));
    if (p.kind === 'trash') return empty('trash', t('trash.none'), t('trash.none_text'));
    if (p.kind === 'search') return p.q ? empty('magnifying-glass', t('search.none', { query: p.q }), t('search.none_text')) : empty('magnifying-glass', t('search_in'), t('search.start'));
    if (F.only) return empty(drawing('folder'), t('only.none'), '', [button(null, t('only.show_all'), () => { F.only = null; read(); })]);
    const acts = F.makes ? F.makes() : [];
    return empty(drawing('folder'), t('empty.title'), acts.length ? t(phone() ? 'empty.touch' : 'empty.text') : '', acts.map((a, i) => button(a.icon, a.label, (e, b) => a.run(b), { cls: i ? 'secondary' : 'primary' })));
  }
  function bones() {
    const one = () => h('div', { class: 'fx-it glass-skeleton' }, h('span', { class: 'glass-skeleton__block' }), h('span', { class: 'glass-skeleton__line' }));
    const flat = () => h('div', { class: 'fx-ln glass-skeleton' }, h('span', { class: 'glass-skeleton__line' }));
    const grid = F.look === 'grid' && F.place.kind === 'folder' || F.place.kind === 'home';
    return h('div', { class: grid ? 'fx-grid bones' : 'fx-lines bones', role: 'status', 'aria-label': S.T.loading }, Array.from({ length: grid ? 18 : 9 }, grid ? one : flat));
  }
  /* the recent files by day */
  function byDay() {
    const parts = new Map();
    for (const one of F.entries) {
      const ago = daysAgo(new Date(one.at)), key = ago <= 0 ? 'today' : ago === 1 ? 'yesterday' : ago < 7 ? 'this_week' : 'earlier';
      if (!parts.has(key)) parts.set(key, []);
      parts.get(key).push(one);
    }
    return group('fx-lines days', [...parts].map(([key, list]) => h('div', { role: 'group', 'aria-label': t(key) }, h('h3', { class: 'fx-h', 'aria-hidden': 'true' }, t(key)), list.map(one => {
      const what = t(`act.${one.act}`), el = line(one, phone() ? `${what} · ${when(one.at, true)}` : where(one));
      if (!phone()) el.append(h('span', { class: 'fx-act' }, one.program ? t('act.by_program', { act: what, program: one.program }) : what), h('time', { datetime: one.at }, key === 'today' || key === 'yesterday' ? S.fmt(new Date(one.at)) : when(one.at)));
      return el;
    }))));
  }
  let bonesAt = 0;
  /* `from`: only what was read after that is added */
  function body(from) {
    if (!shown()) return;
    const p = F.place, list = F.entries, grid = F.look === 'grid';
    clearTimeout(bonesAt);
    if (from === undefined) { drawBar(); if (phone()) drawPhone(); notes(); }
    if (F.state === 'reading') {
      /* what comes at once is not announced by a skeleton */
      bonesAt = setTimeout(() => { if (F.state === 'reading') { P.scroll.replaceChildren(bones()); P.scroll.setAttribute('aria-busy', 'true'); } }, P.scroll.firstChild ? 160 : 0);
      foot(); drawInfo();
      return;
    }
    P.scroll.removeAttribute('aria-busy');
    if (from !== undefined && P.list && P.list.isConnected) {
      P.list.append(...list.slice(from).map(one => P.list.matches('tbody') ? row(one, COLUMNS[p.kind]) : phone() && !grid ? line(one, second(one)) : tile(one)));
      marks(); foot();
      return;
    }
    const focus = P.scroll.contains(document.activeElement) || F.focusBack, top = P.scroll.scrollTop, kept = F.state === 'ready' && F.drawn === JSON.stringify(p);
    F.focusBack = false; F.drawn = JSON.stringify(p); F.renaming = null;
    F.made = new Map(items().filter(el => $('.fx-mini.ph', el)).map(el => [el.dataset.pic, $('.fx-mini.ph', el)]));
    const content = F.state === 'failed' ? failed() : !list.length ? none()
      : p.kind === 'recent' ? byDay() : p.kind === 'trash' ? F.trashed(list)
        : p.kind === 'search' ? (phone() ? group('fx-lines', list.map(one => line(one, where(one)))) : table(list))
          : grid ? group('fx-grid', list.map(tile)) : phone() ? group('fx-lines', list.map(one => line(one, second(one)))) : table(list);
    const atHome = phone() && p.kind === 'home' && F.state === 'ready' && apps().length > 0;
    P.scroll.replaceChildren(atHome ? h('div', { class: 'fx-home' }, content, h('div', { class: 'fx-apps' }, appPlaces())) : content);
    F.made = new Map();
    P.list = $('tbody', P.scroll) || P.scroll.firstChild;
    P.scroll.scrollTop = kept ? top : 0;
    for (const el of items()) if (F.takes && F.entryOf(el).entry.kind === 'folder' && p.kind !== 'trash') F.takes(el, () => { const one = F.entryOf(el); return F.sel.has(idOf(one)) && F.dragging ? null : { source: one.service, path: one.entry.path }; });
    marks(); foot(); drawInfo();
    if (focus) focusItem(F.entries.find(one => idOf(one) === F.at) || F.entries[0], true);
    if (F.more && P.scroll.scrollHeight <= P.scroll.clientHeight + 200) readMore();
  }
  const second = one => one.root ? words(one) : [when(one.entry.modified, true), size(one.entry.size)].filter(Boolean).join(' · ');
  function notes() {
    const p = F.place, out = [], tell = (icon, text, act) => out.push(h('div', { class: 'fx-note', role: 'status' }, glyph(icon), h('p', {}, text), act || ''));
    if (F.state === 'ready') {
      if ((p.kind === 'search' || p.kind === 'recent' || p.kind === 'trash') && (F.failed || []).length) tell('warning', t('failed_sources', { names: F.failed.map(s => (root(s) || { name: s }).name).join(', ') }), button(null, t('retry'), () => read()));
      else if (p.kind === 'search' && p.q && F.complete === false) tell('info', t('search.cut'));
      if (p.kind === 'folder' && F.truncated) tell('info', t('truncated', { count: F.total.toLocaleString(S.DATA.lang) }));
    }
    P.note.replaceChildren(...out);
  }
  function foot() {
    const p = F.place, n = F.entries.length, sel = F.sel.size, bits = [];
    if (F.state === 'ready' && n) {
      const folders = F.entries.filter(one => one.entry.kind === 'folder').length, bytes = F.entries.reduce((all, one) => all + (one.entry.size || 0), 0);
      bits.push(h('span', {}, [count(p.kind === 'search' ? 'results' : 'items', F.total), p.kind === 'folder' && !F.more && folders ? count('folders', folders) : '', p.kind === 'folder' && !F.more && bytes ? size(bytes) : ''].filter(Boolean).join(' · ')));
      if (sel) bits.push(h('span', {}, count('selected', sel)));
      if (F.leftOut && p.kind === 'folder') bits.push(h('span', { title: t('left_out_why') }, count('left_out', F.leftOut)));
    }
    const keys = F.keysOf ? F.keysOf() : [];
    P.foot.replaceChildren(...bits, h('span', { class: 'sp' }), h('span', { class: 'fx-keys', 'aria-hidden': 'true' }, F.state === 'ready' && n ? keys.flatMap(([key, what]) => [h('kbd', {}, key), what]) : ''));
  }

  /* ---------- choosing ---------- */
  const items = () => $$('[data-id]', P.scroll);
  F.entryOf = el => F.entries.find(one => idOf(one) === el.dataset.id) || (F.trashOf && F.trashOf(el.dataset.id)) || { entry: {} };
  let told = 0;
  function choose(ids, picking) {
    const had = F.picking;
    F.sel = new Set(ids);
    F.picking = phone() && (ids.length > 0 || !!picking);
    if (had !== F.picking) steps();
    marks();
    clearTimeout(told);
    if (ids.length) told = setTimeout(() => S.say(count('selected', ids.length)), 400);
  }
  const toggle = id => { const next = new Set(F.sel); if (!next.delete(id)) next.add(id); choose([...next]); F.anchor = id; };
  function through(id) {
    const all = F.entries.map(idOf), a = Math.max(0, all.indexOf(F.anchor)), b = all.indexOf(id);
    choose(all.slice(Math.min(a, b), Math.max(a, b) + 1));
  }
  function marks() {
    if (!shown()) return;
    const all = items();
    for (const el of all) { const on = F.sel.has(el.dataset.id); el.classList.toggle('sel', on); el.setAttribute('aria-selected', String(on)); el.tabIndex = -1; }
    const stop = all.find(el => el.dataset.id === F.at) || all[0];
    if (stop) stop.tabIndex = 0;
    if (P.every) { P.every.checked = F.sel.size > 0 && F.sel.size === F.entries.length; P.every.indeterminate = F.sel.size > 0 && F.sel.size < F.entries.length; }
    if (phone()) drawPhone();
    foot(); drawInfo();
    if (F.drawActs) F.drawActs();
  }
  function focusItem(one, still) {
    if (!one) { P.scroll.tabIndex = -1; return; }
    F.at = idOf(one);
    const el = items().find(x => x.dataset.id === F.at);
    if (!el) return;
    items().forEach(x => { x.tabIndex = -1; });
    el.tabIndex = 0;
    el.focus({ preventScroll: true });
    if (!still) el.scrollIntoView({ block: 'nearest' });
  }
  /* what a press of Enter or two clicks do */
  function enter(one) {
    if (!one || F.place.kind === 'trash') return;
    F.at = idOf(one);
    if (one.entry.kind === 'folder') { F.focusBack = !phone(); go({ kind: 'folder', source: one.service, path: one.entry.path }); }
    else F.see(one);
  }
  function drawInfo() {
    if (!P.info || phone()) return;
    const on = F.info && F.place.kind !== 'home' && F.place.kind !== 'trash' && F.state === 'ready' && F.entries.length > 0;
    P.fx.classList.toggle('with', on);
    if (on && F.details) F.details(P.info);
  }

  /* ---------- the pointer, the finger and the keys ---------- */
  function wire() {
    const { scroll } = P;
    let hold = 0, long = false;
    scroll.addEventListener('click', e => {
      const el = e.target.closest('[data-id]');
      if (long) { long = false; return; }
      if (!el) { if (!phone() && !e.target.closest('button,input,label,a') && F.sel.size) choose([]); return; }
      if (e.target.closest('.fx-edit')) return;
      const { id } = el.dataset, one = F.entryOf(el);
      F.at = id;
      if (one.root) { if (phone() || e.pointerType === 'touch') enter(one); else { focusItem(one, true); marks(); } return; }
      if (e.target.closest('.fx-ck') && !phone()) toggle(id);
      else if (phone() || e.pointerType === 'touch') { if (F.picking || F.sel.size) toggle(id); else if (F.place.kind === 'trash') toggle(id); else enter(one); }
      else if (e.ctrlKey || e.metaKey) toggle(id);
      else if (e.shiftKey) through(id);
      else { choose([id]); F.anchor = id; }
      focusItem(one, true);
    });
    scroll.addEventListener('dblclick', e => { const el = e.target.closest('[data-id]'); if (el && !phone() && !e.target.closest('.fx-ck,.fx-edit,button') && !e.ctrlKey && !e.shiftKey) enter(F.entryOf(el)); });
    /* a long press chooses, as on any phone */
    scroll.addEventListener('pointerdown', e => {
      long = false;
      if (e.pointerType === 'mouse') return;
      const el = e.target.closest('[data-id]'), x = e.clientX, y = e.clientY;
      if (!el || F.entryOf(el).root || e.target.closest('button')) return;
      clearTimeout(hold);
      hold = setTimeout(() => { long = true; if (navigator.vibrate) navigator.vibrate(12); toggle(el.dataset.id); }, 430);
      const off = new AbortController(), stop = () => { clearTimeout(hold); off.abort(); };
      const at = { signal: off.signal, passive: true };
      scroll.addEventListener('pointermove', m => { if (Math.hypot(m.clientX - x, m.clientY - y) > 10) stop(); }, at);
      for (const end of ['pointerup', 'pointercancel']) scroll.addEventListener(end, stop, at);
    });
    scroll.addEventListener('contextmenu', e => {
      if (e.target.closest('.fx-edit')) return;
      e.preventDefault();
      if (phone() || long || e.pointerType === 'touch' || !F.menuOf) return;
      const el = e.target.closest('[data-id]'), one = el && F.entryOf(el);
      if (one && one.root) return;
      if (el && !F.sel.has(el.dataset.id)) { choose([el.dataset.id]); F.at = el.dataset.id; }
      if (!el) choose([]);
      /* by the key of the menu it opens beside the thing */
      const r = el && el.getBoundingClientRect(), byKey = el && !e.clientX && !e.clientY;
      F.menuOf(byKey ? { x: r.left + 40, y: r.top + 40, el } : { x: e.clientX, y: e.clientY, el: el || P.scroll });
    });
    let sought = '', soughtAt = 0;
    P.fx.addEventListener('keydown', e => {
      if (S.layered() || F.seeing || /^(input|textarea)$/i.test(e.target.tagName) && e.target.type !== 'checkbox') return;
      const cmd = e.ctrlKey || e.metaKey, all = F.entries, inside = P.scroll.contains(e.target) || e.target === F.win.el || e.target === P.scroll, i = all.findIndex(one => idOf(one) === F.at);
      const done = () => { e.preventDefault(); e.stopPropagation(); };
      if (cmd && e.key.toLowerCase() === 'f') { done(); P.field.focus(); P.field.select(); return; }
      if (e.altKey && e.key === 'ArrowLeft') { done(); backward(); return; }
      if (e.altKey && e.key === 'ArrowRight') { done(); forward(); return; }
      if ((e.altKey && e.key === 'ArrowUp') || (e.key === 'Backspace' && inside)) { done(); F.focusBack = true; up(); return; }
      if (cmd && e.key.toLowerCase() === 'i') { done(); F.info = !F.info; keep(); drawBar(); drawInfo(); return; }
      if (cmd && e.key.toLowerCase() === 'a' && inside) { done(); chooseAll(); return; }
      if (F.key && F.key(e, inside)) { done(); return; }
      if (!inside || e.target.closest('button') || e.altKey) return;
      const move = to => {
        done();
        const one = all[Math.max(0, Math.min(all.length - 1, to))];
        if (!one) return;
        focusItem(one);
        if (one.root) return;
        if (e.shiftKey) through(F.at); else if (!cmd) { choose([F.at]); F.anchor = F.at; }
      };
      const grid = !!$('.fx-grid', P.scroll), wide = grid ? Math.max(1, items().filter((el, k, list) => el.offsetTop === list[0].offsetTop).length) : 1;
      const from = i < 0 ? -1 : i;
      if (e.key === 'ArrowDown') move(i < 0 ? 0 : i + wide >= all.length && i < all.length - 1 && grid ? all.length - 1 : i + wide);
      else if (e.key === 'ArrowUp') move(i - wide < 0 && grid ? 0 : i - wide);
      else if (e.key === 'ArrowRight' && grid) move(from + 1);
      else if (e.key === 'ArrowLeft' && grid) move(from - 1);
      else if (e.key === 'Home') move(0);
      else if (e.key === 'End') move(all.length - 1);
      else if (e.key === 'Enter' && !cmd) { done(); enter(all[i]); }
      else if (e.key === ' ') { done(); const one = all[i]; if (!one || one.root) return; if (cmd) toggle(F.at); else if (one.entry.kind === 'folder' || F.place.kind === 'trash') toggle(F.at); else F.see(one); }
      else if (e.key.length === 1 && !cmd) {
        /* letters go to the name that begins so */
        const now = Date.now();
        sought = now - soughtAt > 900 ? S.norm(e.key) : sought + S.norm(e.key); soughtAt = now;
        const start = sought.length > 1 ? Math.max(0, i) : i + 1, ring = [...all.slice(start), ...all.slice(0, start)], one = ring.find(x => S.norm(x.entry.name).startsWith(sought));
        if (one) move(all.indexOf(one));
      }
    });
  }

  Object.assign(F, { where, words, titleOf, shown, chosen, choose, focusItem, enter, go, up, read, refresh, body, draw, steps, empty, tick, line, group, items });
})();
