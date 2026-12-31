/* What changes the files (ADR 93): making a folder, renaming in place, moving and copying, the trash and the way
   back from it, sending. Each is an action of the server's catalog; this asks for it, says how far it is and what came
   of it, and offers the way back while there is one. What the person may not do in a folder is not among what is drawn. */
'use strict';
(() => {
  const S = window.paapeosShell, F = S && S.files;
  if (!F || F.act) return;
  const { h, $, $$, phone } = S;
  const { t, count, size, glyph, button, root, can, idOf, parentOf, nameOf, joined, address, ask, shown, chosen, choose, menu, sheet, titleOf } = F;
  const P = F.parts;
  const here = () => F.place.kind === 'folder' ? { source: F.place.source, path: F.place.path } : null;

  /* ---------- asking the server ---------- */
  /* why it was refused, in the language of the page when it is one of what is known, else in the server's words */
  const WHY = { exists: 'taken', not_found: 'gone', full: 'full', too_many: 'too_many', read_only: 'read_only', storage_read_only: 'storage', 'options.writers': 'read_only', if_exists: 'taken', room: 'full', write_access: 'storage' };
  F.why = (b, id) => {
    const known = WHY[b.needs] || WHY[b.kind] || (b.kind === 'invalid' && /rename|new_folder|upload_open/.test(id || '') ? 'name' : null);
    return known ? t('why.' + known) : b.message || b.error;
  };
  /* An action: its result, once it ended; `tell` is given the operation while it goes on. What went wrong is thrown as the
     server's sentence, with `taken` when it is that the name is. */
  F.act = async (id, args, tell) => {
    const r = await ask('POST', '/api/v1/actions/' + id, { arguments: args });
    const wrong = (message, kind, needs) => Object.assign(new Error(message), { taken: kind === 'conflict' && needs === 'if_exists', moved: kind === 'state', status: r.status, needs });
    if (!r.body || !r.body.operation) { const b = r.body || {}; throw wrong(F.why(b, id) || S.wrong(r, t('home')), b.kind, b.needs); }
    let op = r.body.operation;
    for (let wait = 400; op.state === 'running' || op.state === 'requested'; wait = Math.min(1500, wait + 200)) {
      if (tell) tell(op);
      await new Promise(go => setTimeout(go, wait));
      const next = await ask('GET', '/api/v1/operations/' + encodeURIComponent(op.id));
      if (next.ok) op = next.body; else if (next.status === 404) throw wrong(t('lost_sight'));
    }
    if (op.state !== 'succeeded') { const { kind, needs } = op.result || {}; throw wrong(F.why({ kind, needs, message: op.detail }, id) || S.T.failed, kind, needs); }
    return op.result || {};
  };

  /* ---------- the note of what was done, with the way back ---------- */
  let noteAt = 0;
  /* `undo` is given what tells how far it is */
  function tell(text, icon = 'check-circle', undo) {
    if (!shown()) { S.toast(text); return; }
    $$('.fx-toast', P.mid).forEach(x => x.remove());
    clearTimeout(noteAt);
    const x = h('button', { type: 'button', class: 'glass-toast__close', 'aria-label': S.T.close }, glyph('x')), el = h('div', { class: 'glass-toast is-visible fx-toast', role: 'status' }, h('span', { class: 'glass-toast__icon' }, glyph(icon)), h('span', { class: 'glass-toast__text' }, text));
    if (undo) {
      const b = h('button', { type: 'button', class: 'glass-toast__action' }, S.T.undo);
      b.addEventListener('click', async () => { el.remove(); const job = follow('arrow-counter-clockwise', S.T.undo); try { await undo(job); tell(t('undone'), 'arrow-counter-clockwise'); } catch (e) { tell(e.message, 'warning'); } job.end(); F.refresh(); });
      el.append(b);
      F.undo = () => { if (el.isConnected) { b.click(); return true; } return false; };
    } else F.undo = null;
    x.addEventListener('click', () => el.remove());
    el.append(x);
    P.mid.append(el);
    /* it stays while it is looked at */
    const away = () => { noteAt = setTimeout(() => { if (el.matches(':hover,:focus-within')) away(); else el.remove(); }, undo ? 9000 : 4500); };
    away();
  }
  F.tell = tell;

  /* a name that is taken is a question: what to do, for this one or for all of them. Null: nothing is done with it. */
  function taken(name, more, replaces) {
    return new Promise(done => {
      let said = null, all = false;
      const box = h('input', { type: 'checkbox', class: 'glass-checkbox__input' });
      const say = what => () => { said = what; all = box.checked; S.closeLayer(); };
      const acts = [button(null, t('skip'), say(null), { cls: 'tertiary' }), h('span', { class: 'sp' }), ...(replaces ? [button(null, t('replace'), say('replace'), { cls: 'secondary' })] : []), button(null, t('keep_both'), say('keep_both'), { cls: 'primary' })];
      const box_ = more ? h('label', { class: 'glass-checkbox fx-rest' }, box, h('span', { class: 'glass-checkbox__box' }, S.lineIcon('M20 6 9 17l-5-5')), h('span', { class: 'glass-checkbox__label' }, t('same_for_all'))) : '';
      sheet(t('taken.title'), [h('p', { class: 'fx-say' }, t(replaces ? 'taken.text' : 'taken.text_keep', { name })), box_], document.activeElement, { cls: 'ask', acts, gone: () => done({ said, all }) });
      acts[acts.length - 1].focus();
    });
  }
  /* runs `one` for each of `list`, asking about the names that are taken; the sentence of the first that failed is kept.
     `job` tells how far it is, and may end it before the last. */
  async function each(list, one, replaces, job) {
    const out = [];
    let failed = null, rule;
    for (let i = 0; i < list.length; i++) {
      let how = rule;
      if (job && job.over()) { failed = failed || new Error(t('stopped')); break; }
      if (job) job.at(i, list.length, list[i]);
      for (; ;) {
        try { out.push(await one(list[i], how === undefined ? undefined : how, i)); }
        catch (e) {
          if (e.taken && how === undefined) {
            const { said, all } = await taken(nameOf(list[i].entry.path), list.length - i > 1, replaces);
            if (all) rule = said;
            if (said) { how = said; continue; }
          } else if (!(e.taken && how === null)) failed = failed || (job && job.over() ? new Error(t('stopped')) : e);
        }
        break;
      }
    }
    return { out, failed };
  }
  /* the way back of many things: one that cannot go back does not keep the others from it */
  const backAll = async (list, one, job) => { const { failed } = await each(list, one, true, job); if (failed) throw failed; };
  const args = (one, how, more) => ({ source: one.service, path: one.entry.path, ...more, ...(how ? { if_exists: how } : {}) });

  /* ---------- moving and copying ---------- */
  /* why a thing may not go to a folder, or null: it is there, it is inside it, or the person may not */
  const mayGo = (list, to, copy) => list.every(one => {
    const same = one.service === to.source, inside = same && one.entry.kind === 'folder' && (to.path === one.entry.path || to.path.startsWith(one.entry.path + '/'));
    if (inside) return false;
    if (copy) return can(to.source, 'copy');
    return same ? can(one.service, 'move') && parentOf(one.entry.path) !== to.path : can(one.service, 'move', 'trash') && can(to.source, 'copy');
  });
  const anywhere = (list, copy) => F.roots.some(r => copy ? can(r.service, 'copy') : list.every(one => r.service === one.service ? can(one.service, 'move') : can(one.service, 'move', 'trash') && can(r.service, 'copy')));
  async function carry(list, to, copy) {
    if (!list.length || !mayGo(list, to, copy)) return;
    const name = to.path ? nameOf(to.path) : (root(to.source) || {}).name, froms = list.map(one => ({ one, from: parentOf(one.entry.path) }));
    const job = follow(copy ? 'copy' : 'arrows-out-cardinal', count(copy ? 'copying' : 'moving', list.length, { name }), true);
    choose([]);
    const { out, failed } = await each(list, async (one, how, i) => {
      if (how === null) return null;
      return { ...(await F.act(copy ? 'files_copy' : 'files_move', args(one, how, { to_source: to.source, folder: to.path }), op => job.op(op, i, list.length))), was: froms[i] };
    }, can(to.source, 'trash'), job);
    job.end();
    const done = out.filter(Boolean), left = done.reduce((n, r) => n + (r.left_out || 0), 0);
    F.refresh();
    if (!done.length) { if (failed) tell(failed.message, 'warning'); return; }
    const back = done.every(r => !r.replaced) && (copy ? done.every(r => can(r.service, 'trash')) : done.every(r => mayGo([r], { source: r.was.one.service, path: r.was.from }, false)));
    tell(failed ? t('part_done', { done: done.length, all: list.length, why: failed.message }) : count(copy ? 'copied' : 'moved', done.length, { name }) + (left ? ' ' + count('left_out', left) : ''), failed ? 'warning' : 'check-circle', back ? job =>
      backAll(done, (r, how) => copy ? F.act('files_trash', args(r)) : F.act('files_move', args(r, how, { to_source: r.was.one.service, folder: r.was.from })), job) : null);
  }
  F.carry = carry;

  /* where to: the same tree, with what may not be a place of it dimmed */
  function choosePlace(list, from) {
    let to = here(), pick;
    const go = copy => () => { S.closeLayer(false); carry(list, to, copy); };
    const copies = anywhere(list, true), moves = anywhere(list, false);
    const copy = button('copy', t('copy_here'), go(true), { cls: moves ? 'secondary' : 'primary' }), move = button('arrows-out-cardinal', t('move_here'), go(false), { cls: 'primary' });
    const fresh = button('folder-plus', t('new_folder'), () => { name.hidden = false; name.value = ''; name.focus(); }, { cls: 'tertiary', quiet: true });
    const name = h('input', { class: 'glass-input fx-newname', hidden: true, 'aria-label': t('folder_name'), placeholder: t('folder_name') });
    name.addEventListener('keydown', async e => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); name.hidden = true; fresh.focus(); }
      if (e.key !== 'Enter' || !name.value.trim()) return;
      e.preventDefault();
      try { const r = await F.act('files_new_folder', { source: to.source, path: joined(to.path, name.value.trim()) }); name.hidden = true; await pick.reread(); to = { source: r.service, path: r.entry.path }; await pick.reveal(to.source, to.path); why.textContent = ''; mark(); }
      catch (err) { why.textContent = err.message; }
    });
    const why = h('p', { class: 'fx-say', role: 'status' });
    const mark = () => {
      copy.disabled = !to || !mayGo(list, to, true); move.disabled = !to || !mayGo(list, to, false);
      fresh.hidden = !to || !can(to.source, 'new_folder');
      pick.paint();
    };
    pick = F.makeTree({ label: t('where_to'), chosen: () => to ? `${to.source}:${to.path}` : '', off: (source, path) => !mayGo(list, { source, path }, true) && !mayGo(list, { source, path }, false) && !(list[0].service === source && parentOf(list[0].entry.path) === path), pick: (source, path) => { to = { source, path }; why.textContent = ''; mark(); } });
    sheet(count('take', list.length), [h('div', { class: 'fx-where' }, pick.el), name, why], from, { cls: 'where', acts: [fresh, h('span', { class: 'sp' }), ...(phone() ? [] : [button(null, S.T.cancel, () => S.closeLayer(), { cls: 'tertiary' })]), ...(copies ? [copy] : []), ...(moves ? [move] : [])] });
    mark();
    if (to) pick.reveal(to.source, to.path).then(() => pick.open(to.source, to.path));
    const first = $('[role=treeitem][tabindex="0"]', pick.el);
    if (first) first.focus({ preventScroll: true });
  }

  /* ---------- the trash ---------- */
  async function trash(list) {
    if (!list.length || !list.every(one => can(one.service, 'trash'))) return;
    const next = F.entries[Math.min(F.entries.length - 1, F.entries.findIndex(one => idOf(one) === idOf(list[list.length - 1])) + 1)];
    choose([]);
    const job = follow('trash', count('moving', list.length, { name: t('trash') }), true);
    const { out, failed } = await each(list, one => F.act('files_trash', args(one)), false, job);
    job.end();
    if (next && !list.includes(next)) F.at = idOf(next);
    F.refresh();
    if (!out.length) { if (failed) tell(failed.message, 'warning'); return; }
    tell(failed ? t('part_done', { done: out.length, all: list.length, why: failed.message }) : out.length === 1 ? t('trashed_name', { name: nameOf(out[0].entry.path) }) : count('trashed', out.length), failed ? 'warning' : 'trash', out.every(one => can(one.service, 'restore')) ? job =>
      backAll(out, (one, how) => F.act('files_restore', { source: one.service, id: one.id, ...(how ? { if_exists: how } : {}) }), job) : null);
  }
  /* what every source that may be written holds in its trash, the newest first: a page of each, and the next ones as they
     are come to */
  let bins = [];
  const LOT = 200;
  const lot = async bin => { const a = await ask('GET', address(bin.r.service, 'trash', { limit: LOT, offset: bin.read })); if (a.ok) { bin.read += LOT; bin.total = a.body.total; bin.held.push(...a.body.trashed); } bin.a = a; return a.ok; };
  function sorted() {
    F.trashTotal = new Map(bins.map(bin => [bin.r.service, bin.total]));
    F.entries = bins.flatMap(bin => bin.held).sort((a, b) => b.at.localeCompare(a.at)).map(one => ({ ...one, entry: { ...one.entry, path: `${one.id}/${one.entry.path}` }, thing: one }));
    F.total = bins.reduce((n, bin) => n + bin.total, 0);
    F.more = bins.some(bin => bin.read < bin.total);
  }
  F.readTrash = async (late, quiet) => {
    const pages = quiet && bins.length ? Math.max(1, ...bins.map(bin => Math.ceil(bin.held.length / LOT))) : 1;
    const all = F.roots.filter(r => (r.rights || []).length).map(r => ({ r, read: 0, total: 0, held: [] }));
    await Promise.all(all.map(async bin => { for (let n = 0; n < pages && (!n || bin.read < bin.total); n++) if (!await lot(bin)) break; }));
    if (late()) return null;
    const good = all.filter(bin => bin.held.length || bin.a.ok);
    if (all.length && !good.length) return all[0].a;
    F.failed = all.filter(bin => !bin.a.ok).map(bin => bin.r.service);
    bins = good; sorted();
    return { ok: true };
  };
  F.moreTrash = async late => {
    const came = await Promise.all(bins.filter(bin => bin.read < bin.total).map(lot));
    if (late() || !came.some(Boolean)) return false;
    sorted();
    return true;
  };
  /* when it was thrown away, and in a shared folder by whom */
  const thrown = one => { const r = root(one.service), at = F.when(one.at); return r && r.shared && one.thing.by ? t('act.by_program', { act: at, program: one.thing.by }) : at; };
  const daysLeft = one => Math.max(0, -F.daysAgo(new Date(one.until)));
  F.trashed = list => {
    const urgent = one => (daysLeft(one.thing) <= 3 ? ' bad' : '');
    const gone = one => count('gone_in', daysLeft(one.thing));
    const was = one => [(root(one.service) || {}).name, ...parentOf(one.thing.entry.path).split('/')].filter(Boolean).join(' › ');
    /* the thing has no place any more: its small picture is that of its kind */
    const bare = one => ({ ...one, gone: true });
    if (phone()) return F.group('fx-lines', list.map(one => { const el = F.line(bare(one), `${thrown(one)} · ${t('trash.until')} ${gone(one)}`); $('.fx-dots', el).remove(); if (urgent(one)) $('em', el).classList.add('bad'); return el; }));
    const head = (text, cls) => h('th', { role: 'columnheader', scope: 'col', class: cls }, text);
    return h('table', { class: 'glass-table glass-table--sticky', role: 'grid', 'aria-multiselectable': 'true', 'aria-label': t('trash') },
      h('thead', { role: 'rowgroup' }, h('tr', { role: 'row' }, head('', 'glass-table__select'), head(t('by.name')), head(t('trash.when')), head(t('trash.was')), head(t('by.size'), 'glass-table__num'), head(t('trash.until')))),
      h('tbody', { role: 'rowgroup' }, list.map(one => h('tr', { role: 'row', class: 'fx-r', 'data-id': idOf(one), tabindex: '-1' },
        h('td', { role: 'gridcell', class: 'glass-table__select' }, F.tick()), h('td', { role: 'gridcell' }, h('span', { class: 'fx-l' }, F.badge(one.entry), h('b', { class: 'fx-n' }, one.entry.name))),
        h('td', { role: 'gridcell', class: 'glass-table__muted' }, thrown(one)), h('td', { role: 'gridcell', class: 'glass-table__muted' }, was(one)), h('td', { role: 'gridcell', class: 'glass-table__num' }, size(one.entry.size)), h('td', { role: 'gridcell', class: 'glass-table__muted' + urgent(one) }, gone(one))))));
  };
  async function restore(list) {
    choose([]);
    const job = follow('arrow-counter-clockwise', t('restore'), true);
    const { out, failed } = await each(list.map(one => ({ ...one, entry: one.thing.entry })), (one, how) => how === null ? null : F.act('files_restore', { source: one.service, id: one.id, ...(how ? { if_exists: how } : {}) }), list.every(one => can(one.service, 'trash')), job);
    job.end();
    const done = out.filter(Boolean);
    F.refresh();
    if (failed) tell(done.length ? t('part_done', { done: done.length, all: list.length, why: failed.message }) : failed.message, 'warning'); else if (done.length) tell(count('restored', done.length), 'arrow-counter-clockwise');
  }
  /* for good: asked first, with what it does written. Without `list`, all of it. */
  function erase(list, from) {
    const sources = F.roots.filter(r => can(r.service, 'erase')), held = sources.reduce((n, r) => n + ((F.trashTotal && F.trashTotal.get(r.service)) || 0), 0);
    const run = async () => {
      S.closeLayer();
      choose([]);
      const job = follow('trash', t('erasing'));
      const { failed } = list ? await each(list, one => F.act('files_erase', { source: one.service, id: one.id }, () => job.busy())) : await each(sources.map(r => ({ service: r.service, entry: { path: r.name } })), one => F.act('files_erase', { source: one.service }, () => job.busy()));
      job.end(); F.refresh();
      tell(failed ? failed.message : list ? count('erased', list.length) : t('emptied'), failed ? 'warning' : 'check-circle');
    };
    const yes = button('trash', t('erase'), run, { cls: 'danger' });
    sheet(count('erase_ask', list ? list.length : held), [h('p', { class: 'fx-say' }, t(!list && sources.some(r => r.shared) ? 'empty_text' : 'erase_text'))], from, { cls: 'ask', acts: [h('span', { class: 'sp' }), button(null, S.T.cancel, () => S.closeLayer(), { cls: 'tertiary' }), yes] });
    yes.focus();
  }

  /* ---------- a new folder, and a name in its place ---------- */
  async function newFolder() {
    const at = here();
    if (!at) return;
    const taken = new Set(F.entries.map(one => one.entry.name.toLowerCase()));
    let name = t('folder_new');
    for (let n = 2; taken.has(name.toLowerCase()); n++) name = `${t('folder_new')} (${n})`;
    try {
      const r = await F.act('files_new_folder', { source: at.source, path: joined(at.path, name) });
      F.only = null;
      await F.read(true);
      if (F.tree) F.tree.reread();
      let one = F.entries.find(x => x.entry.path === r.entry.path);
      /* beyond the page that was read */
      if (!one) { one = { service: at.source, entry: r.entry }; F.entries.unshift(one); F.body(); }
      choose([idOf(one)]); F.focusItem(one);
      if (can(at.source, 'rename')) rename(one);
    } catch (e) { tell(e.message, 'warning'); }
  }
  function rename(one) {
    const el = F.items().find(x => x.dataset.id === idOf(one)), name = el && $('.fx-n', el);
    if (!name || !can(one.service, 'rename')) return;
    F.renaming = one;
    const field = h('input', { class: 'glass-input fx-edit', 'aria-label': t('new_name'), value: one.entry.name, spellcheck: 'false', autocapitalize: 'off', enterkeyhint: 'done' });
    name.replaceWith(field);
    el.classList.add('naming');
    field.focus();
    const dot = one.entry.kind === 'folder' ? 0 : one.entry.name.lastIndexOf('.');
    field.setSelectionRange(0, dot > 0 ? dot : one.entry.name.length);
    let over = false;
    const end = async (save) => {
      if (over) return;
      over = true;
      const to = field.value.trim(), was = one.entry.name;
      if (save && to && to !== was) {
        field.disabled = true;
        const { out, failed } = await each([{ ...one, entry: { ...one.entry, path: joined(parentOf(one.entry.path), to) } }], (_, how) => how === null ? null : F.act('files_rename', args(one, how, { name: to })), can(one.service, 'trash'));
        const r = out[0];
        F.renaming = null;
        if (r) {
          F.at = `${one.service}:${r.entry.path}`;
          await F.refresh();
          choose(F.entries.some(x => idOf(x) === F.at) && !phone() ? [F.at] : []);
          tell(t('renamed', { name: r.entry.name }), 'pencil-simple', r.replaced ? null : () => F.act('files_rename', { source: r.service, path: r.entry.path, name: was }));
          F.focusItem(F.entries.find(x => idOf(x) === F.at));
          return;
        }
        if (failed) { tell(failed.message, 'warning'); if (failed.status === 404) F.missed = true; }
      }
      F.renaming = null;
      field.replaceWith(name); el.classList.remove('naming');
      if (save !== 'away') F.focusItem(one);
      F.caughtUp();
    };
    field.addEventListener('keydown', e => { e.stopPropagation(); if (e.key === 'Enter' && !e.isComposing) { e.preventDefault(); end(true); } else if (e.key === 'Escape') { e.preventDefault(); end(false); } });
    field.addEventListener('blur', () => end('away'));
  }

  /* ---------- what may be done with things, in one list for the menu, the bar, the panel and the keys ---------- */
  let clip = null;
  function download(list) {
    if (!list.length) return;
    if (list.length === 1 && list[0].entry.kind !== 'folder') {
      const one = list[0];
      const a = h('a', { href: address(one.service, 'content', { path: one.entry.path, download: 1 }), download: one.entry.name });
      document.body.append(a); a.click(); a.remove();
      return;
    }
    const field = (name, value) => h('input', { type: 'hidden', name, value });
    const form = h('form', { method: 'post', action: '/api/v1/files/archive', hidden: '' },
      field('csrf', S.csrf || ''),
      ...list.flatMap(one => [field('source', one.service), field('path', one.entry.path)]));
    document.body.append(form);
    form.submit();
    form.remove();
  }
  function deeds(list) {
    if (!list.length) return {};
    if (F.place.kind === 'trash') {
      return {
        ...(list.every(one => can(one.service, 'restore')) ? { restore: { icon: 'arrow-counter-clockwise', label: t('restore'), run: () => restore(list) } } : {}),
        ...(list.every(one => can(one.service, 'erase')) ? { erase: { icon: 'trash', label: t('erase'), short: t('erase_short'), danger: true, layer: true, run: b => erase(list, b) } } : {}),
      };
    }
    const one = list.length === 1 ? list[0] : null, downloadable = list.length > 0, every = (...rights) => list.every(x => can(x.service, ...rights));
    const copies = anywhere(list, true), moves = anywhere(list, false);
    return {
      ...(one ? { open: { icon: one.entry.kind === 'folder' ? 'folder-open' : 'eye', label: t('open'), key: '↵', run: () => F.enter(one) } } : {}),
      ...(downloadable ? { download: { icon: 'download-simple', label: t('download'), run: () => download(list) } } : {}),
      ...(one && F.place.kind !== 'folder' ? { show: { icon: 'folder', label: t('show_in_folder'), run: () => { const id = idOf(one); F.after = () => { const it = F.entries.find(x => idOf(x) === id); if (it) { choose(phone() ? [] : [id]); F.focusItem(it); } }; F.go({ kind: 'folder', source: one.service, path: parentOf(one.entry.path) }); } } } : {}),
      ...(copies ? { copy: { icon: 'copy', label: t('copy'), key: t('key.ctrl') + ' C', run: () => hold(list, false) } } : {}),
      ...(moves ? { cut: { icon: 'scissors', label: t('cut'), key: t('key.ctrl') + ' X', run: () => hold(list, true) } } : {}),
      ...(copies || moves ? { take: { icon: 'arrows-out-cardinal', label: t(copies && moves ? 'move_or_copy' : moves ? 'move_to' : 'copy_to'), short: t(moves ? 'move' : 'copy'), layer: true, run: b => choosePlace(list, b) } } : {}),
      ...(one && every('rename') && F.place.kind === 'folder' ? { rename: { icon: 'pencil-simple', label: t('rename'), key: 'F2', run: () => rename(one) } } : {}),
      ...(one ? { details: { icon: 'info', label: t('details'), key: t('key.ctrl') + ' I', layer: phone(), run: b => { if (phone()) F.detailSheet(one, b); else { F.info = true; choose([idOf(one)]); F.body(); } } } } : {}),
      ...(every('trash') ? { trash: { icon: 'trash', label: t('to_trash'), short: t('trash'), key: 'Del', danger: true, run: () => trash(list) } } : {}),
    };
  }
  F.deeds = deeds;
  function hold(list, cut) { clip = { list, cut }; tell(count(cut ? 'cut_n' : 'copied_n', list.length), cut ? 'scissors' : 'copy'); F.items().forEach(el => el.classList.toggle('cutting', cut && list.some(one => idOf(one) === el.dataset.id))); }
  const pastes = () => { const to = here(); return !!clip && !!to && mayGo(clip.list, to, !clip.cut); };
  async function paste() { if (!pastes()) return; const { list, cut } = clip; if (cut) clip = null; await carry(list, here(), !cut); }
  /* what may be made in the folder that is open */
  F.makes = () => {
    const at = here();
    if (!at || F.state === 'failed') return [];
    return [...(can(at.source, 'upload') ? [{ icon: 'upload-simple', label: t('send_files'), run: () => pickFiles() }] : []), ...(can(at.source, 'new_folder') ? [{ icon: 'folder-plus', label: t('new_folder'), run: () => newFolder() }] : []),
      ...(can(at.source, 'upload') && phone() ? [{ icon: 'camera', label: t('take_photo'), run: () => pickFiles(true) }] : [])];
  };
  F.tools = () => {
    const at = here(), out = [];
    if (at && F.state !== 'failed') {
      if (can(at.source, 'new_folder')) out.push(button('folder-plus', t('new_folder'), newFolder, { quiet: true }));
      if (can(at.source, 'upload')) out.push(button('upload-simple', t('send'), () => pickFiles(), { cls: 'primary' }));
    }
    if (F.place.kind === 'trash' && F.entries.length && F.roots.some(r => can(r.service, 'erase'))) out.push(button('trash', t('empty_trash'), (e, b) => erase(null, b), { cls: 'danger' }));
    return out;
  };
  const inOrder = (all, names) => names.map(n => (n ? all[n] : null)).filter((e, i, list) => e || (e === null && i > 0 && i < list.length - 1));
  F.menuOf = from => {
    const list = chosen(), all = deeds(list);
    const entries = list.length ? inOrder(all, ['open', 'download', 'show', 'restore', null, 'copy', 'cut', 'take', 'rename', null, 'details', null, 'trash', 'erase'])
      : [...F.makes(), ...(pastes() ? [null, { icon: 'folder-open', label: t('paste'), key: t('key.ctrl') + ' V', run: paste }] : [])];
    if (entries.filter(Boolean).length) menu(entries, from, list.length === 1 ? list[0].entry.name : list.length ? count('selected', list.length) : t('actions'));
  };
  F.sheetOf = (one, from) => {
    const all = deeds([one]);
    const head = h('div', { class: 'fx-head' }, F.mini(one), h('div', {}, h('h2', {}, one.entry.name), h('p', {}, [t(`kind.${F.kindOf(one.entry)}`), size(one.entry.size), F.when(one.entry.modified, true)].filter(Boolean).join(' · '))));
    menu(inOrder(all, ['open', 'download', 'show', null, 'rename', 'take', 'details', null, 'trash']), from, one.entry.name, head);
  };
  /* the bar of what is chosen: at the foot of a phone, or over the list when it is more than one */
  F.drawActs = () => {
    const list = chosen(), all = deeds(list), on = phone() ? F.picking : list.length > 1 || (list.length === 1 && (F.place.kind === 'trash' || !F.info));
    P.acts.hidden = !on;
    if (phone()) P.pe.hidden = on;
    if (!on) { P.acts.replaceChildren(); return; }
    if (phone()) {
      const names = ['restore', 'take', 'download', 'trash', 'erase'], more = list.length === 1 && ['rename', 'show', 'details'].some(n => all[n]);
      const one = d => { const b = h('button', { type: 'button', class: d.danger ? 'bad' : null }, glyph(d.icon), h('span', {}, d.short || d.label)); b.addEventListener('click', () => d.run(b)); return b; };
      P.acts.replaceChildren(...names.filter(n => all[n]).map(n => one(all[n])), ...(more ? [one({ icon: 'dots-three', label: t('more'), run: b => F.sheetOf(list[0], b) })] : []));
      if (!P.acts.firstChild) P.acts.append(h('p', {}, list.length ? t('read_only') : t('select_hint')));
      return;
    }
    const bytes = list.reduce((n, one) => n + (one.entry.size || 0), 0);
    P.acts.replaceChildren(h('span', { class: 'fx-qs' }, h('b', {}, count('selected', list.length)), bytes ? h('em', {}, size(bytes)) : ''),
      ...['restore', 'take', 'download', 'trash', 'erase'].filter(n => all[n]).map(n => button(all[n].icon, all[n].short || all[n].label, (e, b) => all[n].run(b), { cls: all[n].danger ? 'danger' : 'secondary' })),
      button('x', t('unselect'), () => choose([]), { cls: 'tertiary', quiet: true }));
  };
  F.keysOf = () => {
    const at = F.place;
    if (at.kind !== 'folder') return [];
    return [[t('key.space'), t('preview')], ...(can(at.source, 'rename') ? [['F2', t('rename_key')]] : []), ...(can(at.source, 'trash') ? [['Del', t('trash_key')]] : [])];
  };
  F.key = (e, inside) => {
    const cmd = e.ctrlKey || e.metaKey, all = deeds(chosen()), press = { c: 'copy', x: 'cut' }[e.key.toLowerCase()];
    if (cmd && press && all[press] && !String(getSelection())) { all[press].run(); return true; }
    if (cmd && e.key.toLowerCase() === 'v' && pastes()) { paste(); return true; }
    if (cmd && e.key.toLowerCase() === 'z' && F.undo) return F.undo();
    if (!inside) return false;
    if (e.key === 'F2' && all.rename) { all.rename.run(); return true; }
    if (e.key === 'Delete' && (all.trash || all.erase)) { (all.trash || all.erase).run(e.target); return true; }
    return false;
  };

  /* ---------- dragging: things to a folder, and files from the computer ---------- */
  const things = e => [...(e.dataTransfer.types || [])].includes('Files');
  /* `el` takes what is dragged to the place `where()` answers; held over it a while, `dwell` opens it */
  F.takes = (el, where, dwell) => {
    let at = 0, depth = 0;
    const off = () => { depth = 0; clearTimeout(at); el.classList.remove('is-drop-target'); $$('.fx-put', el).forEach(x => x.remove()); };
    const may = e => { const to = where(); return !!to && (F.dragging ? mayGo(F.dragging, to, copies(e, to)) : things(e) && can(to.source, 'upload')) && to; };
    el.addEventListener('dragenter', e => {
      depth++;
      if (depth > 1) return;
      if (dwell) at = setTimeout(dwell, 800);
      const to = may(e);
      if (!to) return;
      el.classList.add('is-drop-target');
      if (el.matches('.fx-it')) el.append(h('span', { class: 'fx-put' }, t(!F.dragging ? 'send_to' : copies(e, to) ? 'copy_into' : 'move_into', { name: to.path ? nameOf(to.path) : root(to.source).name })));
    });
    el.addEventListener('dragleave', () => { if (--depth <= 0) off(); });
    el.addEventListener('dragover', e => { const to = may(e); if (!to) return; e.preventDefault(); e.stopPropagation(); e.dataTransfer.dropEffect = !F.dragging || copies(e, to) ? 'copy' : 'move'; });
    el.addEventListener('drop', e => {
      const to = may(e);
      off();
      if (!to) return;
      e.preventDefault(); e.stopPropagation(); veil(false);
      if (F.dragging) { const list = F.dragging, copy = copies(e, to); F.dragging = null; carry(list, to, copy); } else dropped(e.dataTransfer, to);
    });
  };
  /* to another shared folder it is a copy, as between two disks; with Control or Option it always is */
  const copies = (e, to) => e.ctrlKey || e.altKey || !can(F.dragging[0].service, 'move') || F.dragging.some(one => one.service !== to.source);
  let ghost = null;
  function veil(on) {
    if (!shown()) return;
    const at = here(), old = $('.fx-veil', P.mid);
    if (!on || !at || !can(at.source, 'upload')) { if (old) old.remove(); return; }
    if (old) return;
    P.mid.append(h('div', { class: 'fx-veil' }, h('div', { class: 'glass-dropzone glass-dropzone--ready' }, h('span', { class: 'glass-dropzone__icon' }, glyph('upload-simple')), h('b', { class: 'glass-dropzone__title' }, t('drop_title', { name: titleOf() })), h('span', { class: 'glass-dropzone__hint' }, t('drop_text')))));
  }
  F.wire = () => {
    const { scroll } = P;
    scroll.addEventListener('dragstart', e => {
      const el = e.target.closest && e.target.closest('[data-id]');
      if (!el) return;
      if (F.renaming) { e.preventDefault(); return; }
      if (!F.sel.has(el.dataset.id)) choose([el.dataset.id]);
      F.dragging = chosen();
      e.dataTransfer.effectAllowed = 'copyMove';
      e.dataTransfer.setData('text/plain', F.dragging.map(one => one.entry.name).join('\n'));
      ghost = h('div', { class: 'fx-ghost' }, F.dragging.slice(0, 3).reverse().map((one, i, all) => { const own = F.items().find(x => x.dataset.id === idOf(one)), pic = own && $('.fx-mini', own), el_ = pic ? pic.cloneNode(true) : F.mini(one); const was = pic && $('canvas', pic), c = $('canvas', el_); if (was && c) c.getContext('2d').drawImage(was, 0, 0); el_.classList.add('n' + (all.length - 1 - i)); return el_; }), F.dragging.length > 1 ? h('b', {}, F.dragging.length) : '');
      document.body.append(ghost);
      e.dataTransfer.setDragImage(ghost, 40, 40);
      setTimeout(() => F.items().forEach(x => x.classList.toggle('dragged', F.sel.has(x.dataset.id))), 0);
    });
    scroll.addEventListener('dragend', () => { F.dragging = null; if (ghost) ghost.remove(); ghost = null; $$('.is-drop-target').forEach(x => x.classList.remove('is-drop-target')); $$('.fx-put').forEach(x => x.remove()); F.items().forEach(x => x.classList.remove('dragged')); F.caughtUp(); });
    let over = 0;
    const el = F.win.el;
    if (el.dataset.drops) return;
    el.dataset.drops = '1';
    el.addEventListener('dragenter', e => { if (things(e) && ++over === 1) veil(true); });
    el.addEventListener('dragleave', e => { if (things(e) && --over <= 0) { over = 0; veil(false); } });
    /* a file let go anywhere in the window never takes the page away */
    el.addEventListener('dragover', e => { if (!things(e)) return; e.preventDefault(); const at = here(); e.dataTransfer.dropEffect = at && can(at.source, 'upload') ? 'copy' : 'none'; });
    el.addEventListener('drop', e => { over = 0; veil(false); if (!things(e)) return; e.preventDefault(); const at = here(); if (at && can(at.source, 'upload')) dropped(e.dataTransfer, at); });
  };
  /* what was let go, the folders in it walked */
  async function dropped(data, to) {
    const tops = [...data.items].map(i => i.webkitGetAsEntry && i.webkitGetAsEntry()).filter(Boolean), out = [], folders = [];
    if (!tops.length) { F.send([...data.files].map(file => ({ file, path: file.name })), to); return; }
    const walk = async (e, at) => {
      if (e.isFile) { out.push({ file: await new Promise((yes, no) => e.file(yes, no)), path: joined(at, e.name) }); return; }
      folders.push(joined(at, e.name));
      const reader = e.createReader();
      for (; ;) { const some = await new Promise((yes, no) => reader.readEntries(yes, no)); if (!some.length) break; for (const one of some) await walk(one, joined(at, e.name)); }
    };
    try { for (const e of tops) await walk(e, ''); } catch (e) { tell(t('unreadable'), 'warning'); return; }
    F.send(out, to, folders);
  }
  function pickFiles(camera) {
    const to = here(), field = h('input', { type: 'file', hidden: true, multiple: !camera, accept: camera ? 'image/*' : null, capture: camera ? 'environment' : null });
    field.addEventListener('change', () => { F.send([...field.files].map(file => ({ file, path: file.name })), to); field.remove(); });
    field.addEventListener('cancel', () => field.remove());
    document.body.append(field);
    field.click();
  }
  /* what goes on by itself is told by files-send.js */
  const follow = (...what) => F.follow(...what);
  F.taken = taken;
})();
