/* The menu, over the whole screen (ADR 92). The server draws it, as the template
   `launcher`: this opens it, moves the focus with the arrows, opens the folder of
   the tools in its place and searches. Where it is arranged is the template
   `organize`: each change is sent at once, kept by the server, and drawn again by
   it. No markup is written from data: every text goes in through text nodes. */
'use strict';
(() => {
  const S = window.paapeosShell;
  if (!S || !S.h) return;
  const { h, $, $$, T } = S;
  const os = $('#os');
  /* what is open; null when it is not */
  let box = null;

  /* drawn from the template as it is now: a layer that is open gives its place to this one */
  function open(from) {
    const el = S.layer('lpw', $('#launcher').content.cloneNode(true), from, {
      label: T.all_apps, modal: true, gone: () => { box = null; os.classList.remove('launching'); },
    });
    box = el;
    os.classList.add('launching');
    S.untip();
    wire(el, from);
    return el;
  }
  S.launcher = from => {
    /* the button that opened it closes it */
    if (box) { S.closeLayer(); return; }
    const el = open(from);
    (el.querySelector('.shelf .gi') || el.querySelector('input')).focus({ preventScroll: true });
  };
  /* where the menu is arranged, from the menu itself or from the settings */
  S.organize = from => { if (!$('#organize')) return; if (!box) open(from || $('#dock [data-sys="launcher"]')); box.querySelector('.lp-org').click(); };

  /* ---------- arranging: the groups, the places in them, and what is off ---------- */
  function arrange(el, from) {
    const leave = () => { const again = open(from); (again.querySelector('.lp-org') || again.querySelector('input')).focus({ preventScroll: true }); };
    /* the first cannot go up, nor the last down */
    const ends = pane => {
      const edge = (list, attr) => list.forEach((one, i) => { $(`[${attr}="-1"]`, one).disabled = i === 0; $(`[${attr}="1"]`, one).disabled = i === list.length - 1; });
      edge($$('.org-part', pane), 'data-move');
      $$('.org-part', pane).forEach(part => edge($$('.org-row', part), 'data-step'));
    };
    function show(focus, said) {
      const old = $('.org', el), top = old ? $('.org-parts', old).scrollTop : 0;
      const pane = $('#organize').content.firstElementChild.cloneNode(true);
      ends(pane);
      if (old) old.replaceWith(pane); else el.append(pane);
      el.classList.add('organizing');
      $('.org-parts', pane).scrollTop = top;
      const at = focus && $$(focus, pane).find(one => !one.disabled);
      (at || $('.org-done', pane)).focus({ preventScroll: true });
      if (said) $('.org-n', pane).textContent = said;
    }
    /* one change: kept by the server, which draws the home and the menu again */
    async function change(fn, focus, said) {
      const ok = await S.savePrefs(p => {
        const a = p.arrangement = p.arrangement || {}, m = a.menu = a.menu || {};
        m.groups = m.groups || []; m.places = m.places || {}; m.order = m.order || {}; m.off = m.off || [];
        fn(m, a);
      });
      if (!ok || box !== el) return;
      await S.redraw();
      if (box === el && $('#organize')) show(focus, said);
    }
    const swap = (list, i, by) => { [list[i], list[i + by]] = [list[i + by], list[i]]; return list; };
    const row = key => `.org-row[data-key="${CSS.escape(key)}"]`;
    const said = (text, name) => text.replace('{name}', name);
    el.addEventListener('click', e => {
      const pane = e.target.closest('.org');
      if (!pane) return;
      const one = e.target.closest('.org-row'), part = e.target.closest('.org-part'), b = e.target.closest('button');
      if (!b) return;
      if (b.matches('.org-done')) leave();
      else if (b.matches('.org-reset')) change((m, a) => { delete a.menu; }, '.org-reset', T.organize_restored);
      else if (b.dataset.move) {
        const areas = $$('.org-part', pane).map(p => p.dataset.area), i = areas.indexOf(part.dataset.area), by = +b.dataset.move;
        /* the groups that have nothing now keep their turn, after these */
        change(m => { m.groups = [...swap(areas, i, by), ...m.groups.filter(g => !areas.includes(g))]; },
          `.org-part[data-area="${part.dataset.area}"] [data-move]`, said(T.organize_moved, $('h3 span', part).textContent));
      } else if (b.dataset.step) {
        const keys = $$('.org-row', part).map(r => r.dataset.key), i = keys.indexOf(one.dataset.key), by = +b.dataset.step;
        change(m => { m.order[part.dataset.area] = swap(keys, i, by); }, `${row(one.dataset.key)} [data-step]`, said(T.organize_moved, $('b', one).textContent));
      } else if (b.matches('.org-sw')) {
        const key = one.dataset.key, off = !one.hasAttribute('data-off');
        change(m => { m.off = m.off.filter(k => k !== key); if (off) m.off.push(key); }, `${row(key)} .org-sw`, said(off ? T.organize_off : T.organize_on, $('b', one).textContent));
      }
    });
    el.addEventListener('change', e => {
      const one = e.target.closest('.org-row');
      if (!one || !e.target.matches('select')) return;
      const key = one.dataset.key, to = e.target.value;
      /* at the end of its new group, whatever order that one has */
      change(m => { m.places[key] = to; for (const g of Object.keys(m.order)) m.order[g] = m.order[g].filter(k => k !== key); },
        `${row(key)} select`, said(T.organize_moved, $('b', one).textContent));
    });
    return { show, leave };
  }

  function wire(el, from) {
    const field = $('input', el), scroll = $('.lp-scroll', el), shelves = $('.shelves', el), found = $('.lp-found', el);
    const tools = $('.tools', el), folder = $('.folder', el), told = $('.lp-n', el);
    let asked = false, wait = 0;
    const org = $('#organize') ? arrange(el, from) : null, organizing = () => el.classList.contains('organizing');

    /* ---------- the folder of the tools ---------- */
    /* the folder opens under the row of groups its icon is in, and its beak points at the icon */
    const groups = $$('.shelf', shelves), left = n => { let x = 0; for (; n && n !== shelves; n = n.offsetParent) x += n.offsetLeft; return x; };
    groups.forEach((group, i) => { group.style.order = i * 2; });
    const point = () => {
      if (!folder || !tools || !tools.offsetParent || folder.hidden) return;
      const own = tools.closest('.shelf'), last = groups.filter(group => group.offsetTop === own.offsetTop).pop();
      folder.style.order = groups.indexOf(last) * 2 + 1;
      $('.beak', folder).style.left = left(tools) + tools.offsetWidth / 2 - left(folder) + 'px';
    };
    new ResizeObserver(point).observe(shelves);
    function fold(open) {
      if (!folder || folder.hidden === !open) return;
      folder.hidden = !open;
      tools.setAttribute('aria-expanded', String(open));
      el.classList.toggle('folded', open);
      if (!open) return;
      point();
      folder.scrollIntoView({ block: 'nearest' });
      /* a folder taller than the screen begins under its icon */
      const over = scroll.getBoundingClientRect().top + 12 - tools.getBoundingClientRect().top;
      if (over > 0) scroll.scrollTop -= over;
    }
    function reveal() { field.value = ''; find(); fold(true); tools.focus({ preventScroll: true }); }

    /* ---------- the search: the best one, then by kind ---------- */
    /* the name, with what was typed lit in it */
    function lit(name, words) {
      const chars = [...name], flat = chars.map(c => S.norm(c)[0] || ' ').join('');
      const word = words.find(w => flat.includes(w));
      if (!word) return [name];
      const at = flat.indexOf(word), cut = (a, b) => chars.slice(a, b).join('');
      return [cut(0, at), h('mark', {}, cut(at, at + word.length)), cut(at + word.length)];
    }
    const iconOf = entry => {
      const own = entry.el && entry.el.querySelector('.ic');
      return own ? own.cloneNode(true) : h('span', { class: 'ac' }, S.actionIcon(entry.icon));
    };
    const runs = (button, entry) => { button.addEventListener('click', () => { if (tools && entry.el && entry.el.classList.contains('tools')) reveal(); else S.run(entry, from); }); return button; };
    const row = words => entry => runs(h('button', { class: 'lp-r', type: 'button' }, iconOf(entry),
      h('span', { class: 'lp-t' }, h('b', {}, lit(entry.name, words)), entry.where ? h('em', {}, entry.where) : null)), entry);
    /* an app stands as on its shelf, and goes where it goes from there */
    const tile = words => entry => {
      const one = entry.el.cloneNode(true);
      one.className = 'gi lpm';
      one.querySelector('.nm').replaceChildren(...lit(entry.name, words));
      if (one.matches('button')) { one.removeAttribute('aria-expanded'); one.removeAttribute('aria-controls'); runs(one, entry); }
      return one;
    };
    function find() {
      const words = S.norm(field.value).split(' ').filter(Boolean);
      el.classList.toggle('finding', words.length > 0);
      shelves.hidden = words.length > 0;
      found.hidden = !words.length;
      found.replaceChildren();
      told.textContent = '';
      if (!words.length) return;
      fold(false);
      const pool = S.index().filter(e => e.kind !== 'group');
      const pick = loose => pool.map(e => [S.score(e, words, loose), e]).filter(one => one[0] > 0).sort((a, b) => b[0] - a[0]).map(one => one[1]);
      let all = pick(false);
      if (!all.length) all = pick(true);
      if (!all.length) {
        found.append(h('div', { class: 'glass-empty' }, h('span', { class: 'glass-empty__icon', 'aria-hidden': 'true' }, S.glyph('#b-search svg')),
          h('p', { class: 'glass-empty__title' }, T.nothing_for.replace('{query}', field.value.trim()))));
      } else {
        const [best, ...rest] = all;
        const of = (title, list, draw, cls) => list.length ? h('section', { 'aria-label': title }, h('h3', {}, title), h('div', { class: cls || null }, list.map(draw))) : null;
        const kind = (k, most) => rest.filter(e => e.kind === k).slice(0, most);
        /* what has no icon here is a part of a place that has one */
        const here = new Set($$('.shelves [data-key]', el).map(one => one.dataset.key)), inside = e => !here.has(e.key), apps = rest.filter(e => e.kind === 'app');
        const first = runs(h('button', { class: 'lp-best', type: 'button' }, iconOf(best),
          h('span', { class: 'lp-t' }, h('small', {}, T.best), h('b', {}, lit(best.name, words)), best.where ? h('em', {}, best.where) : null), h('kbd', { 'aria-hidden': 'true' }, 'Enter')), best);
        const left = [first, of(T.kind_app, apps.filter(e => !inside(e)).slice(0, 10), tile(words), 'lp-tiles'), of(T.kind_action, kind('action', 4), row(words))];
        const right = [of(T.kind_place, apps.filter(inside).slice(0, 6), row(words)), of(T.kind_machine, kind('machine', 4), row(words)), of(T.kind_pool, kind('pool', 3), row(words))];
        found.append(h('div', {}, left), h('div', {}, right));
      }
      scroll.scrollTop = 0;
      /* told once the typing pauses, and not at each letter */
      clearTimeout(wait);
      wait = setTimeout(() => { told.textContent = T[all.length === 1 ? 'results_one' : 'results_other'].replace('{count}', all.length); }, 350);
    }
    field.addEventListener('input', () => {
      find();
      if (asked) return;
      asked = true;
      S.readPools().then(news => { if (news && box === el && field.value.trim()) find(); });
    });

    /* ---------- the pointer ---------- */
    el.addEventListener('click', e => {
      if (organizing()) return;
      if (e.target.closest('.lp-x')) S.closeLayer();
      else if (org && e.target.closest('.lp-org')) { fold(false); org.show(); }
      else if (e.target.closest('.lp-shut')) { fold(false); tools.focus({ preventScroll: true }); }
      else if (tools && tools.contains(e.target)) fold(folder.hidden);
      /* the ground, between the groups, is a way out */
      else if (!S.phone() && e.target.matches('.lpw,.lp-top,.lp-scroll,.shelves,.lp-found,.lp-found>div')) S.closeLayer();
    });

    /* ---------- the keys: the arrows go from icon to icon, a letter goes to the search, Esc steps back ---------- */
    const reach = one => { if (one) { one.focus({ preventScroll: true }); one.scrollIntoView({ block: 'nearest' }); } };
    el.addEventListener('keydown', e => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
      /* where the menu is arranged, the keys are those of its controls, and Esc leads back to the menu */
      if (organizing()) { if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); org.leave(); } return; }
      const typing = document.activeElement === field;
      if (e.key === 'Escape') {
        if (field.value) { field.value = ''; find(); field.focus({ preventScroll: true }); }
        else if (folder && !folder.hidden) { fold(false); tools.focus({ preventScroll: true }); }
        else return; // the shell closes it
        e.preventDefault(); e.stopPropagation();
        return;
      }
      if (typing && e.key === 'Enter') { const best = $('.lp-best', found); if (best) { e.preventDefault(); best.click(); } return; }
      if (/^Arrow/.test(e.key)) {
        if (typing && e.key !== 'ArrowDown') return;
        const all = $$('.gi, .lp-best, .lp-r', scroll).filter(one => one.offsetParent), at = document.activeElement, i = all.indexOf(at);
        e.preventDefault();
        if (i < 0) { reach(all[0]); return; }
        if (e.key === 'ArrowRight') { reach(all[i + 1]); return; }
        if (e.key === 'ArrowLeft') { reach(all[i - 1]); return; }
        const here = at.getBoundingClientRect(), middle = here.left + here.width / 2, down = e.key === 'ArrowDown';
        const next = all.map(one => [one, one.getBoundingClientRect()]).filter(([, r]) => (down ? r.top >= here.bottom - 8 : r.bottom <= here.top + 8));
        if (!next.length) { if (!down) reach(field); return; }
        const line = (down ? Math.min : Math.max)(...next.map(([, r]) => r.top));
        const far = r => Math.abs(r.left + r.width / 2 - middle);
        reach(next.filter(([, r]) => Math.abs(r.top - line) < 12).sort((a, b) => far(a[1]) - far(b[1]))[0][0]);
        return;
      }
      /* the letter falls in the field, which has the focus by then */
      if (!typing && e.key.length === 1 && e.key !== ' ') field.focus({ preventScroll: true });
    });
  }
})();
