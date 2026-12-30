/* What a file is (ADR 93): beside the list, and over the whole of the window, from the storage as it is, a piece at a
   time. Pictures, video, sound, PDF and text; the rest says that it is only downloaded. The one before and the one after
   are those of the list it was opened from. */
'use strict';
(() => {
  const S = window.paapeosShell, F = S && S.files;
  if (!F || F.see) return;
  const { h, $, phone } = S;
  const { t, count, size, when, glyph, button, idOf, address, mini, kindOf, clockOf, root, choose, chosen, where, shown } = F;
  const P = F.parts;
  const TEXT = 512 * 1024;
  const content = one => address(one.service, 'content', { path: one.entry.path });
  const facts = one => {
    const r = root(one.service) || {}, { entry } = one;
    return [[t('by.modified'), when(entry.modified)], [t('by.size'), size(entry.size)], [t('by.kind'), t(`kind.${kindOf(entry)}`)], [t('by.where'), where(one)], [t('who_sees'), t(r.shared ? 'who_shared' : 'who_you')]].filter(([, v]) => v);
  };
  const list = one => h('dl', { class: 'fx-facts' }, facts(one).map(([k, v]) => h('div', {}, h('dt', {}, k), h('dd', {}, v))));

  /* ---------- beside the list ---------- */
  F.details = box => {
    const all = chosen(), one = all.length === 1 ? all[0] : null;
    const key = all.map(x => idOf(x) + x.entry.modified).join('|') + F.titleOf();
    if (box.dataset.of === key) return;
    box.dataset.of = key;
    const deeds = F.deeds(all);
    if (!one) {
      const bytes = all.reduce((n, x) => n + (x.entry.size || 0), 0);
      box.replaceChildren(h('div', { class: 'fx-info-0' }, all.length ? h('div', { class: 'fx-stack' }, all.slice(0, 3).reverse().map((x, i, few) => { const m = mini(x); m.classList.add('n' + (few.length - 1 - i)); return m; })) : F.drawing('folder'),
        h('h3', {}, all.length ? count('selected', all.length) : F.titleOf()), h('p', {}, all.length ? size(bytes) : t('choose_one'))));
      return;
    }
    const big = mini(one, true), act = n => deeds[n] && button(deeds[n].icon, deeds[n].label, (e, b) => deeds[n].run(b), { quiet: true });
    box.replaceChildren(big, h('h3', {}, one.entry.name), h('p', { class: 'fx-kind' }, [t(`kind.${kindOf(one.entry)}`), size(one.entry.size)].filter(Boolean).join(' · ')), list(one), h('span', { class: 'fx-fill' }),
      h('div', { class: 'fx-does' }, button(deeds.open.icon, t('open'), () => F.enter(one), { cls: 'primary' }), act('download') || '', act('rename') || '', act('take') || '', button('dots-three', t('more'), (e, b) => F.menuOf(b), { quiet: true, 'aria-haspopup': 'menu' })));
  };
  F.detailSheet = (one, from) => F.sheet(t('details'), [h('div', { class: 'fx-head' }, mini(one), h('div', {}, h('h2', {}, one.entry.name), h('p', {}, t(`kind.${kindOf(one.entry)}`)))), list(one)], from);

  /* ---------- over the window ---------- */
  let view = null;
  F.stopSeeing = () => {
    if (!view) return;
    const { el, one, stop, head } = view;
    view = null; F.seeing = null;
    if (stop) stop();
    el.remove(); head.remove();
    F.win.el.classList.remove('seeing');
    if (shown() && F.state === 'ready') { F.at = idOf(one); F.focusItem(F.entries.find(x => idOf(x) === F.at)); }
  };
  const siblings = () => F.entries.filter(one => one.entry.kind === 'file');
  F.see = one => {
    if (!one || !shown()) return;
    const first = !view;
    if (view) { if (view.stop) view.stop(); view.el.remove(); view.head.remove(); }
    const all = siblings(), i = all.findIndex(x => idOf(x) === idOf(one));
    F.seeing = one; F.at = idOf(one);
    if (!phone()) choose([idOf(one)]);
    const deeds = F.deeds([one]), does = n => deeds[n] && button(deeds[n].icon, deeds[n].label, (e, b) => { if (!deeds[n].layer) F.stopSeeing(); deeds[n].run(b); if (first) F.steps(); }, { quiet: true, cls: 'secondary' });
    const out = button('arrow-left', phone() ? S.T.back : t('back_to_folder'), () => { F.stopSeeing(); F.steps(); }, { quiet: phone() });
    const down = deeds.download && button('download-simple', t('download'), () => deeds.download.run(), { quiet: true });
    const bin = deeds.trash && button('trash', deeds.trash.label, () => { const next = all[i + 1] || all[i - 1]; deeds.trash.run(); if (next && next !== one) F.see(next); else { F.stopSeeing(); F.steps(); } }, { quiet: true });
    const stage = h('div', { class: 'fx-stage' }), info = h('div', { class: 'fx-see-i' }), tools = h('div', { class: 'fx-zoom' });
    const head = h('header', { class: 'fx-see-h' }, out, h('h2', { tabindex: '-1' }, one.entry.name), h('em', {}, phone() ? '' : size(one.entry.size)), h('span', { class: 'sp' }), down || '', phone() ? '' : does('take') || '', bin || '');
    const turn = by => { const to = all[(i + by + all.length) % all.length]; if (to && to !== one) F.see(to); };
    const arrow = (cls, icon, label, by) => { const b = h('button', { type: 'button', class: 'fx-turn ' + cls, 'aria-label': label }, glyph(icon)); b.addEventListener('click', () => turn(by)); return b; };
    const kind = one.entry.media, flat = kind === 'pdf' || kind === 'text';
    /* the pictures round this one: a folder may hold thousands */
    const near = all.slice(Math.max(0, i - 9), Math.max(0, i - 9) + 19);
    const strip = !flat && all.length > 1 ? h('div', { class: 'fx-strip', role: 'group', 'aria-label': t('in_folder') }, near.map(x => { const b = h('button', { type: 'button', 'aria-label': x.entry.name, 'aria-current': x === one ? 'true' : null }, mini(x)); b.addEventListener('click', () => F.see(x)); return b; })) : '';
    const el = h('section', { class: `fx-see s-${kind}`, role: 'group', 'aria-label': t('preview_of', { name: one.entry.name }), tabindex: '-1' }, phone() ? head : '', stage,
      all.length > 1 && !phone() ? [arrow('before', 'caret-left', t('previous'), -1), arrow('after', 'caret-right', t('next'), 1)] : '',
      h('footer', {}, h('div', { class: 'fx-see-f' }, phone() && kind === 'pdf' ? '' : h('span', {}, t('n_of', { n: i + 1, all: all.length })), info, h('span', { class: 'sp' }), tools), strip));
    view = { el, one, head, stop: null };
    F.win.el.classList.add('seeing');
    /* on a computer its name and what may be done with it stand in the bar of the window */
    if (!phone()) F.win.title.after(head);
    P.fx.append(el);
    const now = $('[aria-current]', strip || el);
    if (now) now.parentElement.scrollLeft = now.offsetLeft - now.parentElement.clientWidth / 2 + now.offsetWidth / 2;
    if (first) F.steps();
    const keys = e => {
      if (e.ctrlKey || e.metaKey || e.altKey || S.layered()) return;
      const plain = !/^(input|video)$/i.test(e.target.tagName);
      const does_ = { ArrowLeft: () => plain && turn(-1), ArrowRight: () => plain && turn(1), PageUp: () => !flat && turn(-1), PageDown: () => !flat && turn(1), Delete: () => bin && bin.click(), ' ': () => { if (/^button$/i.test(e.target.tagName)) return false; if (view.space) view.space(); else out.click(); }, '+': () => view.zoom && view.zoom(1), '=': () => view.zoom && view.zoom(1), '-': () => view.zoom && view.zoom(-1), f: () => view.full && view.full() }[e.key];
      if (does_ && does_() !== false) { e.preventDefault(); e.stopPropagation(); }
    };
    el.addEventListener('keydown', keys);
    if (!phone()) head.addEventListener('keydown', keys);
    /* a finger to the side goes to the next one */
    if (phone() && !flat) stage.addEventListener('touchstart', e => { if (e.touches.length === 1 && !(view && view.large)) S.finger(e, (dx, dy) => { if (Math.abs(dx) > 60 && Math.abs(dx) > Math.abs(dy) * 1.5) turn(dx < 0 ? 1 : -1); }); }, { passive: true });
    const tell = (...parts) => { info.textContent = parts.filter(Boolean).join(' · '); };
    tell(when(one.entry.modified));
    const mine = view, gone = () => view !== mine;
    const wrong = text => { if (gone()) return; stage.replaceChildren(F.empty('warning', t('see.failed'), text || '', [button('arrows-clockwise', t('retry'), () => F.see(one)), ...(down ? [button('download-simple', t('download'), () => deeds.download.run())] : [])])); };
    ({ image: seePicture, video: seeVideo, audio: seeSound, pdf: seePdf, text: seeText }[kind] || seeNothing)({ one, stage, tools, tell, view: mine, gone, wrong, down, deeds });
    $('h2', head).focus({ preventScroll: true });
  };

  const small = (icon, label, run, more) => button(icon, label, run, { cls: 'tertiary', quiet: true, ...more });
  const fullOf = el => () => { if (document.fullscreenElement) document.exitFullscreen(); else if (el.requestFullscreen) el.requestFullscreen().catch(() => null); };

  /* ---------- a picture: whole, or as large as it is, dragged about ---------- */
  function seePicture({ one, stage, tools, tell, view: v, wrong }) {
    const img = h('img', { class: 'fx-photo', alt: one.entry.name, draggable: 'false' }), told = h('b', { 'aria-live': 'polite' }, t('fitted'));
    let k = 0;
    const steps = () => [0, 1, 2, 4].filter(x => !x || img.naturalWidth * x > stage.clientWidth * .6);
    const zoom = to => {
      const cx = (stage.scrollLeft + stage.clientWidth / 2) / stage.scrollWidth, cy = (stage.scrollTop + stage.clientHeight / 2) / stage.scrollHeight;
      k = to; v.large = k > 0;
      stage.classList.toggle('large', k > 0);
      img.style.width = k ? img.naturalWidth * k / devicePixelRatio + 'px' : '';
      told.textContent = k ? Math.round(k * 100) + '%' : t('fitted');
      stage.scrollLeft = cx * stage.scrollWidth - stage.clientWidth / 2; stage.scrollTop = cy * stage.scrollHeight - stage.clientHeight / 2;
    };
    v.zoom = by => { const all = steps(), at = all.indexOf(k); zoom(all[Math.max(0, Math.min(all.length - 1, at + by))]); };
    v.full = fullOf(stage);
    img.addEventListener('load', () => { stage.classList.remove('waits'); tell(`${img.naturalWidth.toLocaleString(S.DATA.lang)} × ${img.naturalHeight.toLocaleString(S.DATA.lang)}`, phone() ? size(one.entry.size) : when(one.entry.modified)); });
    img.addEventListener('error', () => wrong(t('see.picture')));
    img.addEventListener('dblclick', () => zoom(k ? 0 : 1));
    stage.classList.add('waits');
    stage.append(img);
    img.src = content(one);
    let from = null;
    stage.addEventListener('pointerdown', e => { if (k && e.pointerType === 'mouse') { from = [e.clientX, e.clientY, stage.scrollLeft, stage.scrollTop]; stage.setPointerCapture(e.pointerId); } });
    stage.addEventListener('pointermove', e => { if (from) { stage.scrollLeft = from[2] - e.clientX + from[0]; stage.scrollTop = from[3] - e.clientY + from[1]; } });
    for (const end of ['pointerup', 'pointercancel']) stage.addEventListener(end, () => { from = null; });
    tools.append(small('magnifying-glass-minus', t('smaller'), () => v.zoom(-1)), told, small('magnifying-glass-plus', t('larger'), () => v.zoom(1)));
    if (document.fullscreenEnabled && !phone()) tools.append(small('corners-out', t('full'), v.full));
  }

  /* ---------- video and sound: played as they are kept, the controls over the picture while it is touched ---------- */
  function player(media, box, v) {
    const line = h('input', { type: 'range', class: 'fx-line', min: 0, max: 1000, value: 0, step: 1, 'aria-label': t('position') }), told = h('time', {}, '0:00');
    const press = (icon, label, run) => { const b = h('button', { type: 'button', 'aria-label': label }, glyph(icon)); b.addEventListener('click', run); return b; };
    const play = press('play', t('play'), () => v.space()), sound = press('speaker-high', t('mute'), () => { media.muted = !media.muted; });
    const set = (b, icon, label) => { b.replaceChildren(glyph(icon)); b.setAttribute('aria-label', label); };
    v.space = () => { if (media.paused) media.play().catch(() => null); else media.pause(); };
    const draw = () => {
      const long = Number.isFinite(media.duration) ? media.duration : 0, at = media.currentTime;
      if (long && !line.matches(':active')) line.value = at / long * 1000;
      line.style.setProperty('--done', (long ? at / long * 100 : 0) + '%');
      const b = media.buffered; line.style.setProperty('--read', (long && b.length ? b.end(b.length - 1) / long * 100 : 0) + '%');
      const text = long ? `${clockOf(at)} / ${clockOf(long)}` : clockOf(at);
      told.textContent = text; line.setAttribute('aria-valuetext', text); line.disabled = !long;
    };
    for (const e of ['timeupdate', 'durationchange', 'progress', 'seeked']) media.addEventListener(e, draw);
    media.addEventListener('play', () => { set(play, 'pause', t('pause')); box.classList.add('on'); });
    media.addEventListener('pause', () => { set(play, 'play', t('play')); box.classList.remove('on'); });
    media.addEventListener('volumechange', () => set(sound, media.muted ? 'speaker-slash' : 'speaker-high', t(media.muted ? 'unmute' : 'mute')));
    line.addEventListener('input', () => { if (Number.isFinite(media.duration)) media.currentTime = line.value / 1000 * media.duration; });
    line.addEventListener('keydown', e => { const by = { ArrowLeft: -10, ArrowRight: 10 }[e.key]; if (by) { e.preventDefault(); e.stopPropagation(); media.currentTime = Math.max(0, media.currentTime + by); } });
    const whole = document.fullscreenEnabled && media.tagName === 'VIDEO' ? press('corners-out', t('full'), () => v.full()) : '';
    /* the controls leave while it plays and nothing moves */
    let still = 0;
    const wake = () => { box.classList.remove('idle'); clearTimeout(still); still = setTimeout(() => { if (!media.paused && !box.querySelector('.fx-hud :focus-visible')) box.classList.add('idle'); }, 2600); };
    for (const e of ['pointermove', 'pointerdown', 'focusin', 'keydown']) box.addEventListener(e, wake);
    media.addEventListener('play', wake); media.addEventListener('pause', wake);
    v.stop = () => { clearTimeout(still); media.pause(); media.removeAttribute('src'); media.load(); };
    return h('div', { class: 'fx-hud' }, line, h('div', {}, play, told, h('span', { class: 'sp' }), sound, whole));
  }
  function seeVideo({ one, stage, tell, view: v, wrong }) {
    const media = h('video', { playsinline: true, preload: 'metadata', 'aria-label': one.entry.name }), box = h('div', { class: 'fx-video' }, media);
    v.full = fullOf(box);
    box.append(player(media, box, v));
    media.addEventListener('click', () => { if (phone() && box.classList.contains('idle')) return; v.space(); });
    media.addEventListener('loadedmetadata', () => { box.style.aspectRatio = `${media.videoWidth} / ${media.videoHeight}`; tell(`${media.videoWidth} × ${media.videoHeight}`, phone() ? size(one.entry.size) : when(one.entry.modified), phone() ? '' : t('as_kept')); });
    media.addEventListener('error', () => { if (media.getAttribute('src')) wrong(t('see.video')); });
    media.src = content(one);
    stage.append(box);
    media.play().catch(() => null);
  }
  function seeSound({ one, stage, view: v, wrong }) {
    const media = h('audio', { preload: 'metadata' }), box = h('div', { class: 'fx-sound' }, h('span', { class: 'fx-disc', 'aria-hidden': 'true' }, glyph('music-notes')), h('b', {}, one.entry.name), media);
    box.append(player(media, box, v));
    media.addEventListener('error', () => { if (media.getAttribute('src')) wrong(t('see.sound')); });
    media.src = content(one);
    stage.append(box);
  }

  /* ---------- text: its lines, as far as the first half megabyte ---------- */
  async function seeText({ one, stage, tell, gone, wrong }) {
    stage.classList.add('waits');
    try {
      const r = await fetch(content(one), { credentials: 'same-origin', headers: one.entry.size > TEXT ? { range: `bytes=0-${TEXT - 1}` } : {} });
      if (!r.ok) throw new Error();
      const text = new TextDecoder().decode(await r.arrayBuffer());
      if (gone()) return;
      const lines = text.replace(/\r\n?/g, '\n').replace(/\n$/, '').split('\n'), cut = one.entry.size > TEXT;
      stage.classList.remove('waits');
      stage.append(h('div', { class: 'fx-text', tabindex: '0', role: 'document', 'aria-label': one.entry.name }, h('ol', {}, lines.map(l => h('li', {}, l || ' '))), cut ? h('p', {}, t('text_cut', { size: size(TEXT) })) : ''));
      tell(cut ? '' : count('lines', lines.length), when(one.entry.modified));
    } catch (e) { stage.classList.remove('waits'); wrong(); }
  }

  /* ---------- PDF: PDF.js, which runs in a worker of its own and is read when the first one is opened ---------- */
  let reader = null;
  const readPdf = () => reader || (reader = import('/shell/assets/pdf.min.mjs').then(lib => { lib.GlobalWorkerOptions.workerSrc = '/shell/assets/pdf.worker.min.mjs'; return lib; }).catch(e => { reader = null; throw e; }));
  async function seePdf({ one, stage, tools, tell, view: v, gone, wrong }) {
    stage.classList.add('waits');
    let doc = null, lib;
    try {
      lib = await readPdf();
      if (gone()) return;
      const task = lib.getDocument({ url: content(one), withCredentials: true, useWasm: false, wasmUrl: '/shell/assets/' });
      v.stop = () => task.destroy();
      doc = await task.promise;
    } catch (e) { stage.classList.remove('waits'); if (!gone()) wrong(t(e && e.name === 'PasswordException' ? 'see.pdf_locked' : 'see.pdf')); return; }
    if (gone()) return;
    stage.classList.remove('waits');
    const first = await doc.getPage(1), base = first.getViewport({ scale: 1 });
    if (gone()) return;
    tell(count('pages', doc.numPages), phone() ? size(one.entry.size) : when(one.entry.modified));
    const side = h('nav', { class: 'fx-pages', 'aria-label': t('pages_label') }), paper = h('div', { class: 'fx-paper', tabindex: '0', 'aria-label': one.entry.name }), told = h('b', { 'aria-live': 'polite' }), scale = h('b', {});
    stage.append(...(phone() || doc.numPages < 2 ? [paper] : [side, paper]));
    let k = Math.min(1.35, (paper.clientWidth - (phone() ? 16 : 48)) / base.width), at = 1;
    const boxes = [], thumbs = [];
    /* `box` holds its place until the page is drawn; away from sight, its drawing is let go */
    const paint = async (box, n, width, text) => {
      if (box.busy) return;
      box.busy = true;
      try {
        const page = n === 1 ? first : await doc.getPage(n), unit = page.getViewport({ scale: 1 }), port = page.getViewport({ scale: width / unit.width }), dense = Math.min(2, devicePixelRatio || 1);
        const c = h('canvas', { 'aria-hidden': 'true' });
        c.width = Math.floor(port.width * dense); c.height = Math.floor(port.height * dense);
        box.style.aspectRatio = `${unit.width} / ${unit.height}`;
        await page.render({ canvas: c, viewport: port, transform: dense === 1 ? null : [dense, 0, 0, dense, 0, 0] }).promise;
        if (gone() || box.width !== width) { box.busy = false; if (!gone()) paint(box, n, box.width, text); return; }
        const layer = text && h('div', { class: 'textLayer' });
        box.replaceChildren(c, layer || '');
        box.done = width;
        if (layer) { layer.style.setProperty('--total-scale-factor', port.scale); layer.style.setProperty('--scale-factor', port.scale); await new lib.TextLayer({ textContentSource: page.streamTextContent(), container: layer, viewport: port }).render(); }
      } catch (e) { /* a page that does not draw leaves its white sheet */ }
      box.busy = false;
    };
    const sight = new IntersectionObserver(all => { for (const { target, isIntersecting } of all) { if (isIntersecting) { if (target.done !== target.width) paint(target, target.n, target.width, target.text); } else if (target.text && !target.busy) { target.replaceChildren(); target.done = 0; } } }, { root: null, rootMargin: '500px 0px' });
    const mark = n => {
      at = n; told.textContent = t('n_of', { n, all: doc.numPages });
      thumbs.forEach((b, i) => { if (i === n - 1) { b.setAttribute('aria-current', 'page'); const { offsetTop, offsetHeight } = b; if (offsetTop < side.scrollTop || offsetTop + offsetHeight > side.scrollTop + side.clientHeight) side.scrollTop = offsetTop - 20; } else b.removeAttribute('aria-current'); });
    };
    const to = n => { const box = boxes[Math.max(1, Math.min(doc.numPages, n)) - 1]; paper.scrollTop = box.offsetTop - 8; };
    const resize = () => { const share = paper.scrollHeight ? paper.scrollTop / paper.scrollHeight : 0; for (const b of boxes) { b.width = base.width * k; b.style.width = b.width + 'px'; if (b.done) paint(b, b.n, b.width, true); } scale.textContent = Math.round(k * 100) + '%'; paper.scrollTop = share * paper.scrollHeight; };
    for (let n = 1; n <= doc.numPages; n++) {
      const box = h('div', { class: 'fx-page', role: 'region', 'aria-label': t('page_n', { n }) });
      Object.assign(box, { n, text: true });
      box.style.aspectRatio = `${base.width} / ${base.height}`;
      boxes.push(box); paper.append(box);
      if (phone() || doc.numPages < 2) continue;
      const sheet = h('span', { class: 'fx-page' }), b = h('button', { type: 'button', 'aria-label': t('page_n', { n }) }, sheet, h('span', {}, n));
      Object.assign(sheet, { n, width: 92 });
      sheet.style.aspectRatio = box.style.aspectRatio;
      b.addEventListener('click', () => to(n));
      thumbs.push(b); side.append(b); sight.observe(sheet);
    }
    resize();
    boxes.forEach(b => sight.observe(b));
    paper.addEventListener('scroll', () => { const middle = paper.scrollTop + paper.clientHeight / 3, n = boxes.findIndex(b => b.offsetTop + b.offsetHeight > middle) + 1; if (n && n !== at) mark(n); }, { passive: true });
    const destroy = v.stop;
    v.stop = () => { sight.disconnect(); destroy(); };
    v.zoom = by => { k = Math.max(.4, Math.min(4, k * (by > 0 ? 1.2 : 1 / 1.2))); resize(); };
    mark(1);
    tools.append(small('caret-right', t('previous_page'), () => to(at - 1), { class: 'glass-btn glass-btn--tertiary glass-btn--sm glass-btn--icon up' }), told, small('caret-down', t('next_page'), () => to(at + 1)), h('i', { class: 'fx-sep' }), small('magnifying-glass-minus', t('smaller'), () => v.zoom(-1)), scale, small('magnifying-glass-plus', t('larger'), () => v.zoom(1)));
    if (!phone()) paper.focus({ preventScroll: true });
  }

  function seeNothing({ one, stage, down, deeds }) {
    const big = mini(one, true);
    stage.append(F.empty(big, t('see.none'), t('see.none_text'), down ? [button('download-simple', t('download'), () => deeds.download.run(), { cls: 'primary' })] : []));
  }
})();
