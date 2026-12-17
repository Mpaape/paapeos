// Modo de edição do shell v2: entrar, mover, atribuir, renomear, tirar, trazer de volta, teclado, persistência.
// uso: node edit.js [regex de grupo]   (dentro do pod, com index.html e lib.js em /w)
const { chromium, open, settle, errs } = require('./lib.js');
const only = process.argv[2] ? new RegExp(process.argv[2]) : null;
const out = [];
let fails = 0;
const ok = (id, cond, msg, extra) => { if (!cond) fails++; const l = `${cond ? 'PASSA ' : 'FALHA '} ${id}  ${msg}${extra !== undefined && extra !== '' ? '  -> ' + (typeof extra === 'string' ? extra : JSON.stringify(extra)) : ''}`; out.push(l); console.log(l); };
const Mo = { v: 'm' };
const W = (p, ms = 350) => p.waitForTimeout(ms);

// leituras (rodam na página)
const dockNow = p => p.evaluate(() => [...document.querySelectorAll('#dock > *')].filter(e => !e.classList.contains('ph')).map(e => e.dataset.sys || e.dataset.app || (e.dataset.stack ? '@' + e.dataset.stack : '|')).join(' '));
const pagesNow = p => p.evaluate(() => [...document.querySelectorAll('#pages .pg')].map(s => [...s.children].map(c => c.dataset.app || '@' + c.dataset.stack).join(' ')));
const saved = p => p.evaluate(() => JSON.parse(localStorage.getItem('paapeos.arranjo') || 'null'));
const said = p => p.evaluate(() => document.querySelector('#say').textContent.trim());
const toastNow = p => p.evaluate(() => { const t = document.querySelector('#toast'); return t.classList.contains('on') ? t.innerText.replace(/\s+/g, ' ').trim() : ''; });
const editing = p => p.evaluate(() => document.querySelector('#os').classList.contains('edit'));
const at = (p, sel) => p.evaluate(s => { const e = document.querySelector(s); if (!e) return null; const i = e.querySelector('.ic, .pile') || e, r = i.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }, sel);
// sinais visíveis da edição
const signs = p => p.evaluate(() => {
  const os = document.querySelector('#os');
  const vis = e => { const r = e.getBoundingClientRect(); if (r.width < 2 || r.height < 2) return false; let n = e; while (n && n.nodeType === 1) { const cs = getComputedStyle(n); if (cs.display === 'none' || cs.visibility === 'hidden' || +cs.opacity === 0) return false; n = n.parentElement; } return true; };
  const txt = []; const w = document.createTreeWalker(os, NodeFilter.SHOW_TEXT); while (w.nextNode()) { const n = w.currentNode; if (n.textContent.trim() && vis(n.parentElement)) txt.push(n.textContent.trim()); }
  return { edit: os.classList.contains('edit'), done: vis(document.querySelector('#b-done')), rm: [...os.querySelectorAll('.rm')].filter(vis).length, words: txt.filter(t => /editar|conclu|organiz|mover|arrast/i.test(t)), boia: document.getAnimations().filter(a => a.animationName === 'boia').length };
});
// arrasto com o mouse: pressiona, anda, para em cima do destino (o destino pode pedir uma pausa), solta
async function drag(p, from, to, o = {}) {
  const a = typeof from === 'string' ? await at(p, from) : from;
  await p.mouse.move(a[0], a[1]); await p.mouse.down();
  if (o.press) await p.waitForTimeout(o.press);
  await p.mouse.move(a[0] + 4, a[1] - 9, { steps: 3 }); await p.waitForTimeout(120);
  if (o.via) { const v = typeof o.via === 'string' ? await at(p, o.via) : o.via; await p.mouse.move(v[0], v[1], { steps: 10 }); await p.waitForTimeout(o.viaWait || 500); }
  const b = typeof to === 'function' ? await to() : typeof to === 'string' ? await at(p, to) : to;
  const tx = b[0] + (o.dx || 0), ty = b[1] + (o.dy || 0);
  await p.mouse.move(tx, ty, { steps: 14 }); await p.waitForTimeout(o.dwell || 420);
  await p.mouse.move(tx + 1, ty + 1); await p.waitForTimeout(260);
  if (o.before) await o.before();
  await p.mouse.up(); await p.waitForTimeout(520);
}
const enterD = async p => { await p.click('#dock [data-app="plex"]', { button: 'right' }); await W(p, 300); await p.click('.cm [data-c="edit"]'); await settle(p, 300); };
const enterM = async p => { const a = await at(p, '#pages [data-app="seerr"]'); await p.mouse.move(a[0], a[1]); await p.mouse.down(); await p.waitForTimeout(650); await p.mouse.up(); await settle(p, 300); };
const reload = async p => { await p.reload(); await p.waitForTimeout(600); };
const smallTargets = min => [...document.querySelectorAll('#os button, #os input, #os a')].filter(e => { const r = e.getBoundingClientRect(); if (r.width < 1 || r.height < 1) return false; let n = e; while (n && n.nodeType === 1) { const cs = getComputedStyle(n); if (cs.display === 'none' || cs.visibility === 'hidden' || +cs.opacity === 0) return false; n = n.parentElement; } const o = document.querySelector('#os').getBoundingClientRect(); if (r.right < o.left || r.left > o.right) return false; return r.width < min - .5 || r.height < min - .5; }).map(e => (e.id ? '#' + e.id : e.tagName.toLowerCase() + '.' + String(e.className).split(' ')[0]) + ' ' + Math.round(e.getBoundingClientRect().width) + 'x' + Math.round(e.getBoundingClientRect().height));
const boxes = () => {
  const os = document.querySelector('#os');
  const vis = e => { const r = e.getBoundingClientRect(); if (r.width < 2 || r.height < 2) return false; let n = e; while (n && n.nodeType === 1) { const cs = getComputedStyle(n); if (cs.display === 'none' || cs.visibility === 'hidden' || +cs.opacity === 0) return false; n = n.parentElement; } return true; };
  const alpha = c => { const m = c.match(/rgba?\(([^)]+)\)/); if (!m) return 0; const q = m[1].split(/[,\/ ]+/).filter(Boolean).map(Number); return q.length > 3 ? q[3] : 1; };
  const tag = e => (e.id ? '#' + e.id : e.tagName.toLowerCase() + (typeof e.className === 'string' && e.className ? '.' + e.className.trim().split(/\s+/)[0] : ''));
  const bordered = [], surfaces = [];
  for (const e of [...os.querySelectorAll('*')].filter(vis)) {
    const cs = getComputedStyle(e);
    if (['Top', 'Right', 'Bottom', 'Left'].some(s => parseFloat(cs['border' + s + 'Width']) > 0 && cs['border' + s + 'Style'] !== 'none' && alpha(cs['border' + s + 'Color']) > 0.05) || (cs.outlineStyle !== 'none' && parseFloat(cs.outlineWidth) > 0)) bordered.push(tag(e));
    const bg = alpha(cs.backgroundColor) > 0.05 || (cs.backgroundImage && cs.backgroundImage !== 'none') || (cs.backdropFilter && cs.backdropFilter !== 'none');
    if (bg && !e.closest('.ic,.pile,.bdg,.dot,svg,#dots,.run,.dsep') && e.id !== 'wall') surfaces.push(tag(e));
  }
  return { bordered, surfaces: [...new Set(surfaces)] };
};
const G = {};
const group = (name, fn) => { G[name] = fn; };

