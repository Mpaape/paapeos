/* A module whose figure is of one number, `motion.n`, with three parts that each lead to a screen of its own: what
   `shell_browser.rs` reads twice, opens and goes back from. All else is asked of the server. */
(() => {
  /* The clock of the page goes on by 50 ms a frame at the most. On a busy machine the frame after next comes when a
     movement of half a second is over: what is looked at here is the movement, not how late the frames are. */
  const clock = performance.now.bind(performance), paint = window.requestAnimationFrame.bind(window);
  let frame = 0, last = clock(), lost = 0;
  const tick = now => { if (now !== frame) { frame = now; lost += Math.max(0, now - lost - last - 50); last = Math.max(last, now - lost); } return last; };
  Object.defineProperty(performance, 'now', { configurable: true, value: () => Math.min(clock() - lost, last + 50) });
  window.requestAnimationFrame = step => paint(now => step(tick(now)));
  (function always(now) { if (now) tick(now); paint(always); })();
  const ask = window.fetch, names = ['alfa', 'beta', 'gama'], json = body => Promise.resolve(new Response(JSON.stringify(body)));
  const to = name => ({ kind: 'network_filter', source: name });
  const screen = (title, n) => ({ module: 'media', title, blocks: [
    { type: 'figure', summary: `${title}: ${n}%`, figure: { kind: 'day', now: 1, spans: [] } },
    { type: 'hero', eyebrow: '', headline: `${title} em ${n}%`, health: 'up', facts: [{ value: `${n}%`, label: '' }] },
    { type: 'table', title: 'Máquinas', note: null, columns: [{ label: 'Máquina', numeric: false }], rows: names.map(n => [{ type: 'text', text: n }]) }] });
  const part = (name, i) => `<circle role="button" tabindex="${i ? -1 : 0}" aria-label="${name}" data-target='${JSON.stringify(to(name))}' data-ox="${25 + 25 * i}" data-oy="50" cx="${97.5 + 97.5 * i}" cy="238" r="40"/>`;
  const drawing = () => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 390 476"><defs><clipPath id="k1"><path d="M55 94h280v280h-280z"/></clipPath></defs><g class="desenho" aria-hidden="true"><circle cx="195" cy="238" r="${motion.n}" fill="#ff3d63" clip-path="url(#k1)"/><path class="arco" d="M195 98A140 140 0 ${motion.n > 100 ? 1 : 0} 1 ${motion.n} 378" fill="none" stroke="#27e3ff" stroke-width="3"/><path class="flui" d="M20 440H370" stroke="#27e3ff" stroke-width="3" stroke-dasharray="10 16"/><text x="195" y="60" fill="#f0f4ff">${motion.n}</text>${motion.more ? '<circle cx="195" cy="238" r="9" fill="#08070f"/>' : ''}</g><g class="alvos">${names.map(part).join('')}</g></svg>`;
  window.motion = { n: 40, asked: 0, more: false, passes: [], running: 0, log: [], frames: 0 };
  const say = what => motion.log.push(`${Math.round(clock())} f${motion.frames} ${what}`);
  paint(function count() { motion.frames++; paint(count); });
  for (const phase of [true, false]) document.addEventListener('keydown', e => say(`${phase ? 'down' : 'up'} ${e.key} in ${(document.activeElement || {}).tagName} "${((document.activeElement || {}).textContent || '').slice(0, 12)}" held ${!!document.querySelector('#wins>*')?.contains(document.activeElement)} stopped ${e.defaultPrevented}`), phase);
  document.addEventListener('focusin', e => say(`focus ${e.target.tagName} "${(e.target.textContent || '').slice(0, 12)}"`));
  /* how each screen came: the kind of its passage, and what the thing touched became */
  const start = document.startViewTransition.bind(document);
  document.startViewTransition = change => {
    motion.running++;
    const nth = ++motion.nth || (motion.nth = 1); say(`passage ${nth} asked`);
    const passage = start(async () => { say(`passage ${nth} captured`); await change(); say(`passage ${nth} changed: ${document.querySelector('#wins .fr .cab')?.textContent}`); }), over = () => { motion.running--; say(`passage ${nth} over`); };
    passage.finished.then(over, over);
    passage.ready.then(() => motion.passes.push([document.documentElement.dataset.vt, (document.querySelector('.vt') || { classList: ['none'] }).classList[0]]), () => { });
    return passage;
  };
  window.fetch = (path, how) => {
    if (path === '/api/v1/ui/media') return json(screen('Máquinas', motion.n));
    if (path === '/api/v1/ui/open') { const { source } = JSON.parse(how.body); return names.includes(source) ? json(screen(source, 50)) : ask(path, how); }
    if (String(path).startsWith('/shell/figure?')) { motion.asked = performance.now(); return Promise.resolve(new Response(drawing())); }
    return ask(path, how);
  };
  /* the screen that is shown is read again, as when somebody comes back to the page */
  motion.read = n => { motion.n = n; const [win] = paapeosShell.window.W.values(); win.views[win.views.length - 1].at = 0; motion.asked = 0; document.dispatchEvent(new Event('visibilitychange')); };
  motion.r = () => Number(document.querySelector('.fr .desenho circle').getAttribute('r'));
  /* what the drawing holds so many milliseconds after the first frame with the words of its reading: what that
     frame draws, so it is read once every script of the frame has run. A frame that came late would else be read
     before the drawing took its step in it. */
  motion.after = times => new Promise(done => {
    const seen = [];
    let from = 0;
    const look = now => {
      const words = document.querySelector('.fr .desenho text').textContent;
      if (!from && motion.asked && words === String(motion.n)) from = now;
      if (from && now - from >= times[seen.length]) setTimeout(read); else requestAnimationFrame(look);
    };
    const read = () => {
      seen.push([motion.r(), document.querySelector('.fr .desenho text').textContent, document.querySelector('.fr .val').textContent, document.querySelector('.fr .arco').getAttribute('d')]);
      if (seen.length < times.length) requestAnimationFrame(look); else done(seen);
    };
    requestAnimationFrame(look);
  });
})()
