// Contraste AA medido nos pixels: cor do texto (com a opacidade herdada) contra o fundo real por baixo dele.
// uso: node contrast.js
const { chromium, open } = require('./lib.js');
// uso: node contrast.js [regex] -> mede só as cenas cujo nome casa
const FILTER = process.argv[2] ? new RegExp(process.argv[2]) : null;
const HIDE = '#os *{color:transparent!important;text-shadow:none!important;-webkit-text-fill-color:transparent!important;caret-color:transparent!important}#os *::placeholder{color:transparent!important}#os .bdg,#os .wd{background:var(--warn)!important}';
const collect = () => {
  const os = document.querySelector('#os'), R = os.getBoundingClientRect(), out = [];
  const vis = e => { const r = e.getBoundingClientRect(); if (!r.width || !r.height) return 0; let n = e, o = 1; while (n && n.nodeType === 1) { const cs = getComputedStyle(n); if (cs.display === 'none' || cs.visibility === 'hidden') return 0; o *= +cs.opacity; n = n.parentElement; } return o; };
  const rgba = c => { const k = c.match(/^color\(srgb ([^)]+)\)/); if (k) { const q = k[1].split(/[\/ ]+/).filter(Boolean).map(Number); return [q[0] * 255, q[1] * 255, q[2] * 255, q.length > 3 ? q[3] : 1]; } const m = c.match(/rgba?\(([^)]+)\)/); if (!m) return null; const p = m[1].split(/[,\/ ]+/).filter(Boolean).map(Number); return [p[0], p[1], p[2], p.length > 3 ? p[3] : 1]; };
  const push = (p, r, t, color) => {
    const o = vis(p); if (o < 0.05) return;
    if (r.width < 3 || r.height < 3 || r.right > R.right + 1 || r.left < R.left - 1 || r.bottom > R.bottom + 1 || r.top < R.top - 1) return;
    const pts = [[r.left + r.width / 2, r.top + r.height / 2], [r.left + 1, r.top + 1], [r.right - 1, r.top + 1], [r.left + 1, r.bottom - 1], [r.right - 1, r.bottom - 1]]; for (const [px, py] of pts) { const top = document.elementFromPoint(px, py); if (top && !(top === p || p.contains(top) || top.contains(p))) return; }
    const cs = getComputedStyle(p), c = rgba(color || cs.color); if (!c) { (window.__bad = window.__bad || []).push((color || cs.color) + ' em "' + t.slice(0, 20) + '"'); return; }
    out.push({ t: t.slice(0, 28), x: Math.floor(r.left), y: Math.floor(r.top), w: Math.ceil(r.width), h: Math.ceil(r.height), c: [c[0], c[1], c[2]], a: c[3] * o, fs: parseFloat(cs.fontSize), fw: +cs.fontWeight || 400, sel: (p.id ? '#' + p.id : p.tagName.toLowerCase() + '.' + String(p.className).split(' ')[0]) });
  };
  const tw = document.createTreeWalker(os, NodeFilter.SHOW_TEXT);
  while (tw.nextNode()) {
    const n = tw.currentNode, p = n.parentElement; if (!n.nodeValue.trim() || p.closest('svg') || p.closest('.term')) continue;
    const rg = document.createRange(); rg.selectNodeContents(n);
    for (const r of rg.getClientRects()) push(p, r, n.nodeValue.trim());
  }
  os.querySelectorAll('input[type=text],input:not([type])').forEach(i => { const r = i.getBoundingClientRect(), cs = getComputedStyle(i); const pad = { left: r.left + 2, right: Math.min(r.right, r.left + 90), top: r.top + r.height / 2 - 8, bottom: r.top + r.height / 2 + 8 }; pad.width = pad.right - pad.left; pad.height = 16; push(i, pad, i.value ? 'campo: ' + i.value : 'dica: ' + i.placeholder, i.value ? cs.color : getComputedStyle(i, '::placeholder').color); });
  return out;
};
const sampler = async (helper, b64, targets) => helper.evaluate(async ({ b64, targets }) => {
  const img = new Image(); img.src = 'data:image/png;base64,' + b64; await img.decode();
  const cv = document.createElement('canvas'); cv.width = img.width; cv.height = img.height; const cx = cv.getContext('2d', { willReadFrequently: true }); cx.drawImage(img, 0, 0);
  const lin = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); };
  const L = (r, g, b) => 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
  return targets.map(t => {
    const d = cx.getImageData(Math.max(0, t.x), Math.max(0, t.y), Math.max(1, t.w), Math.max(1, t.h)).data, rs = [];
    for (let i = 0; i < d.length; i += 4 * 3) { const r = t.c[0] * t.a + d[i] * (1 - t.a), g = t.c[1] * t.a + d[i + 1] * (1 - t.a), b = t.c[2] * t.a + d[i + 2] * (1 - t.a); const a = L(r, g, b), k = L(d[i], d[i + 1], d[i + 2]); rs.push((Math.max(a, k) + 0.05) / (Math.min(a, k) + 0.05)); }
    rs.sort((x, y) => x - y);
    return { min: rs[0], p5: rs[Math.floor(rs.length * 0.05)], med: rs[Math.floor(rs.length / 2)] };
  });
}, { b64, targets });