// ================= desktop =================
group('d-entrar', async browser => {
  const p = await open(browser, {});
  const s0 = await signs(p);
  ok('E1', !s0.edit && !s0.done && s0.rm === 0 && s0.words.length === 0 && s0.boia === 0, 'desktop em repouso: nenhum sinal de edição (sem "Editar", sem "Concluído", sem marca, sem movimento)', s0);
  await p.click('#dock [data-app="plex"]', { button: 'right' }); await W(p, 300);
  const menu = await p.evaluate(() => [...document.querySelectorAll('.cm .menu button')].map(b => b.innerText.trim()));
  ok('E2', menu.join('|') === 'Abrir|Tirar do dock|Editar', 'clique direito num ícone abre o menu do ícone, com "Editar"', menu.join('|'));
  await p.click('.cm [data-c="edit"]'); await W(p, 500);
  const s1 = await signs(p);
  ok('E3', s1.edit && s1.done && s1.rm === 10 && s1.boia === 10, 'em edição: "Concluído" na barra, os 10 itens do dock com a marca de tirar e boiando', s1);
  const bx = await p.evaluate(boxes);
  ok('E4', bx.bordered.length === 0 && bx.surfaces.every(s => ['#dock', 'i.rm', '#b-done', 'i'].includes(s)), 'em edição: nenhuma borda, nenhuma caixa nova (só o dock, as marcas redondas e o selo do "Concluído")', bx);
  await p.click('#dock [data-app="forgejo"]'); await W(p, 400);
  ok('E5', await p.evaluate(() => document.querySelectorAll('.win').length === 0) && await editing(p), 'em edição, clicar num app não abre janela');
  await p.keyboard.press('Escape'); await W(p, 300);
  const s2 = await signs(p);
  ok('E6', !s2.edit && !s2.done && s2.rm === 0 && s2.boia === 0, 'Esc sai da edição e a tela volta ao repouso', s2);
  await p.keyboard.press('Control+k'); await W(p, 300); await p.keyboard.type('editar'); await W(p, 300);
  const first = await p.evaluate(() => (document.querySelector('.box .r.sel') || {}).innerText);
  await p.keyboard.press('Enter'); await W(p, 400);
  ok('E7', /Editar tela inicial/.test(first || '') && await editing(p) && await p.evaluate(() => !document.querySelector('#layers .ly:not(.out)')), 'a busca aceita "editar": a ação entra na edição e fecha a busca', first);
  await p.click('#b-done'); await W(p, 300);
  ok('E8', !(await editing(p)), '"Concluído" sai da edição');
  await p.mouse.click(400, 300, { button: 'right' }); await W(p, 300);
  const wm = await p.evaluate(() => [...document.querySelectorAll('.cm .menu button')].map(b => b.innerText.trim()).join('|'));
  await p.click('.cm [data-c="edit"]'); await W(p, 300);
  ok('E9', wm === 'Editar' && await editing(p), 'clique direito no papel de parede também oferece "Editar"', wm);
  await p.keyboard.press('Escape'); await W(p, 300);
  await p.focus('#dock [data-stack="midia"]'); await p.keyboard.press('Shift+F10'); await W(p, 400);
  const km = await p.evaluate(() => ({ items: [...document.querySelectorAll('.cm .menu button')].map(b => b.innerText.trim()).join('|'), focus: (document.activeElement || {}).innerText }));
  await p.keyboard.press('ArrowDown'); await p.keyboard.press('Enter'); await W(p, 400);
  ok('E10', km.items === 'Abrir|Editar' && km.focus === 'Abrir' && await editing(p), 'pelo teclado: Shift F10 no ícone abre o mesmo menu; seta e Enter entram na edição', km);
  await p.context().close();
});

group('d-mover', async browser => {
  const p = await open(browser, {});
  await enterD(p);
  // reordenar no dock
  await drag(p, '#dock [data-app="hermes"]', '#dock [data-app="plex"]', { dx: -24 });
  const d1 = await dockNow(p), s1 = await saved(p);
  ok('E11', d1.startsWith('launcher hermes plex forgejo grafana |') && s1.d.dock.join() === 'hermes,plex,forgejo,grafana', 'arrastar reordena os apps do dock (Hermes para a frente)', d1);
  // app do dock para dentro de uma stack
  await drag(p, '#dock [data-app="grafana"]', '#dock [data-stack="arquivos"]');
  const s2 = await saved(p);
  ok('E12', !s2.d.dock.includes('grafana') && s2.d.stacks.arquivos.items.join() === 'pastas,armazenamento,vaultwarden,grafana', 'arrastar um app do dock para cima de uma stack põe o app nela (atribuir a um grupo)', s2.d.stacks.arquivos.items.join());
  // abrir stack em edição, reordenar dentro
  await p.click('#dock [data-stack="midia"]'); await settle(p);
  const inEdit = await p.evaluate(() => ({ field: !!document.querySelector('.pop .stn'), rm: [...document.querySelectorAll('.pop .rm')].filter(e => getComputedStyle(e).display !== 'none').length }));
  await drag(p, '.pop [data-app="tocando"]', '.pop [data-app="plex"]', { dx: -24 });
  const s3 = await saved(p);
  ok('E13', inEdit.field && inEdit.rm === 4 && s3.d.stacks.midia.items.join() === 'tocando,plex,seerr,kavita' && await p.evaluate(() => !!document.querySelector('.st-midia .pop')), 'em edição a stack abre com os apps móveis; arrastar reordena dentro dela', s3.d.stacks.midia.items.join());
  // tirar da stack para o dock
  await drag(p, '.pop [data-app="kavita"]', '#dock [data-app="forgejo"]', { dx: 26, via: '#dock [data-sys="launcher"]' });
  const d4 = await dockNow(p), s4 = await saved(p);
  ok('E14', s4.d.dock.join() === 'hermes,plex,forgejo,kavita' && !s4.d.stacks.midia.items.includes('kavita') && await p.evaluate(() => !document.querySelector('#layers .ly:not(.out)')), 'arrastar um app para fora da stack fecha o balão; soltar no dock tira da stack e põe no dock', d4);
  // do dock de volta para a stack
  await drag(p, '#dock [data-app="kavita"]', '#dock [data-stack="midia"]');
  const s5 = await saved(p);
  ok('E15', !s5.d.dock.includes('kavita') && s5.d.stacks.midia.items.join() === 'tocando,plex,seerr,kavita', 'e do dock de volta para a stack', s5.d.stacks.midia.items.join());
  // de uma stack para outra
  await p.click('#dock [data-stack="lab"]'); await settle(p);
  await drag(p, '.pop [data-app="traefik"]', '#dock [data-stack="monitor"]');
  const s6 = await saved(p);
  ok('E16', !s6.d.stacks.lab.items.includes('traefik') && s6.d.stacks.monitor.items.at(-1) === 'traefik', 'arrastar de uma stack para outra muda o app de grupo', s6.d.stacks.monitor.items.join());
  // reordenar stacks
  await drag(p, '#dock [data-stack="monitor"]', '#dock [data-stack="midia"]', { dx: -24 });
  const s7 = await saved(p);
  ok('E17', s7.d.rail[0] === '@monitor' && s7.d.rail[1] === '@midia', 'as stacks também trocam de lugar entre si', s7.d.rail.join(' '));
  // soltar fora do dock não muda nada de lugar para pior: volta ao espaço aberto
  const before = JSON.stringify(await saved(p));
  await drag(p, '#dock [data-app="plex"]', [700, 300]);
  ok('E18', JSON.stringify(await saved(p)) === before, 'soltar no papel de parede não tira nem perde o ícone');
  // persiste ao recarregar
  const dom = await dockNow(p);
  await reload(p);
  const s8 = await signs(p);
  ok('E19', await dockNow(p) === dom && !s8.edit && !s8.done && s8.rm === 0, 'recarregar mantém a arrumação e volta em repouso (sem sinal de edição)', await dockNow(p));
  await p.context().close();
});

