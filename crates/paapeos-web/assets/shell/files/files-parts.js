/* What the files are drawn with (ADR 93): the words, the glyphs, the small pictures, the tree of the shared folders, a
   menu and a panel. Read before files.js, which goes to the places and draws them. No markup is written from data: every
   text goes in through text nodes. */
'use strict';
(() => {
  const S = window.paapeosShell;
  if (!S || !S.window || S.files) return;
  const { h, $, $$, DATA, phone } = S;
  const os = $('#os');
  const KEPT = 'paapeos.files';
  /* ---------- the words, in the language of the page ---------- */
  const t = (key, with_ = {}) => Object.entries(with_).reduce((text, [k, v]) => text.replaceAll(`{${k}}`, v), DATA.files[key] || key);
  const plural = new Intl.PluralRules(DATA.lang);
  const count = (key, n, more = {}) => t(`${key}.${plural.select(n) === 'one' ? 'one' : 'other'}`, { count: n.toLocaleString(DATA.lang), ...more });
  function size(bytes) {
    if (bytes == null) return '';
    const units = ['B', 'KB', 'MB', 'GB', 'TB'];
    let i = 0;
    while (bytes >= 1000 && i < 4) { bytes /= 1000; i++; }
    return bytes.toLocaleString(DATA.lang, { maximumFractionDigits: i && bytes < 100 ? 1 : 0 }) + ' ' + units[i];
  }
  const dayOf = d => new Date(d.getFullYear(), d.getMonth(), d.getDate());
  const daysAgo = d => Math.round((dayOf(new Date()) - dayOf(d)) / 86400000);
  /* `brief`: without the hour of a day that is not today or yesterday */
  function when(iso, brief) {
    if (!iso) return '';
    const d = new Date(iso), ago = daysAgo(d);
    if (ago === 0) return t('today_at', { time: S.fmt(d) });
    if (ago === 1) return t('yesterday_at', { time: S.fmt(d) });
    const year = d.getFullYear() === new Date().getFullYear() ? undefined : 'numeric';
    const day = d.toLocaleDateString(DATA.lang, { day: 'numeric', month: 'short', year }).replaceAll('.', '');
    return brief || year ? day : `${day}, ${S.fmt(d)}`;
  }

  /* ---------- the glyphs and the drawings ---------- */
  let glyphs = null;
  const NS = 'http://www.w3.org/2000/svg';
  function glyph(name) {
    const svg = document.createElementNS(NS, 'svg'), one = glyphs && glyphs.getElementById(name);
    for (const [k, v] of [['viewBox', '0 0 256 256'], ['class', 'gp'], ['aria-hidden', 'true']]) svg.setAttribute(k, v);
    if (one) for (const part of one.children) svg.append(document.importNode(part, true));
    return svg;
  }
  /* what a name says a file is, finer than the server's kinds, which say what a browser may show */
  const ENDS = { xls: 'sheet', xlsx: 'sheet', ods: 'sheet', csv: 'sheet', doc: 'document', docx: 'document', odt: 'document', rtf: 'document', epub: 'document', ppt: 'slides', pptx: 'slides', odp: 'slides', zip: 'archive', rar: 'archive', '7z': 'archive', gz: 'archive', tar: 'archive', heic: 'image', avif: 'image', svg: 'image', tif: 'image', tiff: 'image', avi: 'video', m4a: 'audio', aac: 'audio', wma: 'audio' };
  const GLYPHS = { folder: 'folder', image: 'file-image', video: 'file-video', audio: 'file-audio', pdf: 'file-pdf', text: 'file-text', sheet: 'file-xls', document: 'file-doc', slides: 'file-doc', archive: 'file-zip', other: 'file' };
  const endOf = name => { const i = name.lastIndexOf('.'); return i > 0 ? name.slice(i + 1).toLowerCase() : ''; };
  const kindOf = e => e.kind === 'folder' ? 'folder' : (e.media === 'other' || e.media === 'unknown' ? ENDS[endOf(e.name)] || 'other' : ENDS[endOf(e.name)] === 'sheet' ? 'sheet' : e.media);

  /* ---------- where things are ---------- */
  const F = S.files = {
    win: null, roots: [], configured: true, place: { kind: 'home' }, past: [], future: [],
    entries: [], total: 0, sel: new Set(), at: null, anchor: null, picking: false, seeing: null,
    ...{ look: 'grid', sort: 'name', desc: false, info: true }, only: null, made: new Map(),
  };
  try { const kept = JSON.parse(localStorage.getItem(KEPT)) || {}; for (const k of ['look', 'sort', 'desc', 'info']) if (typeof kept[k] === typeof F[k]) F[k] = kept[k]; } catch (e) { }
  const keep = () => { try { localStorage.setItem(KEPT, JSON.stringify({ look: F.look, sort: F.sort, desc: F.desc, info: F.info })); } catch (e) { } };
  const root = source => F.roots.find(r => r.service === source);
  const can = (source, ...rights) => { const r = root(source); return !!r && rights.every(one => (r.rights || []).includes(one)); };
  const idOf = one => `${one.service}:${one.entry.path}`;
  const parentOf = path => path.split('/').slice(0, -1).join('/');
  const nameOf = path => path.split('/').pop();
  const joined = (path, name) => path ? `${path}/${name}` : name;
  const address = (source, what, params) => `/api/v1/files/${encodeURIComponent(source)}${what ? '/' + what : ''}?${new URLSearchParams(params)}`;
  const ask = (method, path, body, stop) => S.api(method, path, body, 45000, stop).catch(e => ({ status: 0, ok: false, body: null, lost: e.name === 'TimeoutError' ? 'slow' : 'unreachable' }));

  /* ---------- small pieces ---------- */
  /* a button of glass: `quiet`, only its glyph, with its name for who does not see it */
  function button(icon, label, run, { cls = 'secondary', quiet = false, ...attrs } = {}) {
    const b = h('button', { type: 'button', class: `glass-btn glass-btn--${cls} glass-btn--sm ${quiet ? 'glass-btn--icon' : 'glass-btn--auto'}`, 'aria-label': quiet ? label : null, title: quiet ? label : null, ...attrs }, icon ? glyph(icon) : null, quiet ? null : label);
    if (run) b.addEventListener('click', e => run(e, b));
    return b;
  }
  const chip = (label, on, run) => { const b = h('button', { type: 'button', class: 'glass-badge glass-badge--md glass-badge--interactive' + (on ? ' glass-badge--selected' : ''), 'aria-pressed': String(on) }, label); b.addEventListener('click', run); return b; };
  const drawing = name => h('img', { src: `/shell/assets/files-${name}.svg`, alt: '', draggable: 'false' });

  /* ---------- small pictures: two at a time, and only of what is in sight ----------
     The server makes them for pictures. A frame of a video is taken here, as the server only keeps the file. */
  const waiting = [], frames = new Map();
  let making = 0;
  const sight = new IntersectionObserver(all => {
    for (const { isIntersecting, target } of all) if (isIntersecting) { sight.unobserve(target); waiting.push(target); }
    turn();
  }, { rootMargin: '240px' });
  function turn() {
    while (making < 2 && waiting.length) {
      const el = waiting.shift();
      if (!el.isConnected) continue;
      making++;
      el.fill().catch(() => { }).finally(() => { making--; turn(); });
    }
  }
  const loaded = img => new Promise((yes, no) => { img.onload = yes; img.onerror = no; });
  async function picture(el, one, wide) {
    const src = address(one.service, 'thumb', { path: one.entry.path, size: wide ? 640 : 320 });
    for (let tries = 0; tries < 2; tries++) {
      const img = h('img', { alt: '', draggable: 'false', decoding: 'async' }), done = loaded(img);
      img.src = src;
      try { await done; el.replaceChildren(img); el.classList.add('ph'); return; } catch (e) { await new Promise(go => setTimeout(go, 1200)); }
    }
  }
  /* 8 s of patience: a video whose index is at its end may be long to open */
  function frameOf(one) {
    const key = madeOf(one);
    if (frames.size > 80) frames.delete(frames.keys().next().value);
    if (!frames.has(key)) frames.set(key, new Promise((yes, no) => {
      const v = h('video', { preload: 'metadata', playsinline: true });
      const end = () => { clearTimeout(late); v.removeAttribute('src'); v.load(); };
      const late = setTimeout(() => { end(); no(); }, 8000);
      v.muted = true;
      v.addEventListener('loadedmetadata', () => { v.currentTime = Math.min(1, (v.duration || 2) / 2); });
      v.addEventListener('seeked', () => {
        const c = h('canvas', {}), k = Math.min(1, 480 / Math.max(1, v.videoWidth));
        c.width = v.videoWidth * k; c.height = v.videoHeight * k;
        c.getContext('2d').drawImage(v, 0, 0, c.width, c.height);
        yes({ canvas: c, seconds: v.duration }); end();
      }, { once: true });
      v.addEventListener('error', () => { end(); no(); });
      v.src = address(one.service, 'content', { path: one.entry.path });
    }));
    return frames.get(key);
  }
  const clockOf = s => { s = Math.round(s); const two = n => String(n).padStart(2, '0'), hours = Math.floor(s / 3600); return (hours ? hours + ':' + two(Math.floor(s / 60) % 60) : Math.floor(s / 60)) + ':' + two(s % 60); };
  async function frame(el, one) {
    if ((navigator.connection || {}).saveData) return;
    const { canvas, seconds } = await frameOf(one), own = h('canvas', {});
    own.width = canvas.width; own.height = canvas.height;
    own.getContext('2d').drawImage(canvas, 0, 0);
    el.replaceChildren(own, h('i', { class: 'fx-play' }, glyph('play')), Number.isFinite(seconds) ? h('b', { class: 'fx-long' }, clockOf(seconds)) : '');
    el.classList.add('ph');
  }
  /* the picture of a thing: a folder of glass, a photograph, a frame, or the sheet of a document */
  /* F.made: those already made, for a list that is drawn anew */
  const madeOf = one => `${idOf(one)}@${one.entry.modified}`;
  function mini(one, wide) {
    const { entry } = one, kind = kindOf(entry), end = endOf(entry.name), was = !wide && F.made.get(madeOf(one));
    if (was) { F.made.delete(madeOf(one)); return was; }
    const el = h('span', { class: `fx-mini k-${kind}`, 'aria-hidden': 'true' });
    if (kind === 'folder') el.append(drawing('folder'));
    else if (kind === 'audio' || kind === 'video' || kind === 'image' || kind === 'archive') el.append(glyph(kind === 'audio' ? 'music-notes' : GLYPHS[kind]));
    else el.append(drawing('sheet'), end && end.length < 6 ? h('b', {}, end.toUpperCase()) : '');
    if (one.gone) return el;
    if (entry.media === 'image') el.fill = () => picture(el, one, wide);
    else if (entry.media === 'video') el.fill = () => frame(el, one);
    if (el.fill) sight.observe(el);
    return el;
  }
  const badge = entry => { const kind = kindOf(entry); return h('i', { class: `fx-gl k-${kind}`, 'aria-hidden': 'true' }, glyph(GLYPHS[kind])); };

  /* ---------- the tree: the shared folders, and the folders in them, read when they are opened ---------- */
  /* `pick(source, path)` when one is chosen; `off(source, path)` says which may not be; `chosen()` the id of the one that is */
  F.makeTree = ({ label, pick, off, chosen: now, heads }) => {
    const el = h('ul', { class: 'glass-tree fx-tree', role: 'tree', 'aria-label': label });
    const nodes = new Map();
    const node = (source, path) => { const id = `${source}:${path}`; if (!nodes.has(id)) nodes.set(id, { id, source, path, open: false, kids: null }); return nodes.get(id); };
    async function kids(n) {
      const all = [];
      let r;
      do {
        r = await ask('GET', address(n.source, '', { path: n.path, offset: all.length, limit: 200, only: 'folders' }));
        if (!r.ok || !r.body.listing.entries.length) break;
        all.push(...r.body.listing.entries);
      } while (all.length < Math.min(r.body.listing.total, 2000));
      if (r.ok) n.kids = all.map(e => node(n.source, e.path));
      n.failed = !r.ok;
    }
    async function open(n, on = !n.open) {
      n.open = on;
      if (on && !n.kids) { paint(); await kids(n); }
      paint();
    }
    function row(n, level) {
      const r = !n.path && root(n.source), name = n.path ? nameOf(n.path) : r.name, lost = r && r.top.state !== 'ready';
      const leaf = !!n.kids && !n.kids.length, is = now() === n.id, dead = !!off && off(n.source, n.path);
      const twist = h('span', { class: 'glass-tree__twisty', 'aria-hidden': 'true' }, leaf ? '' : glyph('caret-right'));
      const li = h('li', { role: 'treeitem', 'aria-level': level, 'aria-expanded': leaf ? null : String(n.open), 'aria-selected': String(is), 'aria-disabled': dead ? 'true' : null, tabindex: '-1', 'data-id': n.id, 'aria-label': name + (lost ? ', ' + t('no_answer') : '') });
      const line = h('div', { class: 'glass-tree__row' + (n.open ? ' is-expanded' : '') + (is ? ' is-selected' : '') + (dead ? ' is-disabled' : '') }, twist,
        h('span', { class: 'glass-tree__icon', 'aria-hidden': 'true' }, glyph(r ? (r.shared ? 'users-three' : 'folder-user') : n.open && !leaf ? 'folder-open' : 'folder')),
        h('span', { class: 'glass-tree__label' }, name), lost ? h('span', { class: 'fx-lost', title: t('no_answer') }, glyph('plugs')) : '');
      /* past some levels the names would have no room */
      line.style.setProperty('--gl-tree-level', Math.min(level, 6));
      twist.addEventListener('click', e => { e.stopPropagation(); if (!leaf) open(n); });
      line.addEventListener('click', () => { if (!dead) pick(n.source, n.path); });
      li.append(line);
      li.node = n;
      if (F.takes) F.takes(line, () => (dead ? null : { source: n.source, path: n.path }), () => { if (!n.open && !leaf) open(n, true); });
      if (n.open && n.kids && n.kids.length) li.append(h('ul', { role: 'group', class: 'glass-tree__group' }, n.kids.map(k => row(k, level + 1))));
      return li;
    }
    function paint() {
      const focus = el.contains(document.activeElement) && document.activeElement.dataset.id;
      const own = F.roots.filter(r => !r.shared), others = F.roots.filter(r => r.shared);
      const part = (key, list) => list.length ? [heads && own.length && others.length ? h('li', { role: 'none', class: 'fx-h' }, t(key)) : '', ...list.map(r => row(node(r.service, ''), 1))] : [];
      el.replaceChildren(...[...part('yours', own), ...part('shared', others)].filter(Boolean));
      const all = $$('[role=treeitem]', el), stop = all.find(li => li.dataset.id === (focus || now())) || all[0];
      if (stop) { stop.tabIndex = 0; if (focus) stop.focus({ preventScroll: true }); }
    }
    el.addEventListener('keydown', e => {
      const at = e.target.closest('[role=treeitem]'), all = $$('[role=treeitem]', el), i = all.indexOf(at);
      if (!at || e.ctrlKey || e.metaKey || e.altKey) return;
      const to = li => { if (li) { all.forEach(x => { x.tabIndex = -1; }); li.tabIndex = 0; li.focus(); } };
      const does = {
        ArrowDown: () => to(all[i + 1]), ArrowUp: () => to(all[i - 1]), Home: () => to(all[0]), End: () => to(all[all.length - 1]),
        ArrowRight: () => { if (at.node.open) to($('[role=treeitem]', at)); else if (at.hasAttribute('aria-expanded')) open(at.node, true); },
        ArrowLeft: () => { if (at.node.open) open(at.node, false); else to(at.parentElement.closest('[role=treeitem]')); },
        Enter: () => { if (!at.hasAttribute('aria-disabled')) pick(at.node.source, at.node.path); },
      };
      does[' '] = does.Enter;
      if (does[e.key]) { e.preventDefault(); e.stopPropagation(); does[e.key](); }
    });
    return {
      el, paint, open: (source, path) => open(node(source, path), true),
      /* the folders on the way to a place are opened */
      async reveal(source, path) {
        const parts = path ? path.split('/') : [];
        for (let i = 0; i < parts.length; i++) { const n = node(source, parts.slice(0, i).join('/')); n.open = true; if (!n.kids) await kids(n); }
        paint();
        const at = $('[aria-selected=true]>.glass-tree__row', el);
        if (at) at.scrollIntoView({ block: 'nearest' });
      },
      async reread() { await Promise.all([...nodes.values()].filter(n => n.kids).map(kids)); paint(); },
    };
  };

  /* ---------- a menu: beside what opened it on a computer, a sheet on a phone ---------- */
  /* an entry is null for a line, or {icon, label, key, run, on, radio, danger, layer}: `layer` when what it does opens another */
  function menu(entries, from, title, head) {
    const point = from && !(from instanceof Element) ? from : null, opener = point ? point.el : from;
    const list = h('div', { class: 'fx-menu glass-menu', role: 'menu', 'aria-label': title });
    for (const e of entries) {
      if (!e) { if (list.lastChild && !list.lastChild.matches('hr')) list.append(h('hr', { class: 'glass-menu__separator' })); continue; }
      const b = h('button', { type: 'button', class: 'glass-menu__item' + (e.danger ? ' glass-menu__item--danger' : ''), role: e.radio ? 'menuitemradio' : 'menuitem', 'aria-checked': e.radio ? String(!!e.on) : null, tabindex: '-1' },
        e.radio ? h('span', { class: 'glass-menu__check' }, e.on ? glyph('check') : '') : h('span', { class: 'glass-menu__icon' }, e.icon ? glyph(e.icon) : ''), h('span', { class: 'glass-menu__label' }, e.label), e.key && !phone() ? h('kbd', { class: 'glass-menu__trailing', 'aria-hidden': 'true' }, e.key) : '');
      b.addEventListener('click', () => { if (!e.layer) S.closeLayer(); e.run(b); });
      list.append(b);
    }
    if (list.lastChild && list.lastChild.matches('hr')) list.lastChild.remove();
    list.addEventListener('keydown', e => {
      const all = $$('button', list), i = all.indexOf(document.activeElement), to = { ArrowDown: all[i + 1] || all[0], ArrowUp: all[i - 1] || all[all.length - 1], Home: all[0], End: all[all.length - 1] }[e.key];
      const typedTo = e.key.length === 1 && e.key !== ' ' && all.find((b, k) => k > i && S.norm(b.textContent).startsWith(S.norm(e.key)));
      if (to || typedTo) { e.preventDefault(); (to || typedTo).focus(); }
    });
    if (phone()) { sheet(title, [head || '', list], opener, { bare: true }); }
    else {
      const box = S.layer('fx-pop', list, opener, { role: 'presentation' }), o = os.getBoundingClientRect(), r = point ? { left: point.x, right: point.x, bottom: point.y, top: point.y } : from.getBoundingClientRect();
      const w = box.offsetWidth, tall = box.offsetHeight, below = r.bottom + 6 + tall < o.bottom - 8;
      box.style.left = Math.max(8, Math.min(o.width - w - 8, (point ? r.left : r.right - w < 8 ? r.left : r.left) - o.left)) + 'px';
      box.style.top = Math.max(8, (below ? r.bottom + (point ? 0 : 6) : Math.max(8, r.top - tall - (point ? 0 : 6))) - o.top) + 'px';
    }
    const first = $('[aria-checked=true]', list) || $('button', list);
    if (first) first.focus({ preventScroll: true });
  }
  /* a panel over everything: in the middle on a computer, from the foot on a phone */
  function sheet(title, kids, from, { cls = '', acts, bare, gone } = {}) {
    const x = h('button', { type: 'button', class: 'lay-x', 'aria-label': S.T.close }, glyph('x'));
    x.addEventListener('click', () => S.closeLayer());
    const all = document.createDocumentFragment();
    all.append(h('div', { class: 'grab', 'aria-hidden': 'true' }, h('i')), bare ? '' : h('div', { class: 'lay-h' }, h('h2', {}, title), x), h('div', { class: 'fx-sheet' }, kids, acts ? h('div', { class: 'fx-sheet-a' }, acts) : ''));
    return S.layer(`lay fx-lay ${cls}`, all, from, { label: title, modal: true, dim: true, gone });
  }
  F.readGlyphs = () => glyphs ? Promise.resolve() : fetch('/shell/assets/files-glyphs.svg', { credentials: 'same-origin' }).then(r => r.text()).then(text => { glyphs = new DOMParser().parseFromString(text, 'image/svg+xml'); }).catch(() => null);
  F.ready = () => !!glyphs;
  Object.assign(F, { t, count, size, when, daysAgo, glyph, button, chip, drawing, mini, madeOf, badge, kindOf, clockOf, root, can, idOf, parentOf, nameOf, joined, address, ask, keep, menu, sheet });
})();
