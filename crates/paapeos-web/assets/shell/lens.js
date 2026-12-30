/* The lens of the glass: at the edges of a piece the picture behind it bends, as through a thick pane, and its middle
   stays matt. The curve is that of lens/ (its LICENSE says whose), worked out once and kept as eight pictures: a filter
   puts them in place, stretched to the piece, so nothing is drawn while the page runs. Only a browser that applies an
   SVG filter to what is behind an element has it; any other, a phone and a weak device keep the blur of glass.css, and
   whoever asks for no blur has a plain tint. */
'use strict';
(() => {
  const S = window.paapeosShell;
  if (!S || !S.h) return;
  const { $, $$ } = S;
  const os = $('#os'), KEPT = 'paapeos.shell.solid', ns = 'http://www.w3.org/2000/svg';
  const own = () => { try { return localStorage.getItem(KEPT); } catch { return null; } };
  /* a television, and a device with little memory or few cores */
  const weak = navigator.deviceMemory <= 2 || navigator.hardwareConcurrency <= 2 || /Tizen|Web0S|webOS|SmartTV|AFT[A-Z]/.test(navigator.userAgent);
  const bends = /Chrome\//.test(navigator.userAgent) && CSS.supports('backdrop-filter', 'blur(1px)');
  const solid = () => (own() == null ? weak : own() === '1');

  const make = (tag, attrs, ...kids) => { const el = document.createElementNS(ns, tag); for (const [k, v] of Object.entries(attrs)) el.setAttribute(k, v); el.append(...kids); return el; };
  const defs = make('defs', {}), PIECES = ['corner-tl', 'corner-tr', 'corner-bl', 'corner-br', 'edge-t', 'edge-b', 'edge-l', 'edge-r'];
  const at = piece => `/shell/assets/lens-${piece}.png`;
  os.append(make('svg', { width: 0, height: 0, 'aria-hidden': 'true', class: 'vh' }, defs));
  /* a filter with half a picture in it bends the wrong way for good: they are read first */
  let read = null;
  const pieces = () => read || (read = Promise.all(PIECES.map(piece => { const img = new Image(); img.src = at(piece); return img.decode(); })));

  const made = new Map();
  let count = 0;
  /* the filter of a piece `w` by `h` with corners of `r`: a matt middle, and over it the bent edge, hardly blurred */
  function filter(w, h, r, o) {
    const key = [w, h, r, ...Object.values(o)].join(' ');
    if (made.has(key)) return made.get(key);
    const id = 'lens-' + (++count), all = { x: 0, y: 0, width: w, height: h };
    const part = (piece, x, y, width, height) => width > 0 && height > 0 && make('feImage', { href: at(piece), x, y, width, height, preserveAspectRatio: 'none', result: piece });
    const parts = [part('corner-tl', 0, 0, r, r), part('corner-tr', w - r, 0, r, r), part('corner-bl', 0, h - r, r, r), part('corner-br', w - r, h - r, r, r),
      part('edge-t', r, 0, w - 2 * r, r), part('edge-b', r, h - r, w - 2 * r, r), part('edge-l', 0, r, r, h - 2 * r), part('edge-r', w - r, r, r, h - 2 * r)].filter(Boolean);
    const node = input => make('feMergeNode', { in: input });
    const line = (input, result, slope, intercept) => make('feComponentTransfer', { in: input, result }, ...['R', 'G', 'B'].map(c => make('feFunc' + c, { type: 'linear', slope, intercept })));
    defs.append(make('filter', { id, ...all, filterUnits: 'userSpaceOnUse', 'color-interpolation-filters': 'sRGB' },
      make('feFlood', { 'flood-color': 'rgb(128,0,128)', result: 'flat' }), ...parts,
      make('feMerge', { result: 'map' }, node('flat'), ...parts.map(p => node(p.getAttribute('result')))),
      /* how much of the sharp edge shows, from its middle channel */
      make('feColorMatrix', { in: 'map', type: 'matrix', values: '0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  0 1 0 0 0', result: 'band' }),
      make('feGaussianBlur', { in: 'SourceGraphic', stdDeviation: o.blur, edgeMode: 'duplicate', result: 'soft' }),
      /* the blur leaves the border half clear: whole again */
      make('feComponentTransfer', { in: 'soft', result: 'matt' }, make('feFuncA', { type: 'discrete', tableValues: '1 1' })),
      make('feDisplacementMap', { in: 'SourceGraphic', in2: 'map', scale: -2 * o.bend, xChannelSelector: 'R', yChannelSelector: 'B', result: 'bent' }),
      make('feGaussianBlur', { in: 'bent', stdDeviation: .7, result: 'thin' }), line('thin', 'lit', 1.25, .03),
      make('feComposite', { in: 'lit', in2: 'band', operator: 'in', result: 'edge' }),
      make('feMerge', { result: 'whole' }, node('matt'), node('edge')),
      make('feColorMatrix', { in: 'whole', type: 'saturate', values: o.saturate, result: 'strong' }),
      /* the curve of the glass, as the core computed it: the contrast about the middle, then the brightness */
      line('strong', 'seen', o.contrast * o.brightness, (.5 - o.contrast / 2) * o.brightness)));
    made.set(key, id);
    return id;
  }
  const wear = (el, value) => { el.style.setProperty('-webkit-backdrop-filter', value); el.style.setProperty('backdrop-filter', value); };
  const bare = el => { delete el.dataset.lens; el.style.removeProperty('-webkit-backdrop-filter'); el.style.removeProperty('backdrop-filter'); };
  /* how far each depth bends */
  const bendOf = host => (host.matches('.win,.lay') ? 26 : host.matches('.wdg') ? 20 : 14);
  function dress(el) {
    const host = el.parentElement;
    if (!host || os.dataset.glass !== 'lens' || host.classList.contains('moves')) { bare(el); return; }
    const w = el.offsetWidth, h = el.offsetHeight;
    if (!w || !h) { bare(el); return; }
    const css = getComputedStyle(el), corner = css.borderTopLeftRadius;
    const r = Math.round(Math.min(corner.endsWith('%') ? w * parseFloat(corner) / 100 : parseFloat(corner) || 0, w / 2, h / 2));
    if (r < 4) { bare(el); return; }
    const seen = Object.fromEntries([...css.getPropertyValue('--seen').matchAll(/(\w+)\(([\d.]+)\)/g)].map(m => [m[1], +m[2]]));
    const blur = /blur\(([\d.]+)px\)/.exec(css.backdropFilter);
    if (!el.dataset.lens) el.dataset.blur = blur ? blur[1] : 24;
    const id = filter(w, h, r, { blur: +el.dataset.blur, bend: Math.min(bendOf(host), r), saturate: seen.saturate || 1, contrast: seen.contrast || 1, brightness: seen.brightness || 1 });
    if (el.dataset.lens === id) return;
    el.dataset.lens = id;
    pieces().then(() => requestAnimationFrame(() => { if (el.dataset.lens === id) wear(el, `url(#${id})`); }), () => { });
  }
  /* those no piece wears any more */
  function clean() {
    if (made.size < 40) return;
    const worn = new Set($$('.gl[data-lens]').map(el => el.dataset.lens));
    for (const [key, id] of made) if (!worn.has(id)) { made.delete(key); defs.querySelector('#' + id).remove(); }
  }
  const sized = new ResizeObserver(all => { all.forEach(one => dress(one.target)); clean(); });
  const known = new WeakSet();
  const found = root => $$('.gl', root).forEach(el => { if (!known.has(el)) { known.add(el); sized.observe(el); } });

  /* which of the three this device has now */
  function choose() {
    os.dataset.glass = solid() ? 'solid' : bends && !S.phone() && !S.calm() ? 'lens' : 'blur';
    $$('.gl', os).forEach(dress);
  }
  S.solid = solid;
  S.setSolid = on => { try { localStorage.setItem(KEPT, on ? '1' : '0'); } catch { /* for this page only */ } os.dataset.glass = on ? 'solid' : 'blur'; choose(); };
  S.dressed = () => { found(os); $$('.gl[data-lens]', os).forEach(bare); choose(); };
  new MutationObserver(() => found(os)).observe($('#layers'), { childList: true });
  new MutationObserver(() => found(os)).observe($('#wins'), { childList: true });
  matchMedia('(max-width: 720px)').addEventListener('change', () => setTimeout(choose, 0));
  /* a window that glided to its place is dressed again there */
  $('#wins').addEventListener('transitionend', e => { if (e.target.classList.contains('win')) { e.target.classList.remove('moves'); dress(e.target.querySelector(':scope>.gl')); } });
  S.dressed();

  /* the shine follows the pointer, on the piece under it */
  let frame = 0;
  os.addEventListener('pointermove', e => {
    if (frame || e.pointerType !== 'mouse' || os.dataset.glass === 'solid' || S.calm()) return;
    frame = requestAnimationFrame(() => {
      frame = 0;
      const host = e.target.closest && e.target.closest('.v'), el = host && host.querySelector(':scope>.gl');
      if (!el || host.classList.contains('win')) return;
      const box = host.getBoundingClientRect();
      el.style.setProperty('--mx', e.clientX - box.left + 'px'); el.style.setProperty('--my', e.clientY - box.top + 'px');
    });
  }, { passive: true });
})();