group('d-grupo', async browser => {
  const p = await open(browser, {});
  await enterD(p);
  // stack nova: soltar um app sobre outro
  let mid = null;
  await drag(p, '#dock [data-app="hermes"]', '#dock [data-app="forgejo"]', { dwell: 700, before: async () => { mid = await p.evaluate(() => ({ join: !!document.querySelector('#dock .join[data-app="forgejo"]'), merge: !!document.querySelector('.ghost.merge') })); } });
  await settle(p);
  const s1 = await saved(p), key = s1.d.rail.at(-1).slice(1);
  const st1 = await p.evaluate(() => ({ open: !!document.querySelector('#layers .ly:not(.out) .pop'), val: (document.querySelector('.pop .stn') || {}).value, focus: document.activeElement.classList.contains('stn'), sel: document.activeElement.selectionEnd - document.activeElement.selectionStart }));
  ok('E20', mid.join && mid.merge && /^g\d+$/.test(key) && s1.d.stacks[key].items.join() === 'forgejo,hermes' && s1.d.dock.join() === 'plex,grafana', 'soltar um app sobre outro cria uma stack nova com os dois (o destino se inclina antes de soltar)', { mid, items: s1.d.stacks[key].items, dock: s1.d.dock });
  ok('E21', st1.open && st1.val === 'Novo grupo' && st1.focus && st1.sel === 10, 'a stack nova já abre com o nome selecionado, pronto para digitar', st1);
  // renomear
  await p.keyboard.type('Trabalho <b>&'); await p.keyboard.press('Enter'); await W(p, 400);
  const s2 = await saved(p);
  const lab = await p.evaluate(k => { const e = document.querySelector(`#dock [data-stack="${k}"]`); return { aria: e.getAttribute('aria-label'), tip: e.querySelector('.tip').textContent, inj: !!e.querySelector('.tip b'), pop: document.querySelector('.pop').getAttribute('aria-label') }; }, key);
  ok('E22', s2.d.stacks[key].n === 'Trabalho <b>&' && lab.tip === 'Trabalho <b>&' && !lab.inj && lab.aria.startsWith('Trabalho <b>&, grupo') && lab.pop === 'Trabalho <b>&', 'renomear no lugar: Enter confirma; o nome vale no dock, no balão e no rótulo (texto digitado nunca vira marcação)', lab);
  await p.click('.pop .stn'); await p.keyboard.press('Control+a'); await p.keyboard.type('Outro'); await p.keyboard.press('Escape'); await W(p, 300);
  ok('E23', (await saved(p)).d.stacks[key].n === 'Trabalho <b>&' && await p.evaluate(() => document.querySelector('.pop .stn').value === 'Trabalho <b>&') && await editing(p), 'Esc no campo do nome desfaz o que foi digitado, sem sair da edição');
  await p.click('.pop .stn'); await p.keyboard.press('Control+a'); await p.keyboard.press('Delete'); await p.keyboard.press('Enter'); await W(p, 300);
  ok('E24', (await saved(p)).d.stacks[key].n === 'Trabalho <b>&', 'nome vazio não é aceito: volta o anterior');
  await p.keyboard.press('Escape'); await W(p, 300);
  // renomear stack de fábrica pelo menu do ícone
  await p.click('#dock [data-stack="monitor"]', { button: 'right' }); await W(p, 300);
  const em = await p.evaluate(() => [...document.querySelectorAll('.cm .menu button')].map(b => b.innerText.trim()).join('|'));
  await p.click('.cm [data-c="ren"]'); await W(p, 500);
  await p.keyboard.type('Vigia'); await p.keyboard.press('Enter'); await W(p, 300);
  ok('E25', em === 'Renomear|Tirar da tela|Concluído' && (await saved(p)).d.stacks.monitor.n === 'Vigia', 'em edição o menu do ícone vira "Renomear", "Tirar da tela", "Concluído"; renomear por ele funciona', em);
  await p.keyboard.press('Escape'); await W(p, 300);
  await reload(p);
  const lab2 = await p.evaluate(k => [document.querySelector(`#dock [data-stack="${k}"] .tip`).textContent, document.querySelector('#dock [data-stack="monitor"] .tip').textContent], key);
  ok('E26', lab2.join('|') === 'Trabalho <b>&|Vigia', 'os nomes persistem ao recarregar', lab2.join('|'));
  // stack vazia some
  await enterD(p);
  await p.click(`#dock [data-stack="${key}"]`); await settle(p);
  await drag(p, '.pop [data-app="forgejo"]', '#dock [data-app="plex"]', { dx: -24, via: '#dock [data-sys="launcher"]' });
  await p.click(`#dock [data-stack="${key}"]`); await settle(p);
  await drag(p, '.pop [data-app="hermes"]', '#dock [data-app="plex"]', { dx: -24, via: '#dock [data-sys="launcher"]' });
  const s3 = await saved(p);
  ok('E27', !s3.d.stacks[key] && !s3.d.rail.includes('@' + key) && !(await dockNow(p)).includes('@' + key) && s3.d.dock.join() === 'forgejo,hermes,plex,grafana', 'stack que fica vazia some sozinha', await dockNow(p));
  await p.context().close();
});

