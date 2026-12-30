/* What takes its time (ADR 93): files on their way to the server, a part at a time and two files at once, and the
   copies the server makes. One panel says how far each is, and stops it. An upload goes on after the connection fell,
   from where the server says it got to, also when the same file is chosen again another day. */
'use strict';
(() => {
  const S = window.paapeosShell, F = S && S.files;
  if (!F || F.send) return;
  const { h, $, phone } = S;
  const { t, count, size, glyph, button, can, nameOf, parentOf, joined, address, ask, shown } = F;
  const P = F.parts;
  const jobs = [];
  /* small parts tell more often how far it is, and lose less when the connection falls */
  const PART = 8 * 1024 * 1024, TWO = 2, TRIES = 6;
  let folded = false, last = 0;

  /* ---------- one part ---------- */
  function put(job, blob, offset) {
    return new Promise((yes, no) => {
      const x = job.request = new XMLHttpRequest();
      x.open('PUT', address(job.to.source, 'uploads/' + encodeURIComponent(job.id), { offset }));
      x.responseType = 'json';
      if (S.csrf) x.setRequestHeader('x-csrf-token', S.csrf);
      x.upload.addEventListener('progress', e => { job.sent = offset + e.loaded; pace(job); });
      x.addEventListener('load', () => (x.status === 200 ? yes(x.response) : no(Object.assign(new Error((x.response && F.why(x.response)) || S.T.failed), { status: x.status }))));
      x.addEventListener('error', () => no(Object.assign(new Error(S.T.failed), { status: 0 })));
      x.addEventListener('abort', () => no(Object.assign(new Error(''), { stopped: true })));
      x.send(blob);
    });
  }
  function pace(job) {
    const now = performance.now();
    job.marks = [...(job.marks || []), [now, job.sent]].filter(([at]) => now - at < 6000);
    const [at, sent] = job.marks[0];
    job.rate = now - at > 800 ? (job.sent - sent) / (now - at) * 1000 : job.rate;
    if (now - last > 200) { last = now; draw(); }
  }

  /* ---------- one file ---------- */
  async function open(job, how) {
    const args = { source: job.to.source, path: job.path, size: job.file.size, modified: new Date(job.file.lastModified).toISOString(), ...(how ? { if_exists: how } : {}) };
    try { return await F.act('files_upload_open', args); }
    catch (e) {
      if (!e.taken || how) throw e;
      const rule = job.batch.rule !== undefined ? { said: job.batch.rule } : await inTurn(() => job.batch.rule !== undefined ? { said: job.batch.rule } : F.taken(nameOf(job.path), jobs.some(j => j.batch === job.batch && j.state === 'waiting'), can(job.to.source, 'trash')));
      if (rule.all) job.batch.rule = rule.said;
      if (!rule.said) return null;
      job.how = rule.said;
      return open(job, rule.said);
    }
  }
  /* two questions never stand one over the other */
  let asking = Promise.resolve();
  const inTurn = go => (asking = asking.then(go, go));
  async function run(job) {
    job.state = 'sending'; job.sent = 0; job.rate = 0; job.marks = []; draw();
    /* the same file, and not another of its name */
    const kept = job.batch.kept.find(u => u.path === job.path && u.size === job.file.size && u.modified && Date.parse(u.modified) === Math.floor(job.file.lastModified / 1000) * 1000);
    const up = kept || await open(job);
    if (!up) { job.state = 'skipped'; return undefined; }
    job.id = up.id;
    let at = up.received, tries = 0;
    while (at < job.file.size) {
      if (job.state === 'stopped') return undefined;
      try {
        const r = await put(job, job.file.slice(at, Math.min(job.file.size, at + Math.min(PART, up.part_max))), at);
        at = r.received; tries = 0;
      } catch (e) {
        if (e.stopped || job.state === 'stopped') return undefined;
        /* the one that waited is not there any more: it goes from the beginning */
        if (kept && e.status === 404) { job.batch.kept = job.batch.kept.filter(u => u !== kept); return run(job); }
        /* refused for good: no room, no right, no such upload */
        if (![0, 408, 409, 429, 500, 502, 503, 504].includes(e.status) || ++tries > TRIES) throw e;
        job.waits = true; draw();
        await new Promise(go => setTimeout(go, Math.min(15000, 700 * 2 ** tries)));
        const now = await ask('GET', address(job.to.source, 'uploads/' + encodeURIComponent(job.id), {}));
        job.waits = false;
        if (now.ok) at = now.body.received;
      }
    }
    job.sent = job.file.size; job.state = 'ending'; draw();
    const args = { source: job.to.source, upload: job.id };
    const end = how => F.act('files_upload_finish', { ...args, ...(how ? { if_exists: how } : {}) });
    try { await end(job.how); }
    catch (e) {
      /* the name was taken while it was on its way */
      if (!e.taken) throw e;
      const { said } = await inTurn(() => F.taken(nameOf(job.path), false, can(job.to.source, 'trash')));
      if (!said) { await F.act('files_upload_cancel', args); job.state = 'skipped'; return undefined; }
      await end(said);
    }
    job.state = 'done';
    return undefined;
  }
  let running = 0;
  function next() {
    while (running < TWO) {
      const job = jobs.find(j => j.state === 'waiting');
      if (!job) break;
      running++;
      run(job).catch(e => { if (job.state !== 'stopped') { job.state = 'failed'; job.why = e.message; } }).finally(() => {
        running--; draw(); next();
        if (!jobs.some(live)) ended();
      });
    }
  }
  const live = j => ['waiting', 'sending', 'ending', 'going'].includes(j.state);
  function ended() {
    const mine = jobs.filter(j => j.file && !j.told), done = mine.filter(j => j.state === 'done').length, failed = mine.filter(j => j.state === 'failed').length;
    mine.forEach(j => { j.told = true; });
    if (!mine.length) return;
    F.refresh();
    if (done && !failed) { F.tell(count('sent', done), 'check-circle'); setTimeout(() => { if (!jobs.some(live)) { clear(); } }, 6000); }
    draw();
  }
  const clear = () => { for (let i = jobs.length - 1; i >= 0; i--) if (!live(jobs[i])) jobs.splice(i, 1); draw(); };

  const waitingIn = async source => { const r = await ask('GET', address(source, 'uploads', {})); return (r.ok && r.body.uploads) || []; };
  /* `list`: [{file, path}], the path from the folder `to`; `folders`: those to make first */
  F.send = async (list, to, folders = []) => {
    if (!to || !can(to.source, 'upload')) return;
    /* what has a folder that may not be made cannot go */
    const makes = can(to.source, 'new_folder'), mine = makes ? list : list.filter(one => !parentOf(one.path));
    if (mine.length < list.length) F.tell(t('no_folders'), 'warning');
    if (makes) for (const path of folders) { try { await F.act('files_new_folder', { source: to.source, path: joined(to.path, path) }); } catch (e) { if (!e.taken) { F.tell(e.message, 'warning'); return; } } }
    if (!mine.length) { F.refresh(); return; }
    const batch = { kept: await waitingIn(to.source) };
    folded = false;
    for (const { file, path } of mine) jobs.push({ file, to, path: joined(to.path, path), batch, state: 'waiting', sent: 0 });
    draw(); next();
  };
  /* the part that was cut may still be on its way to the disk: the server says so, and is asked again */
  async function drop(job) {
    for (let tries = 0; tries < 8; tries++) {
      try { await F.act('files_upload_cancel', { source: job.to.source, upload: job.id }); return; }
      catch (e) { if (!e.moved) return; }
      await new Promise(go => setTimeout(go, 600));
    }
  }
  function stop(job) {
    const had = job.state;
    job.state = 'stopped'; job.told = true;
    if (job.request) job.request.abort();
    if (job.op) F.act('files_copy_stop', { operation: job.op }).catch(e => F.tell(e.message, 'warning'));
    else if (job.id && had !== 'done') drop(job);
    draw(); next();
  }
  async function retry(job) { job.batch = { ...job.batch, kept: await waitingIn(job.to.source) }; job.state = 'waiting'; job.told = false; draw(); next(); }

  /* ---------- what the server does by itself: a copy, a move to another folder, erasing ---------- */
  /* it is told once it takes more than a moment */
  F.follow = (icon, text) => {
    const job = { icon, text, state: 'going', far: 0, hidden: true };
    const show = setTimeout(() => { job.hidden = false; draw(); }, 900);
    jobs.push(job);
    return {
      at: (i, n, one) => { job.far = i / n; job.now = one.entry.name; draw(); },
      op: (op, i, n) => { const r = op.result || {}, part = r.bytes ? r.bytes_done / r.bytes : r.files ? r.files_done / r.files : 0; job.op = op.id; job.far = (i + part) / n; job.said = r.bytes ? t('of', { done: size(r.bytes_done), all: size(r.bytes) }) : ''; draw(); },
      busy: () => { job.far = null; draw(); },
      end: () => { clearTimeout(show); jobs.splice(jobs.indexOf(job), 1); draw(); },
    };
  };

  /* ---------- the panel ---------- */
  const meter = (share, name) => {
    const fill = h('div', { class: 'glass-progress__fill' });
    if (share != null) fill.style.width = Math.round(share * 1000) / 10 + '%';
    return h('div', { class: 'glass-progress glass-progress--sm' + (share == null ? ' glass-progress--indeterminate' : ''), role: 'progressbar', 'aria-label': name, 'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-valuenow': share == null ? null : Math.round(share * 100) }, h('div', { class: 'glass-progress__track' }, fill));
  };
  const left = seconds => seconds < 60 ? t('left_seconds') : count('left_minutes', Math.round(seconds / 60));
  function lineOf(job) {
    const name = job.file ? nameOf(job.path) : job.text, x = (label, run, icon = 'x') => { const b = h('button', { type: 'button', class: 'fx-x', 'aria-label': `${label}: ${name}`, title: label }, glyph(icon)); b.addEventListener('click', run); return b; };
    const goes = job.state === 'sending' || job.state === 'going' || job.state === 'ending';
    const said = job.file ? { waiting: t('in_line'), sending: job.waits ? t('waits') : [t('of', { done: size(job.sent), all: size(job.file.size) }), job.rate ? t('rate', { rate: size(job.rate) }) : ''].filter(Boolean).join(' · '), ending: t('ending'), done: t('done_size', { size: size(job.file.size) }), failed: job.why, stopped: t('stopped'), skipped: t('skipped') }[job.state] : job.said || job.now || '';
    return h('li', { class: job.state }, h('i', { class: 'fx-gl', 'aria-hidden': 'true' }, glyph(job.file ? { image: 'file-image', video: 'file-video', audio: 'file-audio' }[job.file.type.split('/')[0]] || 'file' : job.icon)),
      h('span', {}, h('b', {}, name), goes ? meter(job.file ? (job.file.size ? job.sent / job.file.size : 1) : job.far, name) : '', h('em', {}, said)),
      job.state === 'done' ? h('i', { class: 'fx-ok', 'aria-hidden': 'true' }, glyph('check-circle')) : job.state === 'failed' && job.file ? x(t('retry'), () => retry(job), 'arrows-clockwise') : (job.file && live(job)) || job.op ? x(t('stop'), () => stop(job)) : '');
  }
  function far() {
    const mine = jobs.filter(j => j.file && !['stopped', 'skipped'].includes(j.state)), all = mine.reduce((n, j) => n + j.file.size, 0), sent = mine.reduce((n, j) => n + (j.state === 'done' ? j.file.size : j.sent || 0), 0);
    const others = jobs.filter(j => !j.file && !j.hidden), rate = mine.filter(j => j.state === 'sending').reduce((n, j) => n + (j.rate || 0), 0);
    return { mine, all, sent, done: mine.filter(j => j.state === 'done').length, others, share: mine.length ? (all ? sent / all : 1) : others.length ? others[0].far : 1, rate };
  }
  const heading = f => f.mine.some(live) ? count('sending', f.mine.length) : f.others.length ? f.others[0].text : f.mine.some(j => j.state === 'failed') ? t('not_all_sent') : count('sent', f.done);
  function draw() {
    if (!shown() || !P.mid) return;
    const f = far(), seen = f.mine.length + f.others.length > 0, kept = $('.fx-jobs ul', P.mid), top = kept ? kept.scrollTop : 0;
    const box = $('.fx-jobs', P.mid) || h('section', { class: 'fx-jobs', 'aria-label': t('going_on') });
    if (!seen) { box.remove(); return; }
    /* what has the focus keeps it over a new drawing */
    const focus = box.contains(document.activeElement) && document.activeElement.getAttribute('aria-label');
    const said = [f.mine.length > 1 ? t('of', { done: f.done, all: f.mine.length }) : '', f.rate && f.mine.some(live) ? left((f.all - f.sent) / f.rate) : ''].filter(Boolean).join(' · ');
    const small = phone() ? folded !== 'open' : folded;
    box.classList.toggle('folded', !!small);
    const fold = button(small ? 'caret-right' : 'caret-down', t(small ? 'show_more' : 'show_less'), () => { folded = phone() ? (small ? 'open' : false) : !folded; draw(); }, { cls: 'tertiary', quiet: true, 'aria-expanded': String(!small) });
    const out = jobs.some(live) ? button('x', t('stop_all'), () => jobs.filter(live).forEach(stop), { cls: 'tertiary', quiet: true }) : button('x', S.T.close, clear, { cls: 'tertiary', quiet: true });
    const ring = h('i', { class: 'fx-ring', 'aria-hidden': 'true' });
    ring.style.setProperty('--p', Math.round((f.share || 0) * 100));
    box.replaceChildren(h('header', {}, small ? ring : '', h('div', {}, h('b', {}, heading(f)), said ? h('em', {}, said) : ''), fold, out),
      small ? '' : meter(f.share, heading(f)), small ? '' : h('ul', {}, jobs.filter(j => !j.hidden).map(lineOf)));
    if (!box.isConnected) P.mid.append(box);
    const list = $('ul', box);
    if (list) list.scrollTop = top;
    if (focus) { const same = [...box.querySelectorAll('button')].find(b => b.getAttribute('aria-label') === focus); if (same) same.focus({ preventScroll: true }); }
  }
  F.drawJobs = draw;
  addEventListener('beforeunload', e => { if (jobs.some(j => j.file && live(j))) e.preventDefault(); });
})();
