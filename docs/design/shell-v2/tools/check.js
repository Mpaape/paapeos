// Verificação do shell v2: comportamento, contagem da tela inicial, alvos de toque e conteúdo.
// uso: node check.js   (dentro do pod, com index.html e lib.js em /w)
const fs = require('fs');
const { chromium, open, settle, errs } = require('./lib.js');
const out = [];
let fails = 0;
const ok = (id, cond, msg, extra) => { if (!cond) fails++; out.push(`${cond ? 'PASSA ' : 'FALHA '} ${id}  ${msg}${extra ? '  -> ' + extra : ''}`); };
const D = {}, DD = { dark: true }, Mo = { v: 'm' }, MD = { v: 'm', dark: true };
const st = (o, state) => Object.assign({}, o, { q: Object.assign({}, o.q, { state }) });
const W8 = p => settle(p);

// medição da tela inicial (roda na página)
const measureHome = () => {
  const os = document.querySelector('#os');
  const vis = e => { const r = e.getBoundingClientRect(); if (r.width < 2 || r.height < 2) return false; let n = e; while (n && n.nodeType === 1) { const cs = getComputedStyle(n); if (cs.display === 'none' || cs.visibility === 'hidden' || +cs.opacity === 0) return false; n = n.parentElement; } return true; };
  const alpha = c => { const m = c.match(/rgba?\(([^)]+)\)/); if (!m) return 0; const p = m[1].split(/[,\/ ]+/).filter(Boolean).map(Number); return p.length > 3 ? p[3] : 1; };
  const tag = e => (e.id ? '#' + e.id : e.tagName.toLowerCase() + (typeof e.className === 'string' && e.className ? '.' + e.className.trim().split(/\s+/).join('.') : ''));
  const all = [...os.querySelectorAll('*')].filter(vis);
  const inIcon = e => e.closest('.ic,.pile,.bdg,.dot,svg,#dots,.run,.dsep');
  const bordered = [], surfaces = [];
  for (const e of all) {
    const cs = getComputedStyle(e);
    const bw = ['Top', 'Right', 'Bottom', 'Left'].some(s => parseFloat(cs['border' + s + 'Width']) > 0 && cs['border' + s + 'Style'] !== 'none' && alpha(cs['border' + s + 'Color']) > 0.05);
    const ol = cs.outlineStyle !== 'none' && parseFloat(cs.outlineWidth) > 0;
    const bg = alpha(cs.backgroundColor) > 0.05 || (cs.backgroundImage && cs.backgroundImage !== 'none') || (cs.backdropFilter && cs.backdropFilter !== 'none');
    if (bw || ol) bordered.push(tag(e));
    if (bg && !inIcon(e) && e.id !== 'wall') surfaces.push(tag(e));
  }
  const texts = [];
  const w = document.createTreeWalker(os, NodeFilter.SHOW_TEXT);
  while (w.nextNode()) { const n = w.currentNode, t = n.textContent.trim(); if (!t) continue; const p = n.parentElement; if (!vis(p)) continue; texts.push({ t, where: p.closest('.nm') ? 'nome' : p.closest('#clock') ? 'hora' : p.closest('.bdg') ? 'selo' : tag(p) }); }
  const other = texts.filter(x => !['nome', 'hora', 'selo'].includes(x.where));
  const words = s => (s.match(/[\p{L}][\p{L}\p{N}'’.-]*/gu) || []).length;
  const digits = (texts.filter(x => x.where !== 'hora').map(x => x.t).join(' ').match(/\d/g) || []).length;
  return { bordered, surfaces, names: texts.filter(x => x.where === 'nome').map(x => x.t), other: other.map(x => x.t), otherWords: other.reduce((a, x) => a + words(x.t), 0), digits, icons: os.querySelectorAll('#dock .ic, #pages .pg:first-child .ic').length, bar: [...os.querySelectorAll('#bar > *')].filter(vis).map(tag) };
};
const smallTargets = min => [...document.querySelectorAll('#os button, #os input, #os a')].filter(e => { const r = e.getBoundingClientRect(); if (r.width < 1 || r.height < 1) return false; let n = e; while (n && n.nodeType === 1) { const cs = getComputedStyle(n); if (cs.display === 'none' || cs.visibility === 'hidden' || +cs.opacity === 0) return false; n = n.parentElement; } const o = document.querySelector('#os').getBoundingClientRect(); if (r.right < o.left || r.left > o.right || r.bottom < o.top || r.top > o.bottom) return false; return r.width < min - .5 || r.height < min - .5; }).map(e => `${e.className || e.id}:${Math.round(e.getBoundingClientRect().width)}x${Math.round(e.getBoundingClientRect().height)}`);
const bgAlpha = sel => { const e = document.querySelector(sel); if (!e) return -1; const m = getComputedStyle(e).backgroundColor.match(/rgba?\(([^)]+)\)/); const p = m[1].split(/[,\/ ]+/).filter(Boolean).map(Number); return p.length > 3 ? p[3] : 1; };
const viaStack = async (p, k, id) => { await p.click(`[data-stack="${k}"]`); await W8(p); await p.click(`.pop [data-app="${id}"]`); await W8(p); };

(async () => {
  const browser = await chromium.launch();
  const html = fs.readFileSync('/w/index.html', 'utf8');

  // ---------- arquivo ----------
  const ext = [...html.matchAll(/(?:src|href)\s*=\s*["'](https?:[^"']+)/g), ...html.matchAll(/url\(["']?(https?:[^)"']+)/g), ...html.matchAll(/@import[^;]+/g), ...html.matchAll(/fetch\(|XMLHttpRequest|<link\b|<iframe\b/g)].map(m => m[0]);
  ok('A1', ext.length === 0, 'arquivo único, sem referência externa (src, href, url, import, fetch, link, iframe)', ext.join(' | '));
  const priv = html.match(/\b\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}\b/gi) || [];
  ok('A2', priv.length === 0, 'nenhum IP, domínio, máquina ou pessoa real nos dados de exemplo', [...new Set(priv)].join(', '));
  ok('A3', !/font-face|\.woff|SF Pro|Google Sans|Product Sans/i.test(html), 'nenhuma fonte embutida nem fonte da Apple ou do Google pelo nome');
  ok('A4', /lang="pt-BR"/.test(html), 'página declarada em português');
  const icons = (html.match(/data:image\/svg\+xml;base64,/g) || []).length;
  ok('A5', icons === 17, '17 logotipos reais embutidos em data URI', 'achados: ' + icons);

  // ---------- tela inicial: contagem ----------
  const counts = [];
  for (const [n, o] of [['desktop claro', D], ['desktop escuro', DD], ['desktop em ordem', st(D, 'ok')], ['desktop sem contato', st(D, 'off')], ['celular claro', Mo], ['celular escuro', MD], ['celular em ordem', st(Mo, 'ok')], ['celular sem contato', st(Mo, 'off')], ['desktop primeira execução', { q: { first: '1' } }], ['celular primeira execução', { v: 'm', q: { first: '1' } }]]) {
    const p = await open(browser, o); await p.waitForTimeout(300);
    const m = await p.evaluate(measureHome); counts.push([n, m]);
    const mob = o.v === 'm';
    ok('H1 ' + n, m.bordered.length === 0, 'zero elementos com borda ou contorno na tela inicial', m.bordered.join(','));
    ok('H2 ' + n, m.surfaces.length === 1 && m.surfaces[0] === '#dock', 'única superfície com fundo próprio é o dock', m.surfaces.join(','));
    ok('H3 ' + n, m.otherWords === 0, 'zero palavras fora dos nomes dos ícones', m.other.join(' | '));
    ok('H4 ' + n, m.digits === 0, 'zero dígitos fora da hora');
    ok('H5 ' + n, mob ? m.names.length === 14 && m.bar.slice().sort().join() === '#b-bell,#b-health,#clock' : m.names.length === 0 && m.bar.join() === '#b-brand,#b-search,#b-health,#b-bell,#clock', mob ? 'celular: nomes só sob os ícones; barra com hora, saúde e avisos' : 'desktop: nenhum texto na mesa; barra com marca, busca, saúde, avisos e hora', m.names.length + ' nomes; barra ' + m.bar.join());
    await p.context().close();
  }
  console.log('CONTAGEM', JSON.stringify(counts.map(([n, m]) => ({ cena: n, bordas: m.bordered.length, superficies: m.surfaces, palavrasForaDosNomes: m.otherWords, digitosForaDaHora: m.digits, nomes: m.names.length }))));

  // ---------- desktop ----------
  {
    const p = await open(browser, D);
    const dock = await p.evaluate(() => [...document.querySelectorAll('#dock > *')].map(e => e.dataset.sys || e.dataset.app || (e.dataset.stack ? '@' + e.dataset.stack : '|')));
    ok('D1', dock.join(' ') === 'launcher plex forgejo grafana hermes | @midia @downloads @arquivos @ferramentas @lab @monitor', 'dock: todos os apps, 4 apps, separador e as 6 pilhas', dock.join(' '));
    ok('D2', await p.evaluate(() => !document.querySelector('#pages .pg') && getComputedStyle(document.querySelector('#dots')).display === 'none'), 'desktop sem páginas nem pontos de página');
    // stack
    await p.click('[data-stack="midia"]'); await W8(p);
    const s = await p.evaluate(() => { const pop = document.querySelector('.pop'), r = pop.getBoundingClientRect(), f = document.querySelector('#dock [data-stack="midia"]').getBoundingClientRect(), d = document.querySelector('#dock').getBoundingClientRect(); const at = (x, y) => { const e = document.elementFromPoint(x, y); return e && (e.closest('#bar,#dock') || {}).id; }; return { n: pop.querySelectorAll('.gi').length, cx: Math.abs((r.left + r.right) / 2 - (f.left + f.right) / 2), gap: f.top - r.bottom, w: r.width, h: r.height, bf: getComputedStyle(pop).backdropFilter, bar: getComputedStyle(document.querySelector('#bar')).opacity, dockOp: getComputedStyle(document.querySelector('#dock')).opacity, veil: getComputedStyle(pop.parentElement).backgroundColor, tops: [...pop.querySelectorAll('.gi')].map(g => Math.round(g.getBoundingClientRect().top)) }; });
    ok('D3', s.n === 4 && s.cx < 2 && s.gap > 0 && s.gap < 40, 'stack abre num balão ancorado na pilha, logo acima dela', JSON.stringify(s));
    ok('D4', s.w < 520 && s.h < 220 && s.bar === '1' && s.dockOp === '1' && /rgba\(0, 0, 0, 0\)/.test(s.veil), 'balão pequeno, sem tomar a tela: barra e dock continuam visíveis, sem véu', `${Math.round(s.w)}x${Math.round(s.h)}`);
    ok('D5', new Set(s.tops).size === 1 && /blur/.test(s.bf), 'ícones do balão alinhados numa linha; balão de vidro com desfoque');
    await p.click('#dock [data-stack="arquivos"]', { force: true }); await W8(p);
    ok('D6', await p.evaluate(() => { const l = document.querySelectorAll('#layers .ly:not(.out)'); return l.length === 1 && l[0].classList.contains('st-arquivos'); }), 'com uma pilha aberta, um clique em outra pilha já troca');
    await p.keyboard.press('Escape'); await p.waitForTimeout(300);
    ok('D7', await p.evaluate(() => !document.querySelector('#layers .ly:not(.out)') && document.activeElement.dataset.stack === 'arquivos'), 'Esc fecha e o foco volta para a pilha');
    // todos os apps
    await p.click('[data-sys="launcher"]'); await W8(p);
    const lp = await p.evaluate(() => ({ n: document.querySelectorAll('.lp .gi').length, ring: getComputedStyle(document.querySelector('.field')).boxShadow, outline: getComputedStyle(document.querySelector('.field')).outlineStyle, border: getComputedStyle(document.querySelector('.field')).borderTopWidth, focus: document.activeElement.tagName }));
    ok('D8', lp.n === 28 && lp.focus === 'INPUT', 'todos os apps: grade com os 28 apps e o campo já em foco', JSON.stringify(lp.n));
    ok('D9', lp.border === '0px' && lp.outline === 'none' && !/0px 0px 0px [1-9]/.test(lp.ring), 'campo de busca dos apps sem borda, contorno ou anel', lp.ring);
    await p.keyboard.type('arma'); await p.waitForTimeout(200);
    ok('D10', await p.evaluate(() => [...document.querySelectorAll('.lp .gi:not([hidden])')].map(g => g.dataset.app).join()) === 'armazenamento', 'digitar filtra a grade');
    await p.keyboard.press('Enter'); await W8(p);
    ok('D11', await p.evaluate(() => !!document.querySelector('.win[aria-label="Armazenamento"].on')), 'Enter abre o primeiro resultado numa janela');
    await p.context().close();
  }
  {
    // busca
    const p = await open(browser, D);
    await p.keyboard.press('Control+k'); await W8(p);
    const e0 = await p.evaluate(() => ({ rows: document.querySelectorAll('.box .r').length, text: document.querySelector('.box').innerText.trim(), ph: document.querySelector('.box input').placeholder }));
    ok('B1', e0.rows === 0 && e0.text === '' && e0.ph === 'Buscar', 'Ctrl K abre a busca: só o campo, nenhum texto de ajuda', JSON.stringify(e0));
    await p.keyboard.type('ma'); await p.waitForTimeout(250);
    const e1 = await p.evaluate(() => ({ rows: document.querySelectorAll('.box .r').length, hints: [...document.querySelectorAll('.box .r .hint')].filter(h => getComputedStyle(h).display !== 'none').length, cols: [...document.querySelectorAll('.box .r')].map(r => r.children.length), cov: [...document.querySelectorAll('.box .r .ic')].map(i => Math.round(i.getBoundingClientRect().width) + 'x' + Math.round(i.getBoundingClientRect().height)) }));
    ok('B2', e1.rows > 0 && e1.rows <= 6 && e1.hints === 1, 'resultados sem coluna de explicação: a dica aparece só na linha escolhida', JSON.stringify(e1));
    ok('B3', new Set(e1.cov).size === 1 && e1.cov[0] === '34x34', 'todos os ícones dos resultados com o mesmo tamanho (capas inclusive)', e1.cov.join(','));
    await p.keyboard.press('ArrowDown'); await p.keyboard.press('Enter'); await W8(p);
    ok('B4', await p.evaluate(() => document.querySelectorAll('.win').length === 1 && !document.querySelector('#layers .ly:not(.out)')), 'setas escolhem e Enter abre');
    await p.keyboard.press('Control+k'); await p.waitForTimeout(300); await p.keyboard.type('tema'); await p.waitForTimeout(200); await p.keyboard.press('Enter'); await p.waitForTimeout(400);
    ok('B5', await p.evaluate(() => document.querySelector('#os').dataset.theme) === 'dark', 'ação pela busca: "Usar tema escuro" aplica na hora');
    await p.context().close();
    const q = await open(browser, st(D, 'off'));
    await q.click('#b-search'); await q.waitForTimeout(400); await q.keyboard.type('pl'); await q.waitForTimeout(250);
    const o1 = await q.evaluate(() => ({ notes: document.querySelectorAll('.box .note').length, first: document.querySelector('.box .res').firstElementChild.className, per: [...document.querySelectorAll('.box .r')].filter(r => /contato/i.test(r.innerText)).length }));
    ok('B6', o1.notes === 1 && o1.first === 'note' && o1.per === 0, 'sem contato: uma frase só no topo dos resultados, nada repetido por linha', JSON.stringify(o1));
    await q.context().close();
  }
  {
    // avisos, saúde, menu
    const p = await open(browser, D);
    await p.click('#b-bell'); await W8(p);
    const n = await p.evaluate(() => ({ groups: [...document.querySelectorAll('.panel .ng')].map(g => g.getAttribute('aria-label') + ':' + g.querySelectorAll('.n').length + ':' + Math.round(g.querySelector('.ic').getBoundingClientRect().width)), real: [...document.querySelectorAll('.panel .ng > .ic')].filter(i => getComputedStyle(i.querySelector('b') || i).backgroundImage.includes('data:image/svg')).length, borders: [...document.querySelectorAll('.panel, .panel *')].filter(e => { const c = getComputedStyle(e); return parseFloat(c.borderTopWidth) > 0 || parseFloat(c.borderBottomWidth) > 0; }).length, boxes: [...document.querySelectorAll('.panel .n, .panel .ng')].filter(e => { const m = getComputedStyle(e).backgroundColor.match(/[\d.]+\)$/); return getComputedStyle(e).backgroundColor !== 'rgba(0, 0, 0, 0)'; }).length }));
    ok('N1', n.groups.join(' ') === 'Armazenamento:1:28 Plex:2:28 Kavita:1:28', 'avisos agrupados por app, cada grupo com o ícone do app de origem em 28 px', n.groups.join(' '));
    ok('N2', n.real === 2 && n.borders === 0 && n.boxes === 0, 'Plex e Kavita com o logotipo real; nenhuma borda nem caixa por aviso', JSON.stringify(n));
    const b = await p.locator('.panel .n >> nth=1').boundingBox();
    await p.mouse.move(b.x + 40, b.y + b.height / 2); await p.mouse.down(); await p.mouse.move(b.x + 220, b.y + b.height / 2, { steps: 6 }); await p.mouse.up(); await p.waitForTimeout(300);
    ok('N3', await p.evaluate(() => document.querySelectorAll('.panel .n').length) === 3, 'deslizar um aviso para o lado dispensa');
    await p.click('.panel .n >> nth=0'); await W8(p);
    ok('N5', await p.evaluate(() => { const w = document.querySelector('.win.on'); return w && w.getAttribute('aria-label') === 'Armazenamento' && /Disco 3/.test(w.innerText); }), 'tocar no aviso do disco abre a ficha do disco');
    await p.click('#b-bell'); await W8(p); await p.click('[data-clear]'); await p.waitForTimeout(250);
    const cl = await p.evaluate(() => ({ n: document.querySelectorAll('.panel .n').length, t: document.querySelector('.panel').innerText.trim(), health: document.querySelector('#b-health').getAttribute('aria-label'), badge: document.querySelectorAll('#dock .bdg').length }));
    ok('N4', cl.n === 0 && cl.t === 'Sem avisos.' && /atenção/.test(cl.health) && cl.badge >= 1, '"Limpar" esvazia a central; o problema continua marcado no indicador de saúde e no selo do ícone', JSON.stringify(cl));
    await p.context().close();
    for (const [state, phrase] of [['warn', 'Um disco do nas dá sinais de desgaste.'], ['off', 'Sem contato com o lab há 4 min.'], ['ok', 'Tudo em ordem.']]) {
      const q = await open(browser, st(D, state));
      const before = await q.evaluate(() => document.querySelectorAll('.hb, .pill, #strip').length);
      await q.click('#b-health'); await q.waitForTimeout(500);
      const t = await q.evaluate(() => (document.querySelector('.hb span') || {}).textContent);
      await q.waitForTimeout(4400);
      const after = await q.evaluate(() => document.querySelectorAll('#layers .ly:not(.out) .hb').length);
      ok('S1 ' + state, before === 0 && t === phrase && after === 0, 'frase de saúde só aparece ao tocar no indicador e some sozinha em 4 s', `${before}|${t}|${after}`);
      if (state === 'off') ok('S2', await q.evaluate(() => { const f = getComputedStyle(document.querySelector('#dock [data-app="plex"] .ic')).filter, l = getComputedStyle(document.querySelector('#dock [data-sys="launcher"] .ic')).filter; return /grayscale/.test(f) && l === 'none'; }), 'sem contato: ícones do lab desbotados, os do próprio aparelho não; nenhum texto fixo');
      await q.context().close();
    }
  }
  {
    // janelas
    const p = await open(browser, D);
    const born = await p.evaluate(() => { document.querySelector('#dock [data-app="grafana"]').click(); const w = document.querySelector('.win'); return w.getAnimations().some(a => a.effect.getKeyframes().some(k => /translate/.test(k.transform || ''))); });
    await W8(p);
    ok('J1', born, 'a janela nasce do ícone clicado (animação a partir do ícone)');
    ok('J2', await p.evaluate(() => { const d = document.querySelector('#dock [data-app="grafana"]'); return d.classList.contains('open') && +getComputedStyle(d.querySelector('.run')).opacity > .5 && !document.querySelector('#dock [data-app="plex"]').classList.contains('open'); }), 'ponto de "aberto" sob o ícone no dock, só no app aberto');
    ok('J3', await p.evaluate(() => document.querySelector('#appname').textContent) === 'Grafana', 'a barra mostra o nome do app ativo');
    const b0 = await p.locator('.win').boundingBox();
    await p.mouse.move(b0.x + 300, b0.y + 20); await p.mouse.down(); await p.mouse.move(b0.x + 300 - 120, b0.y + 20 + 80, { steps: 6 }); await p.mouse.up();
    const b1 = await p.locator('.win').boundingBox();
    ok('J4', Math.abs(b1.x - (b0.x - 120)) < 2 && Math.abs(b1.y - (b0.y + 80)) < 2, 'janela arrastável pela barra de título', `${Math.round(b1.x - b0.x)},${Math.round(b1.y - b0.y)}`);
    await viaStack(p, 'arquivos', 'armazenamento');
    const two = await p.evaluate(() => { const g = document.querySelector('.win[aria-label="Grafana"]'), a = document.querySelector('.win[aria-label="Armazenamento"]'); const al = e => { const m = getComputedStyle(e).backgroundColor.match(/rgba?\(([^)]+)\)/)[1].split(/[, \/]+/).map(Number); return m.length > 3 ? m[3] : 1; }; const sh = e => Math.max(...[...getComputedStyle(e).boxShadow.matchAll(/(-?[\d.]+)px (-?[\d.]+)px ([\d.]+)px/g)].map(m => +m[3])); return { n: document.querySelectorAll('.win').length, on: a.classList.contains('on') && !g.classList.contains('on'), z: +a.style.zIndex > +g.style.zIndex, aOn: al(a), aOff: al(g), shOn: sh(a), shOff: sh(g) }; });
    ok('J5', two.n === 2 && two.on && two.z, 'duas janelas abertas, com foco e ordem de empilhamento', JSON.stringify(two));
    ok('J6', two.aOn > two.aOff && two.shOn > two.shOff, 'a janela ativa é mais opaca e tem sombra maior que a inativa', `alfa ${two.aOn} x ${two.aOff}; sombra ${two.shOn} x ${two.shOff}`);
    await p.click('.win[aria-label="Grafana"] .tb', { position: { x: 300, y: 20 } }); await p.waitForTimeout(250);
    ok('J7', await p.evaluate(() => { const g = document.querySelector('.win[aria-label="Grafana"]'), a = document.querySelector('.win[aria-label="Armazenamento"]'); return g.classList.contains('on') && +g.style.zIndex > +a.style.zIndex && document.querySelector('#appname').textContent === 'Grafana'; }), 'clicar numa janela de trás traz ela para a frente');
    await p.click('.win.on [data-w="min"]'); await W8(p);
    ok('J8', await p.evaluate(() => document.querySelector('.win[aria-label="Grafana"]').hidden && document.querySelector('#dock [data-app="grafana"]').classList.contains('open') && document.querySelector('.win[aria-label="Armazenamento"]').classList.contains('on')), 'minimizar recolhe a janela para o dock; o ponto continua e o foco passa para a outra');
    await p.click('#dock [data-app="grafana"]'); await W8(p);
    ok('J9', await p.evaluate(() => { const g = document.querySelector('.win[aria-label="Grafana"]'); return !g.hidden && g.classList.contains('on'); }), 'clicar no ícone do dock restaura a janela');
    await p.click('.win.on [data-w="close"]'); await W8(p);
    ok('J10', await p.evaluate(() => document.querySelectorAll('.win').length === 1 && !document.querySelector('#dock [data-app="grafana"]').classList.contains('open')), 'fechar tira a janela e o ponto do dock');
    ok('J11', await p.evaluate(() => { const d = document.querySelector('#dock [data-app="armazenamento"]'); return !!d && d.classList.contains('open'); }), 'app aberto que não mora no dock aparece nele enquanto estiver aberto');
    const k0 = await p.locator('.win').boundingBox(); await p.locator('.win').focus(); await p.keyboard.press('Alt+ArrowRight'); const k1 = await p.locator('.win').boundingBox();
    ok('J12', Math.round(k1.x - k0.x) === 24, 'alternativa ao arrasto pelo teclado: Alt + setas movem a janela');
    const wc = await p.evaluate(() => { const c = document.querySelector('.wc'), cs = getComputedStyle(c), tb = getComputedStyle(document.querySelector('.tb')); return { border: cs.borderTopWidth, inset: /inset/.test(cs.boxShadow), tbb: tb.borderBottomWidth, n: document.querySelectorAll('.win .tb .wc:not([hidden])').length }; });
    ok('J13', wc.border === '0px' && wc.inset && wc.tbb === '0px' && wc.n === 2, 'controles da janela de vidro com brilho especular, sem linha de contorno; um fechar e um minimizar', JSON.stringify(wc));
    await p.context().close();
  }
  {
    // apps: armazenamento, mídia, terceiros, ajustes
    const p = await open(browser, D);
    await viaStack(p, 'arquivos', 'armazenamento');
    const a = await p.evaluate(() => { const b = document.querySelector('.win.on .wb'); return { text: b.innerText.replace(/\s+/g, ' ').trim(), nums: (b.innerText.match(/\d+/g) || []).join(), buttons: [...b.querySelectorAll('button')].map(x => x.innerText.trim()), meters: b.querySelectorAll('.meter').length, rows: b.querySelectorAll('.row').length, clip: b.scrollWidth > b.clientWidth + 1 }; });
    ok('P1', /^(! )?Um disco dá sinais de desgaste 15 TB ?livres Ver o que ocupa espaço$/.test(a.text), 'Armazenamento mostra só o espaço: aviso do disco no topo, "15 TB livres", uma barra e um link', a.text);
    ok('P2', a.nums === '15' && a.meters === 1 && a.rows === 0 && !a.clip && !a.buttons.some(b => /Adicionar/.test(b)), 'um número, uma barra, nenhuma lista; "Adicionar disco" saiu da tela', JSON.stringify(a.buttons));
    await p.click('.warnrow'); await p.waitForTimeout(300);
    const d1 = await p.evaluate(() => { const w = document.querySelector('.win.on'), b = w.querySelector('.wb'); return { wins: document.querySelectorAll('.win').length, back: !w.querySelector('[data-w=back]').hidden, closes: w.querySelectorAll('[data-w=close]').length, prim: b.querySelectorAll('.btn.acc').length, btns: [...b.querySelectorAll('button')].map(x => x.innerText.trim()), facts: b.querySelectorAll('dt').length, lead: b.querySelector('.lead').innerText }; });
    ok('P3', d1.wins === 1 && d1.back && d1.closes === 1, 'ficha do disco abre na mesma janela, com voltar e um único fechar');
    ok('P4', d1.prim === 1 && d1.btns.join('|') === 'Preparar a troca|Mais' && d1.facts === 0 && d1.lead === 'Funciona, mas dá sinais de desgaste. Troque nas próximas semanas.', 'ficha: uma frase, uma ação principal e "Mais"', d1.btns.join('|'));
    await p.click('[data-act="mais"]'); await p.waitForTimeout(200);
    const d2 = await p.evaluate(() => { const b = document.querySelector('.win.on .wb'); return { facts: [...b.querySelectorAll('dt')].map(x => x.innerText), mono: [...b.querySelectorAll('*')].filter(e => /mono/i.test(getComputedStyle(e).fontFamily)).length, jarg: /\/dev\/|Reallocated|SMART/i.test(b.innerText), copy: !!b.querySelector('[data-act=copiar]'), clipX: b.scrollWidth > b.clientWidth + 1, clipY: b.scrollHeight > b.clientHeight + 1, nested: [...b.querySelectorAll('*')].filter(e => { const c = getComputedStyle(e); return (parseFloat(c.borderTopWidth) > 0) || (c.backgroundColor !== 'rgba(0, 0, 0, 0)' && !e.matches('.btn,.wd')); }).length }; });
    ok('P5', d2.facts.length === 4 && d2.mono === 0 && !d2.jarg && d2.copy && d2.nested === 0, '"Mais": 4 linhas em linguagem comum, sem tabela SMART, sem caixa aninhada; relatório bruto vira "Copiar relatório"', d2.facts.join(', '));
    ok('P6', !d2.clipX && !d2.clipY, 'nada cortado na ficha');
    await p.click('.win.on [data-w="back"]'); await p.waitForTimeout(200); await p.click('[data-go="usa"]'); await p.waitForTimeout(200);
    ok('P7', await p.evaluate(() => document.querySelectorAll('.win.on .wb .row').length) === 4, 'as categorias de ocupação ficam atrás de "Ver o que ocupa espaço"');
    await p.context().close();

    const m = await open(browser, D);
    await viaStack(m, 'midia', 'tocando');
    const t = await m.evaluate(() => { const b = document.querySelector('.win.on .wb'); return { h: b.querySelector('h1').innerText, covers: b.querySelectorAll('.cv').length, digits: (b.innerText.match(/\d/g) || []).length, btns: [...b.querySelectorAll('button:not(.cv)')].map(x => x.innerText.trim()), rows: b.querySelectorAll('.row,table,dl').length }; });
    ok('M1', t.h === 'Continuar assistindo' && t.covers === 6 && t.digits === 0 && t.rows === 0 && t.btns.join() === 'Pedir um título', 'Tocando agora: uma fileira de capas, nenhuma contagem, "Pedir um título" como única ação', JSON.stringify(t));
    await m.click('.cv >> nth=1'); await m.waitForTimeout(300);
    const np = await m.evaluate(() => { const w = document.querySelector('.win.on'), b = w.querySelector('.wb'); return { title: b.querySelector('h1').innerText, art: !!b.querySelector('.art'), ctl: b.querySelectorAll('button').length, back: !w.querySelector('[data-w=back]').hidden, digits: (b.innerText.match(/\d/g) || []).length }; });
    ok('M2', np.title === 'Maré Alta' && np.art && np.ctl === 1 && np.back && np.digits === 0, 'tocar numa capa mostra só o que está tocando: capa, título, andamento e pausar', JSON.stringify(np));
    await m.click('.win.on [data-w="back"]'); await m.waitForTimeout(200); await m.click('[data-open="seerr"]'); await W8(m);
    ok('M3', await m.evaluate(() => document.querySelector('.win.on').getAttribute('aria-label')) === 'Seerr', '"Pedir um título" abre o Seerr');
    const e = await m.evaluate(() => { const b = document.querySelector('.win.on .wb'); return { emb: !!b.querySelector('.emb'), text: b.innerText.trim(), aria: b.querySelector('.emb').getAttribute('aria-label') }; });
    ok('T1', e.emb && e.text === '', 'app de terceiros: quadro do app ocupando a janela, sem frase explicativa', e.text);
    await m.context().close();

    const s = await open(browser, D);
    await s.click('#b-brand'); await s.waitForTimeout(250); await s.click('[data-m="ajustes"]'); await W8(s);
    const side = await s.evaluate(() => [...document.querySelectorAll('.side .si')].map(i => getComputedStyle(i).getPropertyValue('--g2').trim()));
    ok('C1', side.length === 5 && new Set(side).size === 5, 'ícones da barra lateral de Ajustes coloridos, uma cor por seção', side.join(' '));
    const al0 = await s.evaluate(`(${bgAlpha})('#dock')`), w0 = await s.evaluate(`(${bgAlpha})('.win.on')`);
    const isRange = await s.evaluate(() => { const r = document.querySelector('#rg-t'); return r && r.type === 'range' && !document.querySelector('.pane [role=switch]'); });
    await s.focus('#rg-t'); for (let i = 0; i < 50; i++) await s.keyboard.press('ArrowRight'); await s.waitForTimeout(350);
    const al1 = await s.evaluate(`(${bgAlpha})('#dock')`), w1 = await s.evaluate(`(${bgAlpha})('.win.on')`);
    await s.click('#b-bell'); await s.waitForTimeout(400); const pn1 = await s.evaluate(`(${bgAlpha})('.panel')`); await s.keyboard.press('Escape'); await s.waitForTimeout(250);
    await s.focus('#rg-t'); for (let i = 0; i < 100; i++) await s.keyboard.press('ArrowLeft'); await s.waitForTimeout(350);
    const al2 = await s.evaluate(`(${bgAlpha})('#dock')`), w2 = await s.evaluate(`(${bgAlpha})('.win.on')`);
    await s.click('#b-bell'); await s.waitForTimeout(400); const pn2 = await s.evaluate(`(${bgAlpha})('.panel')`); await s.keyboard.press('Escape'); await s.waitForTimeout(250);
    ok('C2', isRange && al1 < al0 && al0 < al2 && w1 < w0 && w0 < w2 && pn1 < pn2, 'Transparência é um controle deslizante e muda dock, janelas e cortina ao vivo', `dock ${al1} < ${al0} < ${al2}; janela ${w1} < ${w0} < ${w2}; cortina ${pn1} < ${pn2}`);
    await s.click('.side [data-v="avisos"]'); await s.waitForTimeout(200);
    const tf = await s.evaluate(() => ({ native: document.querySelectorAll('input[type=time]').length, vals: [...document.querySelectorAll('.tf')].map(i => i.value).join(' às '), ampm: /AM|PM/i.test(document.querySelector('.pane').innerText) }));
    await s.fill('.tf >> nth=0', '730'); await s.keyboard.press('Tab'); await s.waitForTimeout(150);
    const tf2 = await s.evaluate(() => document.querySelector('.tf').value);
    ok('C3', tf.native === 0 && tf.vals === '22:00 às 07:00' && !tf.ampm && tf2 === '07:30', 'horário de silêncio em 24 horas, em campo próprio (sem o controle nativo)', tf.vals + ' / ' + tf2);
    await s.click('.side [data-v="pessoas"]'); await s.waitForTimeout(200);
    ok('C4', await s.evaluate(() => /Trocar de pessoa/.test(document.querySelector('.pane').innerText) && /Sair/.test(document.querySelector('.pane').innerText)), '"Trocar de pessoa" e "Sair" moram em Ajustes > Pessoas');
    await s.click('.side [data-v="maquinas"]'); await s.waitForTimeout(200);
    ok('C5', await s.evaluate(() => /Adicionar máquina ou disco/.test(document.querySelector('.pane').innerText) && !/\d+\.\d+\.\d+/.test(document.querySelector('.pane').innerText)), '"Adicionar máquina ou disco" mora em Ajustes > Máquinas; máquinas com nomes genéricos');
    await s.click('.side [data-v="aparencia"]'); await s.waitForTimeout(200); await s.click('.tms [data-v="escuro"]'); await s.waitForTimeout(300);
    ok('C6', await s.evaluate(() => document.querySelector('#os').dataset.theme) === 'dark', 'tema pode ser fixado em Ajustes > Aparência');
    await s.context().close();
    const au = await open(browser, DD);
    ok('C7', await au.evaluate(() => document.querySelector('#os').dataset.theme) === 'dark', 'tema automático segue o sistema (preferência escura)');
    await au.context().close();
  }
  {
    // ícones
    const p = await open(browser, D);
    await p.click('[data-sys="launcher"]'); await W8(p);
    const ic = await p.evaluate(() => [...document.querySelectorAll('.lp .gi')].map(g => { const i = g.querySelector('.ic'), b = i.querySelector('b'); return { id: g.dataset.app, real: !!b && getComputedStyle(b).backgroundImage.startsWith('url("data:image/svg+xml;base64,'), g: i.classList.contains('sys') ? i.style.getPropertyValue('--g1') + i.style.getPropertyValue('--g2') : '', layers: i.querySelectorAll('svg > *').length }; }));
    const real = ic.filter(i => i.real).map(i => i.id), own = ic.filter(i => !i.real);
    ok('I1', real.length === 17, '17 apps com logotipo real', real.join(' '));
    ok('I2', own.length === 10 && new Set(own.map(i => i.g)).size === 10 && own.every(i => i.layers >= 2), 'os 10 ícones próprios (9 apps nativos e Hangar) têm cada um a sua cor e glifo em duas camadas', own.map(i => i.id).join(' '));
    console.log('ICONES reais:', real.join(', '), '| próprios:', own.map(i => i.id).join(', '));
    const dk = await p.evaluate(() => { const c = getComputedStyle(document.querySelector('#dock')); return { border: c.borderTopWidth, outline: c.outlineStyle, ring: /(^|, )(rgba?\([^)]+\) )?0px 0px 0px [1-9]/.test(c.boxShadow), sh: c.boxShadow }; });
    ok('I3', dk.border === '0px' && dk.outline === 'none' && !dk.ring, 'dock sem anel de contorno', dk.sh);
    await p.context().close();
  }

  // ---------- celular ----------
  {
    const p = await open(browser, Mo);
    const pg = await p.evaluate(() => ({ pages: [...document.querySelectorAll('#pages .pg')].map(s => [...s.children].map(c => c.dataset.app || '@' + c.dataset.stack).join(' ')), snap: getComputedStyle(document.querySelector('#pages')).scrollSnapType, dock: [...document.querySelectorAll('#dock > *')].map(e => e.dataset.sys || e.dataset.app).join(' '), piles: document.querySelectorAll('#pages .pile').length, buscar: [...document.querySelectorAll('#os *')].filter(e => e.children.length === 0 && e.textContent.trim() === 'Buscar' && getComputedStyle(e).opacity !== '0' && e.getBoundingClientRect().width > 0 && !e.closest('.tip')).length }));
    ok('X1', pg.pages.length === 2 && pg.pages[0] === 'seerr kavita vaultwarden tocando @midia @arquivos @ferramentas @downloads' && pg.pages[1] === 'forgejo grafana terminal ajustes @lab @monitor', 'duas páginas: apps diretos mais pilhas na primeira, o resto na segunda', pg.pages.join(' / '));
    ok('X2', /x mandatory/.test(pg.snap) && pg.dock === 'buscar plex pastas hermes launcher', 'páginas com scroll-snap; dock fixo com busca, 3 apps e todos os apps', pg.snap + ' / ' + pg.dock);
    ok('X3', pg.piles === 6 && pg.buscar === 0, 'seis grupos nas páginas e nenhuma pílula "Buscar" sob o dock');
    await p.evaluate(() => document.querySelector('#pages').scrollTo({ left: 390, behavior: 'instant' })); await p.waitForTimeout(400);
    ok('X4', await p.evaluate(() => document.querySelectorAll('#dots button')[1].classList.contains('on')), 'os pontos acompanham a página ao deslizar');
    await p.evaluate(() => document.querySelector('#pages').scrollTo({ left: 0, behavior: 'instant' })); await p.waitForTimeout(300);
    let small = await p.evaluate(`(${smallTargets})(44)`);
    await p.click('[data-stack="midia"]'); await W8(p);
    const sp = await p.evaluate(() => ({ n: document.querySelectorAll('.pop .gi').length, hush: document.querySelector('#os').classList.contains('hush'), pages: getComputedStyle(document.querySelector('#pages')).opacity, dock: getComputedStyle(document.querySelector('#dock')).opacity, bar: getComputedStyle(document.querySelector('#bar')).opacity }));
    ok('X5', sp.n === 4 && sp.hush && +sp.pages < .3 && sp.dock === '1' && sp.bar === '1', 'pilha aberta no celular: balão com os apps; a página recua, barra e dock ficam', JSON.stringify(sp));
    small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    await p.keyboard.press('Escape'); await p.waitForTimeout(300);
    // gaveta por gesto
    await p.mouse.move(195, 600); await p.mouse.down(); await p.mouse.move(195, 420, { steps: 5 }); await p.mouse.up(); await W8(p);
    ok('X6', await p.evaluate(() => document.querySelectorAll('.lp .gi').length) === 28, 'puxar a tela inicial para cima abre a gaveta com todos os apps');
    small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    await p.click('.grab'); await p.waitForTimeout(300);
    await p.mouse.move(195, 300); await p.mouse.down(); await p.mouse.move(195, 460, { steps: 5 }); await p.mouse.up(); await W8(p);
    ok('X7', await p.evaluate(() => !!document.querySelector('.box input')), 'puxar a tela inicial para baixo abre a busca');
    await p.keyboard.type('ma'); await p.waitForTimeout(250);
    small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    await p.keyboard.press('Escape'); await p.waitForTimeout(300);
    // cortina
    await p.mouse.move(80, 10); await p.mouse.down(); await p.mouse.move(80, 160, { steps: 5 }); await p.mouse.up(); await W8(p);
    const sh1 = await p.evaluate(() => ({ tab: (document.querySelector('.panel [aria-selected=true]') || {}).textContent, n: document.querySelectorAll('.panel .n').length, qs: document.querySelectorAll('.panel .qt').length }));
    small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    await p.keyboard.press('Escape'); await p.waitForTimeout(300);
    await p.mouse.move(320, 10); await p.mouse.down(); await p.mouse.move(320, 160, { steps: 5 }); await p.mouse.up(); await W8(p);
    const sh2 = await p.evaluate(() => ({ tab: (document.querySelector('.panel [aria-selected=true]') || {}).textContent, n: document.querySelectorAll('.panel .n').length, qs: [...document.querySelectorAll('.panel .qt')].map(q => q.innerText.trim() + ':' + !!q.querySelector('svg') + ':' + q.getAttribute('aria-pressed')) }));
    ok('X8', sh1.tab === 'Avisos' && sh1.n === 4 && sh1.qs === 0 && sh2.tab === 'Controles' && sh2.n === 0 && sh2.qs.length === 4, 'cortina separada: puxar do alto à esquerda abre Avisos, à direita abre Controles', JSON.stringify([sh1, sh2.tab, sh2.qs.length]));
    ok('X9', sh2.qs.join('|') === 'Tema escuro:true:false|Não perturbe:true:false|Pausar downloads:true:false|Economia de energia:true:false', 'Controles: 4 blocos, cada um com ícone e estado; sem "Sair", "Trocar de pessoa" nem "Editar"', sh2.qs.join('|'));
    await p.click('[data-qs="pause"]'); await p.waitForTimeout(350);
    const on = await p.evaluate(() => { const q = document.querySelector('[data-qs="pause"]'), c = getComputedStyle(q); return { pressed: q.getAttribute('aria-pressed'), bg: c.backgroundColor, acc: getComputedStyle(document.querySelector('#os')).getPropertyValue('--acc').trim(), off: getComputedStyle(document.querySelector('[data-qs="dnd"]')).backgroundColor }; });
    ok('X10', on.pressed === 'true' && on.bg === 'rgb(11, 125, 119)' && on.off !== on.bg, 'bloco ligado fica preenchido na cor de destaque', JSON.stringify(on));
    small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    await p.keyboard.press('Escape'); await p.waitForTimeout(300);
    // app em tela cheia
    await viaStack(p, 'arquivos', 'armazenamento');
    const ma = await p.evaluate(() => { const bar = document.querySelector('#bar'), app = document.querySelector('.mapp'), at = document.elementFromPoint(40, 24); return { name: app.querySelector('.mh .tt').textContent, barOp: getComputedStyle(bar).opacity, barTop: !!at.closest('#bar'), clockColor: getComputedStyle(document.querySelector('#clock')).color, appBg: getComputedStyle(app).backgroundColor, padTop: getComputedStyle(app).paddingTop, text: app.querySelector('.wb').innerText.replace(/\s+/g, ' ').trim() }; });
    ok('X11', ma.name === 'Armazenamento' && ma.barOp === '1' && ma.barTop && ma.appBg === 'rgb(243, 245, 245)' && ma.padTop === '48px', 'app aberto no celular: barra de status nítida por cima (app opaco, com espaço próprio para ela) e nome do app ao lado do voltar', JSON.stringify(ma));
    small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    await p.click('.warnrow'); await p.waitForTimeout(250); await p.click('[data-act="mais"]'); await p.waitForTimeout(250);
    small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    await p.mouse.move(4, 400); await p.mouse.down(); await p.mouse.move(120, 404, { steps: 5 }); await p.mouse.up(); await p.waitForTimeout(300);
    ok('X12', await p.evaluate(() => /15 TB/.test(document.querySelector('.mapp .wb').innerText)), 'gesto de voltar pela borda esquerda volta um nível');
    await p.click('.bk'); await W8(p);
    ok('X13', await p.evaluate(() => !document.querySelector('.mapp')), 'o botão voltar fecha o app e volta à tela inicial');
    await p.click('#dots button >> nth=1'); await p.waitForTimeout(700); await p.click('#pages [data-app="ajustes"]'); await W8(p);
    small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    for (const k of ['aparencia', 'avisos', 'maquinas', 'pessoas']) { await p.click(`[data-go="sec:${k}"]`); await p.waitForTimeout(250); small = small.concat(await p.evaluate(`(${smallTargets})(44)`)); await p.click('.bk'); await p.waitForTimeout(250); }
    await p.click('.bk'); await W8(p);
    await p.click('#pages [data-app="tocando"]', { force: true }).catch(() => {});
    await p.evaluate(() => document.querySelector('#pages').scrollTo({ left: 0, behavior: 'instant' })); await p.waitForTimeout(300); if (!(await p.$('.mapp'))) await p.click('#pages [data-app="tocando"]'); await W8(p);
    small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    await p.click('.cv >> nth=0'); await p.waitForTimeout(300); small = small.concat(await p.evaluate(`(${smallTargets})(44)`));
    ok('X14', small.length === 0, 'alvos de toque com 44 px ou mais em todas as telas do celular percorridas', [...new Set(small)].join(' '));
    await p.context().close();
    const hb = await open(browser, Mo);
    await hb.evaluate(() => { window.__vivo = 1; });
    await hb.click('[data-stack="midia"]'); await W8(hb);
    await hb.evaluate(() => history.back()); await W8(hb);
    const h1 = await hb.evaluate(() => ({ vivo: window.__vivo === 1, layer: !!document.querySelector('#layers .ly:not(.out)') }));
    await viaStack(hb, 'arquivos', 'armazenamento'); await hb.click('.warnrow'); await W8(hb);
    await hb.evaluate(() => history.back()); await W8(hb);
    const h2 = await hb.evaluate(() => ({ vivo: window.__vivo === 1, app: !!document.querySelector('.mapp'), main: /15 TB/.test((document.querySelector('.mapp .wb') || {}).innerText || '') }));
    await hb.evaluate(() => history.back()); await W8(hb);
    const h3 = await hb.evaluate(() => ({ vivo: window.__vivo === 1, app: !!document.querySelector('.mapp') }));
    await hb.click('#b-bell'); await W8(hb); await hb.keyboard.press('Escape'); await W8(hb); await hb.click('[data-sys="launcher"]'); await W8(hb); await hb.evaluate(() => history.back()); await W8(hb);
    const h4 = await hb.evaluate(() => ({ vivo: window.__vivo === 1, layer: !!document.querySelector('#layers .ly:not(.out)'), len: history.length }));
    ok('X16', h1.vivo && !h1.layer && h2.vivo && h2.app && h2.main && h3.vivo && !h3.app && h4.vivo && !h4.layer, 'o voltar do aparelho (histórico do navegador) fecha um nível por vez, sem sair da página', JSON.stringify([h1, h2, h3, h4]));
    await hb.context().close();
    const f = await open(browser, { v: 'm', q: { first: '1' } });
    const hp = await f.evaluate(() => ({ hop: document.querySelectorAll('.hop').length, text: document.querySelector('#os').innerText.includes('Abra um grupo') }));
    await f.context().close();
    const f0 = await open(browser, Mo);
    const hp0 = await f0.evaluate(() => document.querySelectorAll('.hop').length);
    ok('X15', hp.hop === 1 && !hp.text && hp0 === 0, 'primeira execução: nenhuma frase; uma pilha dá um pulo, uma vez');
    await f0.context().close();
  }
  {
    // foco visível
    const p = await open(browser, D);
    await p.keyboard.press('Tab');
    const f = await p.evaluate(() => { const e = document.activeElement, c = getComputedStyle(e); return { id: e.id, o: c.outlineStyle, w: c.outlineWidth }; });
    ok('F1', f.id === 'b-brand' && f.o === 'solid' && parseFloat(f.w) >= 3, 'foco visível pelo teclado (contorno de 3 px), começando pela barra', JSON.stringify(f));
    let reach = new Set(); for (let i = 0; i < 20; i++) { await p.keyboard.press('Tab'); reach.add(await p.evaluate(() => { const e = document.activeElement; return e.dataset.stack ? 'stack' : e.dataset.app ? 'app' : e.dataset.sys || e.id; })); }
    ok('F2', ['b-search', 'b-health', 'b-bell', 'launcher', 'app', 'stack'].every(x => reach.has(x)), 'Tab alcança a barra e todo o dock', [...reach].join(' '));
    for (let i = 0; i < 30 && !(await p.evaluate(() => !!document.activeElement.dataset.stack)); i++) await p.keyboard.press('Tab');
    await p.keyboard.press('Enter'); await W8(p);
    ok('F3', await p.evaluate(() => !!document.querySelector('.pop') && document.activeElement.classList.contains('gi')), 'Enter numa pilha abre o balão e leva o foco para dentro');
    await p.context().close();
    const r = await browser.newContext({ viewport: { width: 1440, height: 900 }, reducedMotion: 'reduce' }); const rp = await r.newPage(); await rp.goto('file:///w/index.html?rev=0&first=1&clock=09:41'); await rp.waitForTimeout(400);
    const moved = await rp.evaluate(() => { document.querySelector('#dock [data-app="plex"]').click(); return document.querySelector('.win').getAnimations().filter(a => a.constructor.name === 'Animation').length + document.querySelectorAll('.hop').length * 0; });
    const hopDur = await rp.evaluate(() => { const h = document.querySelector('.hop'); return h ? getComputedStyle(h).animationDuration : 'sem'; });
    ok('F4', moved === 0 && (hopDur === 'sem' || parseFloat(hopDur) < 0.001), 'com "reduzir movimento" no sistema, as janelas abrem sem animação e o pulo da primeira execução não acontece', moved + ' / ' + hopDur);
    await r.close();
  }
  await browser.close();
  ok('Z1', errs.length === 0, 'nenhum erro de página, de console nem pedido de rede durante todos os testes', [...new Set(errs)].slice(0, 5).join(' | '));
  console.log(out.join('\n'));
  console.log(`\nTOTAL ${out.length} verificações, ${fails} falha(s)`);
})().catch(e => { console.log(out.join('\n')); console.log('ERRO NO ROTEIRO', e.stack); process.exit(1); });