group('d-tirar', async browser => {
  const p = await open(browser, {});
  await enterD(p);
  const c = await p.evaluate(() => { const r = document.querySelector('#dock [data-app="grafana"] .rm').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; });
  await p.mouse.click(c[0], c[1]); await W(p, 400);
  const t1 = await toastNow(p), s1 = await saved(p);
  await p.click('[data-sys="launcher"]'); await settle(p);
  const n = await p.evaluate(() => document.querySelectorAll('.lp .gi').length);
  ok('E28', !s1.d.dock.includes('grafana') && /Grafana saiu da tela\. ?Desfazer/.test(t1) && n === 28, 'a marca "−" tira o app da tela; ele continua em "Todos os apps" (28) e aparece "Desfazer"', t1);
  // trazer de volta pela gaveta
  await p.click('.lp [data-app="grafana"]'); await W(p, 500);
  const s2 = await saved(p);
  ok('E29', s2.d.dock.at(-1) === 'grafana' && await editing(p) && await p.evaluate(() => !document.querySelector('.win') && !document.querySelector('#layers .ly:not(.out)')), 'em edição, tocar num app em "Todos os apps" traz ele de volta para o dock (sem abrir o app)', s2.d.dock.join());
  // trazer arrastando da gaveta para dentro de uma stack
  await p.click('[data-sys="launcher"]'); await settle(p);
  await drag(p, '.lp [data-app="ajustes"]', '#dock [data-stack="ferramentas"]');
  const s3 = await saved(p);
  ok('E30', s3.d.stacks.ferramentas.items.at(-1) === 'ajustes', 'também dá para arrastar de "Todos os apps" direto para uma stack', s3.d.stacks.ferramentas.items.join());
  // tirar uma stack inteira e desfazer
  const c2 = await p.evaluate(() => { const r = document.querySelector('#dock [data-stack="downloads"] .rm').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; });
  await p.mouse.click(c2[0], c2[1]); await W(p, 400);
  const gone = !(await saved(p)).d.rail.includes('@downloads');
  await p.click('#toast [data-undo]'); await W(p, 400);
  const s4 = await saved(p);
  ok('E31', gone && s4.d.rail.includes('@downloads') && s4.d.stacks.downloads.items.length === 5, '"Desfazer" devolve o que foi tirado (uma stack inteira, com os apps)');
  // tirar de dentro da stack pelo menu do ícone
  await p.click('#dock [data-stack="lab"]'); await settle(p);
  await p.click('.pop [data-app="rede"]', { button: 'right' }); await W(p, 300);
  await p.click('.cm [data-c="rm"]'); await W(p, 400);
  ok('E32', !(await saved(p)).d.stacks.lab.items.includes('rede'), 'tirar um app de dentro da stack pelo menu do ícone');
  // fora da edição: fixar e tirar do dock pelo menu do ícone
  await p.keyboard.press('Escape'); await W(p, 200); await p.keyboard.press('Escape'); await W(p, 300);
  await p.click('#dock [data-stack="arquivos"]'); await settle(p);
  await p.click('.pop [data-app="pastas"]', { button: 'right' }); await W(p, 300);
  const pm = await p.evaluate(() => [...document.querySelectorAll('.cm .menu button')].map(b => b.innerText.trim()).join('|'));
  await p.click('.cm [data-c="pin"]'); await W(p, 400);
  const s5 = await saved(p);
  ok('E33', pm === 'Abrir|Fixar no dock|Editar' && s5.d.dock.includes('pastas') && s5.d.stacks.arquivos.items.includes('pastas') && !(await editing(p)), 'sem entrar na edição: "Fixar no dock" no menu do ícone cria o atalho e o app continua no grupo', pm);
  await p.context().close();
});

group('d-teclado', async browser => {
  const p = await open(browser, {});
  await p.keyboard.press('Control+k'); await W(p, 300); await p.keyboard.type('editar'); await W(p, 200); await p.keyboard.press('Enter'); await W(p, 400);
  const f0 = await p.evaluate(() => ({ app: document.activeElement.dataset.app, help: document.activeElement.getAttribute('aria-describedby'), say: document.querySelector('#say').textContent, live: document.querySelector('#say').getAttribute('aria-live'), ring: getComputedStyle(document.activeElement).outlineWidth }));
  ok('K1', f0.app === 'plex' && f0.help === 'ed-help' && /Modo de edição/.test(f0.say) && f0.live === 'assertive' && parseFloat(f0.ring) >= 3, 'entrando pela busca, o foco cai no primeiro ícone, com anúncio e foco visível', f0);
  await p.keyboard.press('Space'); await W(p, 200);
  const h1 = await p.evaluate(() => ({ held: document.activeElement.classList.contains('held'), say: document.querySelector('#say').textContent.trim() }));
  ok('K2', h1.held && /^Segurando Plex\./.test(h1.say) && /Espaço solta/.test(h1.say), 'Espaço segura o item e anuncia como mover', h1.say);
  await p.keyboard.press('ArrowRight'); await W(p, 300); await p.keyboard.press('ArrowRight'); await W(p, 300);
  const h2 = await p.evaluate(() => ({ app: document.activeElement.dataset.app, held: document.activeElement.classList.contains('held'), say: document.querySelector('#say').textContent.trim() }));
  ok('K3', (await dockNow(p)).startsWith('launcher forgejo grafana plex hermes') && h2.app === 'plex' && h2.held && h2.say === 'Dock, posição 3 de 4.', 'setas esquerda e direita movem o item segurado; o foco acompanha e a posição é anunciada', h2);
  await p.keyboard.press('Space'); await W(p, 200);
  const s1 = await saved(p);
  ok('K4', s1.d.dock.join() === 'forgejo,grafana,plex,hermes' && /^Plex solto\. Dock, posição 3 de 4\./.test(await said(p)) && await p.evaluate(() => !document.querySelector('.held')), 'Espaço solta e grava', await said(p));
  // para dentro de uma stack, com as setas
  await p.keyboard.press('Space'); await W(p, 200); await p.keyboard.press('ArrowDown'); await settle(p);
  const h3 = await p.evaluate(() => ({ pop: (document.querySelector('#layers .ly:not(.out) .pop') || { getAttribute() { } }).getAttribute('aria-label'), in: !!document.activeElement.closest('.pop'), app: document.activeElement.dataset.app, say: document.querySelector('#say').textContent.trim() }));
  ok('K5', h3.pop === 'Mídia' && h3.in && h3.app === 'plex' && h3.say === 'Grupo Mídia, posição 4 de 4.', 'seta para baixo leva o item segurado para o próximo lugar: a stack abre e o foco entra nela', h3);
  await p.keyboard.press('ArrowLeft'); await W(p, 250); await p.keyboard.press('ArrowDown'); await settle(p);
  const h4 = await p.evaluate(() => ({ pop: document.querySelector('#layers .ly:not(.out) .pop').getAttribute('aria-label'), say: document.querySelector('#say').textContent.trim() }));
  ok('K6', h4.pop === 'Downloads' && h4.say === 'Grupo Downloads, posição 6 de 6.', 'outra seta para baixo passa para a stack seguinte', h4);
  await p.keyboard.press('Escape'); await settle(p);
  const s2 = await saved(p), h5 = await p.evaluate(() => ({ app: document.activeElement.dataset.app, inDock: !!document.activeElement.closest('#dock'), say: document.querySelector('#say').textContent.trim(), edit: document.querySelector('#os').classList.contains('edit') }));
  ok('K7', s2.d.dock.join() === 'forgejo,grafana,plex,hermes' && !s2.d.stacks.downloads.items.includes('plex') && h5.app === 'plex' && h5.inDock && /^Cancelado\. Plex voltou ao lugar\./.test(h5.say) && h5.edit, 'Esc com o item na mão cancela o movimento (volta ao lugar) e continua em edição', h5);
  // grupo novo pelo teclado
  await p.keyboard.press('Space'); await W(p, 200);
  for (let i = 0; i < 7; i++) { await p.keyboard.press('ArrowDown'); await W(p, 260); }
  await settle(p);
  const sayNew = await said(p);
  await p.keyboard.press('Space'); await W(p, 300);
  const s3 = await saved(p), key = s3.d.rail.at(-1).slice(1);
  ok('K8', /^g\d+$/.test(key) && s3.d.stacks[key].items.join() === 'plex' && sayNew === 'Grupo Novo grupo, posição 1 de 1.' && !s3.d.dock.includes('plex'), 'descendo até o fim, o item abre um grupo novo (alternativa ao "soltar um sobre o outro")', sayNew);
  // renomear pelo teclado: Shift Tab chega ao nome
  await p.keyboard.press('Shift+Tab'); await W(p, 150);
  const onName = await p.evaluate(() => document.activeElement.classList.contains('stn'));
  await p.keyboard.press('Control+a'); await p.keyboard.type('Sala'); await p.keyboard.press('Enter'); await W(p, 300);
  ok('K9', onName && (await saved(p)).d.stacks[key].n === 'Sala', 'o nome do grupo é alcançável por Tab e renomeia com Enter');
  // tirar com Delete e desfazer com Ctrl Z
  await p.keyboard.press('Escape'); await W(p, 300);
  await p.focus('#dock [data-app="hermes"]'); await p.keyboard.press('Delete'); await W(p, 400);
  const gone = !(await saved(p)).d.dock.includes('hermes'), sayRm = await said(p), fNext = await p.evaluate(() => document.activeElement.dataset.app);
  await p.keyboard.press('Control+z'); await W(p, 400);
  ok('K10', gone && /^Hermes saiu da tela\. Continua em Todos os apps\./.test(sayRm) && fNext === 'grafana' && (await saved(p)).d.dock.includes('hermes') && /Desfeito/.test(await said(p)), 'Delete tira o item (o foco passa ao vizinho, com anúncio) e Ctrl Z desfaz', sayRm);
  // Enter numa stack abre; dentro, Enter segura um app; Esc em sequência: solta, fecha, sai
  await p.focus('#dock [data-stack="arquivos"]'); await p.keyboard.press('Enter'); await settle(p);
  const in1 = await p.evaluate(() => document.activeElement.dataset.app);
  await p.keyboard.press('Enter'); await W(p, 200);
  const held = await p.evaluate(() => document.activeElement.classList.contains('held'));
  await p.keyboard.press('Home'); await settle(p);
  const up = await p.evaluate(() => ({ inDock: !!document.activeElement.closest('#dock') && !document.activeElement.closest('.pop'), app: document.activeElement.dataset.app, say: document.querySelector('#say').textContent.trim() }));
  await p.keyboard.press('Enter'); await W(p, 300);
  ok('K11', in1 === 'pastas' && held && up.inDock && up.app === 'pastas' && /^Dock, posição \d de \d\.$/.test(up.say) && (await saved(p)).d.dock.includes('pastas') && !(await saved(p)).d.stacks.arquivos.items.includes('pastas'), 'Enter abre a stack; lá dentro Enter segura o app e Home tira da stack direto para o dock', up);
  await p.keyboard.press('Escape'); await W(p, 300);
  ok('K12', !(await editing(p)), 'sem nada na mão, Esc sai da edição');
  // trazer de volta pelo teclado
  await p.keyboard.press('Control+k'); await W(p, 300); await p.keyboard.type('editar'); await W(p, 200); await p.keyboard.press('Enter'); await W(p, 400);
  await p.focus('#dock [data-sys="launcher"]'); await p.keyboard.press('Enter'); await settle(p);
  await p.keyboard.type('kavi'); await W(p, 200); await p.keyboard.press('Enter'); await W(p, 500);
  const back = await p.evaluate(() => ({ app: document.activeElement.dataset.app, held: document.activeElement.classList.contains('held'), dock: !!document.activeElement.closest('#dock') }));
  await p.keyboard.press('Space'); await W(p, 200);
  ok('K13', back.app === 'kavita' && back.held && back.dock && (await saved(p)).d.dock.at(-1) === 'kavita', 'pelo teclado, "Todos os apps" + Enter traz o app para o dock já na mão, pronto para as setas', back);
  await p.context().close();
});