(async () => {
  const b = await chromium.launch();
  const helper = await (await b.newContext()).newPage(); await helper.goto('about:blank');
  let total = 0, failT = 0; const lines = [];
  const measure = async (p, scene) => {
    await p.waitForTimeout(650);
    const targets = await p.evaluate(collect); const bad = await p.evaluate(() => window.__bad || []); if (bad.length) { lines.push(`FALHA ${scene}: cor não lida: ${[...new Set(bad)].slice(0, 4).join('; ')}`); failT += bad.length; } if (!targets.length) { lines.push(`${scene}: sem texto`); return; }
    const stl = await p.addStyleTag({ content: HIDE }); await p.waitForTimeout(80);
    const buf = await p.screenshot(); await stl.evaluate(e => e.remove());
    const r = await sampler(helper, buf.toString('base64'), targets);
    const items = targets.map((t, i) => ({ ...t, ...r[i], need: (t.fs >= 24 || (t.fs >= 18.66 && t.fw >= 700)) ? 3 : 4.5 }));
    const inactive = items.filter(i => i.a < 0.9), live = items;
    const fail = live.filter(i => i.p5 < i.need), w = live.slice().sort((x, y) => x.p5 / x.need - y.p5 / y.need)[0];
    total += live.length; failT += fail.length;
    if (FILTER && process.env.LISTA) lines.push('      ' + live.map(i => `${i.t}=${i.p5.toFixed(1)}`).join(' | '));
    lines.push(`${fail.length ? 'FALHA' : 'ok   '} ${scene}: ${live.length} textos; pior ${w.sel} "${w.t}" ${w.p5.toFixed(2)}:1 (precisa ${w.need})` + (fail.length ? '\n      ' + fail.map(f => `${f.sel} "${f.t}" ${f.p5.toFixed(2)} (precisa ${f.need}; ${f.fs}px/${f.fw}; alfa ${f.a.toFixed(2)})`).join('\n      ') : ''));
  };
  const viaStack = async (p, k, id) => { await p.click(`[data-stack="${k}"]`); await p.waitForTimeout(600); await p.click(`.pop [data-app="${id}"]`); await p.waitForTimeout(650); };
  const setWall = (p, w) => p.evaluate(async w => { document.querySelector('#b-brand') && 0; }, w);
  for (const mobile of [false, true]) for (const tema of ['claro', 'escuro', 'cyberpunk']) {
    const dark = tema !== 'claro', q0 = tema === 'cyberpunk' ? { theme: tema } : {}, o = { v: mobile ? 'm' : 'd', dark, q: q0 }, tag = `${mobile ? 'celular' : 'desktop'} ${tema}`;
    const sc = async (name, fn, oo) => { if (FILTER && !FILTER.test(`${tag} · ${name}`)) return; const p = await open(b, Object.assign({}, o, oo, { q: Object.assign({}, q0, oo && oo.q) })); try { await fn(p); await p.mouse.move(mobile ? 195 : 720, mobile ? 300 : 60); await measure(p, `${tag} · ${name}`); } catch (e) { lines.push(`FALHA ${tag} · ${name}: roteiro quebrou: ${e.message.split('\n')[0]}`); failT++; } await p.context().close(); };
    const ajustes = async (p, sec) => { if (mobile) { await p.click('#dots button >> nth=1'); await p.waitForTimeout(700); await p.click('#pages [data-app="ajustes"]'); await p.waitForTimeout(600); await p.click(`[data-go="sec:${sec}"]`); } else { await p.click('#b-brand'); await p.waitForTimeout(200); await p.click('[data-m="ajustes"]'); await p.waitForTimeout(600); await p.click(`.side [data-v="${sec}"]`); } };
    const wall = async (p, w) => { await ajustes(p, 'aparencia'); await p.waitForTimeout(250); await p.click(`.wl[data-v="${w}"]`); await p.waitForTimeout(300); await p.evaluate(() => { const t = document.querySelector('#toast'); t.classList.remove('on', 'act'); t.textContent = ''; }); if (mobile) { await p.click('.bk'); await p.waitForTimeout(200); await p.click('.bk'); await p.waitForTimeout(500); await p.click('#dots button >> nth=0'); await p.waitForTimeout(600); } else { await p.click('.win.on [data-w="close"]'); await p.waitForTimeout(400); } };
    const PW = tema === 'cyberpunk' ? ['mare', 'bruma', 'horizonte', 'circuito', 'vidraca', 'orbita'] : ['duna', 'bruma', 'cidade', 'horizonte', 'circuito', 'vidraca', 'orbita'];
    await sc('inicial', async p => {});
    await sc('inicial em ordem', async p => {}, { q: { state: 'ok' } });
    await sc('inicial sem contato', async p => {}, { q: { state: 'off' } });
    for (const w of PW) await sc('inicial, papel ' + w, async p => { await wall(p, w); });
    if (mobile) await sc('página 2', async p => { await p.click('#dots button >> nth=1'); });
    if (mobile) for (const w of PW) await sc('página 2, papel ' + w, async p => { await wall(p, w); await p.click('#dots button >> nth=1'); });
    if (!mobile) await sc('nome ao passar no dock', async p => { await p.hover('[data-stack="arquivos"]'); await p.waitForTimeout(300); const t = await p.evaluate(collect); }, {});
    await sc('stack aberta', async p => { await p.click('[data-stack="midia"]'); });
    for (const w of PW) await sc('stack aberta, papel ' + w, async p => { await wall(p, w); await p.click('[data-stack="midia"]'); });
    await sc('todos os apps', async p => { await p.click('[data-sys="launcher"]'); });
    for (const w of PW) await sc('todos os apps, papel ' + w, async p => { await wall(p, w); await p.click('[data-sys="launcher"]'); });
    await sc('busca vazia', async p => { await p.click(mobile ? '[data-sys="buscar"]' : '#b-search'); });
    await sc('busca com resultados', async p => { await p.click(mobile ? '[data-sys="buscar"]' : '#b-search'); await p.keyboard.type('ma'); });
    await sc('busca sem resultado', async p => { await p.click(mobile ? '[data-sys="buscar"]' : '#b-search'); await p.keyboard.type('zzz'); });
    await sc('busca sem contato', async p => { await p.click(mobile ? '[data-sys="buscar"]' : '#b-search'); await p.keyboard.type('pl'); }, { q: { state: 'off' } });
    await sc('avisos', async p => { await p.click('#b-bell'); });
    if (mobile) await sc('controles', async p => { await p.click('#b-bell'); await p.click('[data-tab="controles"]'); await p.click('[data-qs="dnd"]'); });
    for (const stt of ['warn', 'ok', 'off']) await sc('frase de saúde ' + stt, async p => { await p.click('#b-health'); }, { q: { state: stt } });
    if (!mobile) await sc('menu do sistema', async p => { await p.click('#b-brand'); });
    await sc('Armazenamento', async p => { await viaStack(p, 'arquivos', 'armazenamento'); });
    await sc('ficha do disco com Mais', async p => { await viaStack(p, 'arquivos', 'armazenamento'); await p.click('.warnrow'); await p.click('[data-act="mais"]'); });
    await sc('o que ocupa espaço', async p => { await viaStack(p, 'arquivos', 'armazenamento'); await p.click('[data-go="usa"]'); });
    await sc('Tocando agora', async p => { if (mobile) await p.click('#pages [data-app="tocando"]'); else await viaStack(p, 'midia', 'tocando'); });
    await sc('tocando um título', async p => { if (mobile) await p.click('#pages [data-app="tocando"]'); else await viaStack(p, 'midia', 'tocando'); await p.waitForTimeout(500); await p.click('.cv >> nth=0'); });
    for (const s of ['aparencia', 'avisos', 'maquinas', 'pessoas', 'sobre']) await sc('Ajustes ' + s, async p => { await ajustes(p, s); });
    if (mobile) await sc('Ajustes lista', async p => { await p.click('#dots button >> nth=1'); await p.waitForTimeout(700); await p.click('#pages [data-app="ajustes"]'); });
    for (const a of ['maquinas', 'rede', 'tarefas']) await sc('app ' + a, async p => { await viaStack(p, 'lab', a); });
    await sc('app alertas', async p => { await viaStack(p, 'monitor', 'alertas'); });
    await sc('app pastas', async p => { if (mobile) await p.click('#dock [data-app="pastas"]'); else await viaStack(p, 'arquivos', 'pastas'); });
    await sc('app hangar', async p => { await viaStack(p, 'ferramentas', 'hangar'); });
    // temas
    const toTemas = async p => { await ajustes(p, 'aparencia'); await p.waitForTimeout(250); await p.click('[data-go="temas"]'); await p.waitForTimeout(250); };
    await sc('Temas', async p => { await toTemas(p); });
    await sc('Temas, editor', async p => { await toTemas(p); await p.click('[data-act="editar"]'); });
    await sc('Temas, editor, mais cores', async p => { await toTemas(p); await p.click('[data-act="editar"]'); await p.click('[data-act="maisCores"]'); await p.click('[data-v="cores.texto"]'); await p.waitForTimeout(200); await p.evaluate(() => { const w = document.querySelector('.win.on .wb, .mapp .wb'); w.scrollTop = w.scrollHeight; }); });
    await sc('Temas, aviso de contraste', async p => { await toTemas(p); await p.click('[data-act="editar"]'); await p.click('[data-act="maisCores"]'); await p.click('[data-v="cores.sobreDestaque"]'); await p.waitForTimeout(150); const c = await p.evaluate(() => getComputedStyle(document.querySelector('#os')).getPropertyValue('--acc').trim()); await p.fill('[data-hex]', c); await p.keyboard.press('Enter'); await p.waitForTimeout(200); await p.evaluate(() => { document.querySelector('.win.on .wb, .mapp .wb').scrollTop = 0; }); });
    await sc('toast ao criar cópia', async p => { await ajustes(p, 'aparencia'); await p.waitForTimeout(250); await p.click('.wl[data-v="bruma"]'); });
    // modo de edição
    const editar = async p => { if (mobile) { const bb = await p.locator('#pages [data-app="seerr"] .ic').boundingBox(); await p.mouse.move(bb.x + bb.width / 2, bb.y + bb.height / 2); await p.mouse.down(); await p.waitForTimeout(650); await p.mouse.up(); } else { await p.click('#dock [data-app="plex"]', { button: 'right' }); await p.waitForTimeout(300); await p.click('.cm [data-c="edit"]'); } await p.waitForTimeout(500); };
    await sc('edição', async p => { await editar(p); });
    for (const w of PW) await sc('edição, papel ' + w, async p => { await wall(p, w); await editar(p); });
    if (mobile) await sc('edição, página 2', async p => { await editar(p); await p.click('#dots button >> nth=1'); });
    await sc('edição, stack aberta com o nome editável', async p => { await editar(p); await p.click('[data-stack="downloads"]'); });
    for (const w of PW) await sc('edição, stack aberta, papel ' + w, async p => { await wall(p, w); await editar(p); await p.click('[data-stack="downloads"]'); });
    await sc('edição, tirar e desfazer', async p => { await editar(p); await p.focus(mobile ? '#pages [data-app="vaultwarden"]' : '#dock [data-app="grafana"]'); await p.keyboard.press('Delete'); await p.evaluate(() => document.activeElement.blur()); });
    for (const w of PW) await sc('edição, tirar e desfazer, papel ' + w, async p => { await wall(p, w); await editar(p); await p.focus(mobile ? '#pages [data-app="vaultwarden"]' : '#dock [data-app="grafana"]'); await p.keyboard.press('Delete'); await p.evaluate(() => document.activeElement.blur()); });
    await sc('edição, todos os apps', async p => { await editar(p); await p.click('[data-sys="launcher"]'); });
    await sc('busca editar', async p => { await p.click(mobile ? '[data-sys="buscar"]' : '#b-search'); await p.keyboard.type('editar'); });
    if (!mobile) await sc('menu do ícone', async p => { await p.click('#dock [data-app="grafana"]', { button: 'right' }); });
    if (!mobile) await sc('edição, menu da stack', async p => { await editar(p); await p.click('#dock [data-stack="arquivos"]', { button: 'right' }); });
    if (!mobile) for (const w of PW) await sc('edição, menu da stack, papel ' + w, async p => { await wall(p, w); await editar(p); await p.click('#dock [data-stack="arquivos"]', { button: 'right' }); });
    if (!mobile) {
      for (const [n, keys] of [['padrão', 0], ['transparência máxima', 50], ['transparência mínima', -50]]) {
        await sc(`duas janelas sobre app escuro, ${n}`, async p => {
          if (keys) { await p.click('#b-brand'); await p.waitForTimeout(200); await p.click('[data-m="ajustes"]'); await p.waitForTimeout(600); await p.focus('#rg-t'); for (let i = 0; i < Math.abs(keys); i++) await p.keyboard.press(keys > 0 ? 'ArrowRight' : 'ArrowLeft'); await p.click('.win.on [data-w="close"]'); await p.waitForTimeout(400); }
          await p.click('#dock [data-app="grafana"]'); await p.waitForTimeout(600);
          await viaStack(p, 'midia', 'tocando'); await viaStack(p, 'arquivos', 'armazenamento'); await p.click('.warnrow'); await p.click('[data-act="mais"]');
          const bb = await p.locator('.win[aria-label="Armazenamento"] .tt').boundingBox(); await p.mouse.move(bb.x + 40, bb.y + 10); await p.mouse.down(); await p.mouse.move(bb.x - 60, bb.y - 60, { steps: 6 }); await p.mouse.up();
        });
        await sc(`janela inativa inteira sobre app escuro, ${n}`, async p => {
          if (keys) { await p.click('#b-brand'); await p.waitForTimeout(200); await p.click('[data-m="ajustes"]'); await p.waitForTimeout(600); await p.focus('#rg-t'); for (let i = 0; i < Math.abs(keys); i++) await p.keyboard.press(keys > 0 ? 'ArrowRight' : 'ArrowLeft'); await p.click('.win.on [data-w="close"]'); await p.waitForTimeout(400); }
          await p.click('#dock [data-app="grafana"]'); await p.waitForTimeout(600);
          await viaStack(p, 'midia', 'tocando'); await viaStack(p, 'lab', 'rede');
          const bb = await p.locator('.win.on .tt').boundingBox(); await p.mouse.move(bb.x + 40, bb.y + 10); await p.mouse.down(); await p.mouse.move(bb.x + 640, bb.y + 420, { steps: 8 }); await p.mouse.up();
        });
        await sc(`stack e avisos sobre app escuro, ${n}`, async p => {
          if (keys) { await p.click('#b-brand'); await p.waitForTimeout(200); await p.click('[data-m="ajustes"]'); await p.waitForTimeout(600); await p.focus('#rg-t'); for (let i = 0; i < Math.abs(keys); i++) await p.keyboard.press(keys > 0 ? 'ArrowRight' : 'ArrowLeft'); await p.click('.win.on [data-w="close"]'); await p.waitForTimeout(400); }
          await p.click('#dock [data-app="grafana"]'); await p.waitForTimeout(600);
          const bb = await p.locator('.win .tt').boundingBox(); await p.mouse.move(bb.x + 40, bb.y + 10); await p.mouse.down(); await p.mouse.move(bb.x + 300, bb.y + 110, { steps: 6 }); await p.mouse.up();
          await p.click('#b-bell');
        });
      }
    }
  }
  await b.close();
  console.log(lines.join('\n'));
  console.log(`\nTOTAL ${total} textos medidos, ${failT} abaixo de AA`);
})().catch(e => { console.log('ERRO NO ROTEIRO', e.stack); process.exit(1); });
