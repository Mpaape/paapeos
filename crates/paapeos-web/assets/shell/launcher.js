/* All apps, over the whole screen (ADR 92). The server draws it, as the template
   `launcher`: this opens it, moves the focus with the arrows, opens the folder of
   the tools in its place and searches. No markup is written from data: every text
   goes in through text nodes. */
'use strict';
(() => {
  const S = window.paapeosShell;
  if (!S || !S.h) return;
  const { h, $, $$, T } = S;
  const os = $('#os');
  /* what is open; null when it is not */
  let box = null;

  S.launcher = from => {
    /* the button that opened it closes it */
    if (box) { S.closeLayer(); return; }
    const el = S.layer('lpw', $('#launcher').content.cloneNode(true), from, {
      label: T.all_apps, modal: true, gone: () => { box = null; os.classList.remove('launching'); },
    });
    box = el;
    os.classList.add('launching');
    /* the name of its button, which the mouse is still on, is not left over it */
    $$('body > .tip').forEach(tip => tip.remove());
    wire(el, from);
    (el.querySelector('.shelf .gi') || el.querySelector('input')).focus({ preventScroll: true });
  };

  function wire(el, from) {
    const field = $('input', el), scroll = $('.lp-scroll', el), shelves = $('.shelves', el), found = $('.lp-found', el);
    const tools = $('.tools', el), folder = $('.folder', el), told = $('.lp-n', el);
    let asked = false, wait = 0;

    /* ---------- the folder of the tools ---------- */
    const press = to => $$('[data-go]', el).forEach(b => b.setAttribute('aria-pressed', String(b.dataset.go === to)));
    /* the beak of the folder points at its icon */
    const point = () => { if (folder && tools.offsetParent && !folder.hidden) $('.beak', folder).style.left = tools.offsetParent.offsetLeft + tools.offsetLeft + tools.offsetWidth / 2 - folder.offsetLeft + 'px'; };
    new ResizeObserver(point).observe(shelves);
    function fold(open) {
      if (!folder || folder.hidden === !open) return;
      folder.hidden = !open;
      tools.setAttribute('aria-expanded', String(open));
      el.classList.toggle('folded', open);
      press(open ? 'tools' : 'system');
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
      const all = S.index().filter(e => e.kind !== 'group').map(e => [S.score(e, words), e]).filter(one => one[0] > 0).sort((a, b) => b[0] - a[0]).map(one => one[1]);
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
      const go = e.target.closest('[data-go]');
      if (e.target.closest('.lp-x')) S.closeLayer();
      else if (e.target.closest('.lp-shut')) { fold(false); tools.focus({ preventScroll: true }); }
      else if (go && go.dataset.go === 'tools') { fold(true); tools.focus({ preventScroll: true }); }
      else if (go) {
        fold(false);
        press(go.dataset.go);
        const shelf = $(`[data-shelf="${go.dataset.go}"]`, el);
        shelf.scrollIntoView({ block: 'start' });
        $('.gi', shelf).focus({ preventScroll: true });
      }
      else if (tools && tools.contains(e.target)) fold(folder.hidden);
      /* the ground, between the icons, is a way out */
      else if (!S.phone() && e.target.matches('.lpw,.lp-top,.lp-scroll,.shelves,.shelf,.shelf>.grid,.lp-found,.lp-found>div')) S.closeLayer();
    });

    /* ---------- the keys: the arrows go from icon to icon, a letter goes to the search, Esc steps back ---------- */
    const reach = one => { if (one) { one.focus({ preventScroll: true }); one.scrollIntoView({ block: 'nearest' }); } };
    el.addEventListener('keydown', e => {
      if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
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