group('d-padrao', async browser => {
  const p = await open(browser, {});
  const fab = await dockNow(p);
  await enterD(p);
  await drag(p, '#dock [data-app="hermes"]', '#dock [data-app="plex"]', { dx: -24 });
  await drag(p, '#dock [data-app="grafana"]', '#dock [data-stack="arquivos"]');
  await p.keyboard.press('Escape'); await W(p, 300);
  const changed = await dockNow(p);
  await p.click('#b-brand'); await W(p, 250); await p.click('[data-m="ajustes"]'); await settle(p);
  const btn = await p.evaluate(() => { const b = document.querySelector('.pane [data-act="padrao"]'); const r = b.getBoundingClientRect(), w = document.querySelector('.win .wb').getBoundingClientRect(); return { t: b.innerText.trim(), inView: r.bottom <= w.bottom + 1, h: Math.round(r.height) }; });
  await p.click('.pane [data-act="padrao"]'); await W(p, 500);
  const t = await toastNow(p), s = await saved(p);
  ok('R1', btn.t === 'Restaurar organização padrão' && btn.inView && changed !== fab && (await dockNow(p)).replace(' ajustes', '') === fab, '"Restaurar organização padrão" em Ajustes > Aparência devolve o dock e as stacks de fábrica', { btn, now: await dockNow(p) });
  ok('R2', /Organização padrão restaurada\. ?Desfazer/.test(t) && s.d.dock.join() === 'plex,forgejo,grafana,hermes' && s.d.stacks.arquivos.items.join() === 'pastas,armazenamento,vaultwarden', 'restaurar grava na hora e oferece "Desfazer"', t);
  await reload(p);
  ok('R3', await dockNow(p) === fab, 'depois de restaurar e recarregar, o dock é o de fábrica', await dockNow(p));
  // dado guardado estragado não quebra a tela
  await p.evaluate(() => localStorage.setItem('paapeos.arranjo', '{"v":1,"d":{"dock":["plex","naoexiste",7],"rail":["@x","@midia"],"stacks":{"midia":{"n":"M","items":["plex","zzz"]},"x":{"items":"?"}}},"m":{"dock":[],"pages":[["seerr","@fantasma"],"lixo"],"stacks":{}}}'));
  await reload(p);
  const bad = await dockNow(p);
  await p.evaluate(() => localStorage.setItem('paapeos.arranjo', 'isto não é json'));
  await reload(p);
  ok('R4', bad === 'launcher plex | @midia' && await dockNow(p) === fab, 'arrumação guardada com lixo é saneada; ilegível volta ao padrão, sem erro', bad);
  await p.context().close();
});

group('d-calmo', async browser => {
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, reducedMotion: 'reduce' });
  const p = await ctx.newPage();
  p.on('pageerror', e => errs.push('pageerror: ' + e.message));
  await p.goto('file:///w/index.html?rev=0&first=0&clock=09:41'); await W(p, 500);
  await enterD(p);
  const s = await signs(p);
  await drag(p, '#dock [data-app="hermes"]', '#dock [data-app="plex"]', { dx: -24 });
  ok('Q1', s.edit && s.done && s.rm === 10 && s.boia === 0 && (await saved(p)).d.dock[0] === 'hermes', 'com "reduzir movimento", nada boia: a edição se mostra pela marca e pelo "Concluído", e arrastar continua funcionando', s);
  await ctx.close();
  const d = await open(browser, { dark: true });
  await enterD(d);
  const dk = await d.evaluate(() => { const r = document.querySelector('#dock .mv .rm'), cs = getComputedStyle(r), b = getComputedStyle(r, '::before'); return { bg: cs.backgroundColor, bar: b.backgroundColor, done: getComputedStyle(document.querySelector('#b-done')).color }; });
  const lum = c => { const m = c.match(/[\d.]+/g).map(Number); const f = v => { v /= 255; return v <= .03928 ? v / 12.92 : Math.pow((v + .055) / 1.055, 2.4); }; return .2126 * f(m[0]) + .7152 * f(m[1]) + .0722 * f(m[2]); };
  const cr = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + .05) / (Math.min(x, y) + .05); };
  ok('Q2', cr(dk.bg, dk.bar) >= 4.5, 'tema escuro: o traço da marca de tirar tem contraste de sobra contra o disco', cr(dk.bg, dk.bar).toFixed(1) + ':1');
  await d.context().close();
});

// ================= celular =================
group('m-entrar', async browser => {
  const p = await open(browser, Mo);
  const s0 = await signs(p);
  ok('T1', !s0.edit && !s0.done && s0.rm === 0 && s0.words.length === 0 && s0.boia === 0, 'celular em repouso: nenhum sinal de edição', s0);
  const a = await at(p, '#pages [data-app="kavita"]');
  await p.mouse.move(a[0], a[1]); await p.mouse.down(); await p.waitForTimeout(200); await p.mouse.up(); await settle(p);
  const opened = await p.evaluate(() => !!document.querySelector('.mapp'));
  await p.click('.bk'); await settle(p);
  ok('T2', opened && !(await editing(p)), 'toque curto continua abrindo o app');
  await enterM(p);
  const s1 = await signs(p);
  const pg = await p.evaluate(() => ({ pages: document.querySelectorAll('#pages .pg').length, dots: document.querySelectorAll('#dots button').length, app: !!document.querySelector('.mapp'), layer: !!document.querySelector('#layers .ly:not(.out)') }));
  ok('T3', s1.edit && s1.done && s1.rm === 17 && s1.boia === 17 && !pg.app && !pg.layer, 'toque longo num ícone entra na edição (sem abrir o app): "Concluído", marcas de tirar, ícones boiando', s1);
  ok('T4', pg.pages === 3 && pg.dots === 3, 'em edição surge uma página vazia no fim, para onde levar ícones', pg);
  const small = await p.evaluate(`(${smallTargets})(44)`);
  const bx = await p.evaluate(boxes);
  ok('T5', small.length === 0, 'em edição, todos os alvos com 44 px ou mais', small.join(' '));
  ok('T6', bx.bordered.length === 0 && bx.surfaces.every(s => ['#dock', 'i.rm', '#b-done', 'i'].includes(s)), 'em edição no celular: nenhuma borda, nenhuma caixa nova', bx);
  await p.keyboard.press('Escape'); await W(p, 300);
  const pg2 = await p.evaluate(() => document.querySelectorAll('#pages .pg').length);
  ok('T7', !(await editing(p)) && pg2 === 2, 'Esc sai e a página vazia some');
  // papel de parede
  await p.mouse.move(195, 250); await p.mouse.down(); await p.waitForTimeout(650); await p.mouse.up(); await W(p, 400);
  ok('T8', await editing(p) && await p.evaluate(() => !document.querySelector('#layers .ly:not(.out)')), 'toque longo no papel de parede também entra (e não abre busca nem gaveta)');
  await p.click('#b-done'); await W(p, 300);
  // voltar do aparelho
  await enterM(p);
  await p.evaluate(() => history.back()); await W(p, 400);
  ok('T9', !(await editing(p)), 'o voltar do aparelho sai da edição');
  // busca
  await p.click('[data-sys="buscar"]'); await W(p, 400); await p.keyboard.type('editar'); await W(p, 250); await p.keyboard.press('Enter'); await W(p, 400);
  ok('T10', await editing(p), 'no celular a busca também aceita "editar"');
  // em edição, puxar para cima não abre a gaveta
  await p.mouse.move(195, 300); await p.mouse.down(); await p.mouse.move(195, 150, { steps: 5 }); await p.mouse.up(); await W(p, 400);
  ok('T11', await p.evaluate(() => !document.querySelector('#layers .ly:not(.out)')), 'em edição, os gestos de puxar a tela não disparam');
  await p.context().close();
});

group('m-mover', async browser => {
  const p = await open(browser, Mo);
  // toque longo e arrasto num gesto só
  await drag(p, '#pages [data-app="seerr"]', '#pages [data-app="vaultwarden"]', { press: 650, dx: 26 });
  const pg1 = await pagesNow(p);
  ok('U1', await editing(p) && pg1[0] === 'kavita vaultwarden seerr tocando @midia @arquivos @ferramentas @downloads', 'segurar e arrastar num gesto só: entra na edição e já reordena', pg1[0]);
  // app para dentro de uma stack
  await drag(p, '#pages [data-app="tocando"]', '#pages [data-stack="ferramentas"]', { dwell: 650 });
  const s2 = await saved(p);
  ok('U2', !s2.m.pages[0].includes('tocando') && s2.m.stacks.ferramentas.items.at(-1) === 'tocando', 'arrastar um app para cima de uma stack põe o app nela', s2.m.stacks.ferramentas.items.join());
  // app sobre app: stack nova no lugar
  let mid = null;
  await drag(p, '#pages [data-app="kavita"]', '#pages [data-app="seerr"]', { dwell: 750, before: async () => { mid = await p.evaluate(() => !!document.querySelector('#pages .join[data-app="seerr"]')); } });
  await settle(p);
  const s3 = await saved(p), key = (s3.m.pages[0].find(x => /^@g\d+$/.test(x)) || '').slice(1);
  const st = await p.evaluate(() => ({ open: !!document.querySelector('#layers .ly:not(.out) .pop'), val: (document.querySelector('.pop .stn') || {}).value, h: Math.round((document.querySelector('.pop .stn') || document.body).getBoundingClientRect().height) }));
  ok('U3', mid && key && s3.m.stacks[key].items.join() === 'seerr,kavita' && s3.m.pages[0].join(' ') === `vaultwarden @${key} @midia @arquivos @ferramentas @downloads`, 'soltar um app sobre outro cria a stack nova no lugar do que estava parado', s3.m.pages[0].join(' '));
  ok('U4', st.open && st.val === 'Novo grupo' && st.h >= 44, 'a stack nova abre com o nome editável (campo de 44 px)', st);
  // renomear
  await p.click('.pop .stn'); await p.keyboard.press('Control+a'); await p.keyboard.type('Sofá'); await p.keyboard.press('Enter'); await W(p, 400);
  const nm = await p.evaluate(k => document.querySelector(`#pages [data-stack="${k}"] .nm`).textContent, key);
  ok('U5', nm === 'Sofá' && (await saved(p)).m.stacks[key].n === 'Sofá', 'renomear a stack no celular: o nome novo aparece sob o ícone', nm);
  const small = await p.evaluate(`(${smallTargets})(44)`);
  ok('U6', small.length === 0, 'stack aberta em edição: alvos com 44 px ou mais', small.join(' '));
  // tirar da stack para a página
  await drag(p, '.pop [data-app="kavita"]', '#pages [data-app="vaultwarden"]', { dx: -28 });
  const s6 = await saved(p);
  ok('U7', s6.m.pages[0][0] === 'kavita' && s6.m.stacks[key].items.join() === 'seerr', 'arrastar para fora do balão tira o app da stack e põe na página', s6.m.pages[0].join(' '));
  // dock cheio recusa; com vaga aceita; e de volta
  await drag(p, '#pages [data-app="vaultwarden"]', '#dock [data-app="pastas"]', { dx: -20 });
  const tFull = await toastNow(p), s7 = await saved(p);
  ok('U8', /O dock está cheio/.test(tFull) && s7.m.dock.join() === 'plex,pastas,hermes' && s7.m.pages[0].includes('vaultwarden'), 'dock do celular com 3 apps recusa o quarto e avisa; o ícone volta ao lugar', tFull);
  await drag(p, '#dock [data-app="hermes"]', '#pages [data-app="vaultwarden"]', { dx: 28 });
  const s8 = await saved(p);
  await drag(p, '#pages [data-app="vaultwarden"]', '#dock [data-app="plex"]', { dx: -20, via: '#dock [data-sys="buscar"]' });
  const s9 = await saved(p);
  ok('U9', s8.m.dock.join() === 'plex,pastas' && s8.m.pages[0].includes('hermes') && s9.m.dock.join() === 'vaultwarden,plex,pastas' && !s9.m.pages[0].includes('vaultwarden'), 'do dock para a página e da página para o dock', { dock: s9.m.dock, pg: s9.m.pages[0] });
  await drag(p, '#dock [data-app="pastas"]', '#dock [data-app="vaultwarden"]', { dx: -20 });
  ok('U10', (await saved(p)).m.dock.join() === 'pastas,vaultwarden,plex', 'reordenar dentro do dock do celular', (await saved(p)).m.dock.join());
  // entre páginas: encostar na borda vira a página
  const b0 = JSON.stringify((await saved(p)).m.pages[1]);
  await drag(p, '#pages [data-app="kavita"]', [195, 560], { via: [384, 520], viaWait: 950 });
  const s11 = await saved(p), idx = await p.evaluate(() => Math.round(document.querySelector('#pages').scrollLeft / 390));
  ok('U11', idx === 1 && s11.m.pages[1].includes('kavita') && !s11.m.pages[0].includes('kavita') && JSON.stringify(s11.m.pages[1]) !== b0, 'levar o ícone até a borda vira para a página 2; soltar lá muda o ícone de página', s11.m.pages[1].join(' '));
  await drag(p, '#pages [data-app="grafana"]', [195, 560], { via: [6, 520], viaWait: 950 });
  const s12 = await saved(p);
  ok('U12', s12.m.pages[0].includes('grafana') && !s12.m.pages[1].includes('grafana'), 'e da página 2 de volta para a 1', s12.m.pages[0].join(' '));
  // página nova
  await drag(p, '#pages [data-app="hermes"]', [195, 560], { via: [384, 520], viaWait: 950 });
  await drag(p, '#pages [data-app="terminal"]', [195, 500], { via: [384, 520], viaWait: 950 });
  const s13 = await saved(p), dots = await p.evaluate(() => document.querySelectorAll('#dots button').length);
  ok('U13', s13.m.pages.length === 3 && s13.m.pages[2].join() === 'terminal' && dots === 3, 'soltar na página vazia do fim cria a terceira página', s13.m.pages.map(x => x.length).join('/'));
  // persistência
  const dom = (await pagesNow(p)).filter(Boolean).join(' / ');
  await reload(p);
  const dom2 = (await pagesNow(p)).join(' / '), sg = await signs(p);
  ok('U14', dom2 === dom && !sg.edit && sg.rm === 0, 'recarregar mantém páginas, dock e stacks do celular, em repouso', dom2);
  const dsk = await p.evaluate(() => JSON.parse(localStorage.getItem('paapeos.arranjo')).d.dock.join());
  ok('U15', dsk === 'plex,forgejo,grafana,hermes', 'a arrumação do celular não mexe na do desktop (cada formato tem a sua)', dsk);
  await p.context().close();
});

group('m-tirar', async browser => {
  const p = await open(browser, Mo);
  await enterM(p);
  // toque a 18 px do centro da marca ainda conta (alvo de 44 px)
  const c = await p.evaluate(() => { const r = document.querySelector('#pages [data-app="vaultwarden"] .rm').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; });
  await p.mouse.click(c[0] - 13, c[1] - 13); await W(p, 450);
  const s1 = await saved(p), t1 = await toastNow(p);
  const tb = await p.evaluate(() => { const b = document.querySelector('#toast [data-undo]'); const r = b.getBoundingClientRect(); return [Math.round(r.width), Math.round(r.height)]; });
  ok('V1', !s1.m.pages[0].includes('vaultwarden') && /Vaultwarden saiu da tela/.test(t1) && tb[0] >= 44 && tb[1] >= 44, 'a marca de tirar aceita o toque numa área de 44 px; "Desfazer" também tem 44 px', { t1, tb });
  await p.click('#toast [data-undo]'); await W(p, 400);
  ok('V2', (await saved(p)).m.pages[0].includes('vaultwarden'), '"Desfazer" devolve');
  // tocar no ícone (fora da marca) não tira nem abre
  const a = await at(p, '#pages [data-app="kavita"]');
  await p.mouse.click(a[0] + 8, a[1] + 10); await W(p, 400);
  ok('V3', (await saved(p)) && (await pagesNow(p))[0].includes('kavita') && await p.evaluate(() => !document.querySelector('.mapp')), 'tocar no ícone em edição não tira nem abre o app');
  // tirar e trazer de volta pela gaveta
  const c2 = await p.evaluate(() => { const r = document.querySelector('#pages [data-app="kavita"] .rm').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; });
  await p.mouse.click(c2[0], c2[1]); await W(p, 450);
  await p.click('[data-sys="launcher"]'); await settle(p);
  const n = await p.evaluate(() => document.querySelectorAll('.lp .gi').length);
  await p.click('.lp [data-app="kavita"]'); await W(p, 500);
  const s3 = await saved(p);
  ok('V4', n === 28 && s3.m.pages[0].at(-1) === 'kavita' && await p.evaluate(() => !document.querySelector('.mapp') && !document.querySelector('#layers .ly:not(.out)')), 'o app tirado continua na gaveta; em edição, tocar nele traz de volta para a página', s3.m.pages[0].join(' '));
  // fora da edição: toque longo num app da gaveta já sai arrastando
  await p.click('#b-done'); await W(p, 300);
  await p.click('[data-sys="launcher"]'); await settle(p);
  await drag(p, '.lp [data-app="rede"]', async () => { await W(p, 600); return at(p, '#pages [data-stack="arquivos"]'); }, { press: 650, dwell: 650 }); // a tela recua enquanto a gaveta está aberta: mede o destino depois de ela fechar
  const s4 = await saved(p);
  ok('V5', await editing(p) && s4.m.stacks.arquivos.items.at(-1) === 'rede', 'toque longo num app da gaveta fecha a gaveta e leva o ícone para a tela (aqui, para dentro de uma stack)', s4.m.stacks.arquivos.items.join());
  // teclado no celular: mover entre páginas com as setas
  await p.focus('#pages [data-app="seerr"]'); await p.keyboard.press('Space'); await W(p, 200); await p.keyboard.press('ArrowDown'); await W(p, 450);
  const k = await p.evaluate(() => ({ idx: Math.round(document.querySelector('#pages').scrollLeft / 390), app: document.activeElement.dataset.app, say: document.querySelector('#say').textContent.trim() }));
  await p.keyboard.press('Space'); await W(p, 300);
  ok('V6', k.idx === 1 && k.app === 'seerr' && /^Página 2, posição 7 de 7\.$/.test(k.say) && (await saved(p)).m.pages[1].at(-1) === 'seerr', 'teclado no celular: com o item segurado, seta para baixo leva para a página 2', k);
  // restaurar o padrão pelo Ajustes do celular
  await p.click('#b-done'); await W(p, 300);
  await p.click('#pages [data-app="ajustes"]'); await settle(p); await p.click('[data-go="sec:aparencia"]'); await W(p, 300);
  const small = await p.evaluate(`(${smallTargets})(44)`);
  await p.click('[data-act="padrao"]'); await W(p, 400);
  const s6 = await saved(p);
  ok('V7', small.length === 0 && s6.m.pages.map(x => x.join(' ')).join(' / ') === 'seerr kavita vaultwarden tocando @midia @arquivos @ferramentas @downloads / forgejo grafana terminal ajustes @lab @monitor' && s6.m.dock.join() === 'plex,pastas,hermes', '"Restaurar organização padrão" no Ajustes do celular (alvos de 44 px) devolve as duas páginas de fábrica', small.join(' '));
  await p.context().close();
});

// toque de verdade (eventos de toque do navegador, não mouse)
group('m-toque', async browser => {
  const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, deviceScaleFactor: 1 });
  const p = await ctx.newPage();
  p.on('pageerror', e => errs.push('pageerror: ' + e.message));
  p.on('console', m => { if (m.type() === 'error') errs.push('console: ' + m.text()); });
  await p.goto('file:///w/index.html?rev=0&first=0&clock=09:41&v=m'); await W(p, 600);
  const cdp = await ctx.newCDPSession(p);
  const touch = (type, x, y) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x: Math.round(x), y: Math.round(y), id: 1 }] });
  const slide = async (x0, y0, x1, y1, n = 12, gap = 16) => { for (let i = 1; i <= n; i++) { await touch('touchMove', x0 + (x1 - x0) * i / n, y0 + (y1 - y0) * i / n); await p.waitForTimeout(gap); } };
  const scrollX = () => p.evaluate(() => Math.round(document.querySelector('#pages').scrollLeft));
  // 1) fora da edição, deslizar troca de página (prova que o toque rola a tela neste navegador)
  await touch('touchStart', 300, 300); await slide(300, 300, 60, 300, 10, 12); await touch('touchEnd'); await W(p, 900);
  const sx1 = await scrollX();
  ok('Y1', sx1 === 390, 'toque de verdade: deslizar troca de página normalmente', sx1);
  await touch('touchStart', 80, 300); await slide(80, 300, 330, 300, 10, 12); await touch('touchEnd'); await W(p, 900);
  // 2) toque longo num ícone + arrasto: entra na edição, move o ícone e a página não rola
  const a = await at(p, '#pages [data-app="seerr"]'), b = await at(p, '#pages [data-app="vaultwarden"]');
  await touch('touchStart', a[0], a[1]); await p.waitForTimeout(650);
  const mid = await p.evaluate(() => ({ edit: document.querySelector('#os').classList.contains('edit'), ghost: !!document.querySelector('.ghost') }));
  await slide(a[0], a[1], b[0] + 26, b[1], 14, 18); await p.waitForTimeout(450); await touch('touchMove', b[0] + 27, b[1] + 1); await p.waitForTimeout(250);
  const sxMid = await scrollX();
  await touch('touchEnd'); await W(p, 600);
  const pg = await pagesNow(p);
  ok('Y2', mid.edit && mid.ghost, 'toque de verdade: segurar um ícone entra na edição e levanta o ícone', mid);
  ok('Y3', sxMid === 0 && pg[0].startsWith('kavita vaultwarden seerr tocando') && await p.evaluate(() => !document.querySelector('.mapp')), 'toque de verdade: o arrasto move o ícone, a página não rola junto e o app não abre', { sxMid, pg: pg[0] });
  // 3) em edição, deslizar no papel de parede ainda troca de página
  await touch('touchStart', 300, 250); await slide(300, 250, 60, 250, 10, 12); await touch('touchEnd'); await W(p, 900);
  const y4 = { sx: await scrollX(), edit: await editing(p) };
  ok('Y4', y4.sx === 390 && y4.edit, 'em edição, deslizar no vazio continua trocando de página', y4);
  await touch('touchStart', 80, 250); await slide(80, 250, 330, 250, 10, 12); await touch('touchEnd'); await W(p, 900);
  // 4) em edição: tocar na marca tira; tocar na stack abre
  const c = await p.evaluate(() => { const r = document.querySelector('#pages [data-app="tocando"] .rm').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; });
  await p.touchscreen.tap(c[0], c[1]); await W(p, 450);
  ok('Y5', !(await saved(p)).m.pages[0].includes('tocando'), 'toque de verdade na marca "−" tira o app da tela');
  const d = await at(p, '#pages [data-stack="midia"]');
  await p.touchscreen.tap(d[0], d[1] + 6); await settle(p);
  ok('Y6', await p.evaluate(() => !!document.querySelector('.st-midia .pop .stn')), 'toque de verdade numa stack em edição abre o balão com o nome editável');
  // 5) arrasto com toque de dentro do balão para a página (segura um instante e arrasta)
  const e = await at(p, '.pop [data-app="kavita"]'), f = await at(p, '#pages [data-app="vaultwarden"]');
  await touch('touchStart', e[0], e[1]); await p.waitForTimeout(260); await slide(e[0], e[1], f[0] - 28, f[1], 14, 18); await p.waitForTimeout(450); await touch('touchMove', f[0] - 27, f[1] + 1); await p.waitForTimeout(250); await touch('touchEnd'); await W(p, 600);
  const s5 = await saved(p);
  ok('Y7', s5.m.pages[0].includes('kavita') && !s5.m.stacks.midia.items.includes('kavita'), 'toque de verdade: arrastar para fora do balão tira o app da stack', s5.m.pages[0].join(' '));
  await ctx.close();
});

(async () => {
  const browser = await chromium.launch();
  for (const [name, fn] of Object.entries(G)) {
    if (only && !only.test(name)) continue;
    try { await fn(browser); } catch (e) { ok('ERRO ' + name, false, 'o grupo parou no meio', e.message.split('\n').slice(0, 3).join(' ~ ')); }
  }
  if (!only) ok('Z9', errs.length === 0, 'nenhum erro de página, de console nem pedido de rede durante os testes de edição', [...new Set(errs)].join(' | '));
  else if (errs.length) console.log('ERROS:', [...new Set(errs)].join(' | '));
  await browser.close();
  console.log(`\nTOTAL ${out.length} verificações, ${fails} falha(s)`);
  process.exit(fails ? 1 : 0);
})();
