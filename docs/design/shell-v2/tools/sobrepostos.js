// Nenhum ícone por cima de outro: mede os retângulos de todos os ícones visíveis em cada estado.
const { chromium, open, settle, errs } = require('./lib.js');
const medir = () => {
  const os = document.querySelector('#os');
  const vis = [...document.querySelectorAll('#os .ic')].filter(e => {
    if (e.closest('.ghost')) return false;
    const r = e.getBoundingClientRect();
    if (r.width < 2 || r.right <= 0 || r.bottom <= 0 || r.left >= innerWidth || r.top >= innerHeight) return false;
    for (let x = e; x && x !== os; x = x.parentElement) { const c = getComputedStyle(x); if (c.visibility === 'hidden' || c.display === 'none' || +c.opacity < .05) return false; }
    const t = document.elementsFromPoint((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    return t.length > 0;
  }).map(e => ({ r: e.getBoundingClientRect(), z: (e.closest('.ly,#dock,#pages,.win') || os), n: (e.closest('[data-app],[data-stack],[data-sys]') || { dataset: {} }).dataset }));
  const ruim = [];
  for (let i = 0; i < vis.length; i++) for (let j = i + 1; j < vis.length; j++) {
    const a = vis[i], b = vis[j]; if (a.z !== b.z) continue; // uma folha aberta cobre a tela de propósito
    const w = Math.min(a.r.right, b.r.right) - Math.max(a.r.left, b.r.left), h = Math.min(a.r.bottom, b.r.bottom) - Math.max(a.r.top, b.r.top);
    if (w > .5 && h > .5) ruim.push(JSON.stringify(a.n) + ' x ' + JSON.stringify(b.n) + ' ' + w.toFixed(1) + 'x' + h.toFixed(1));
  }
  return { n: vis.length, ruim };
};
(async () => {
  const browser = await chromium.launch(); let bad = 0, tot = 0;
  const caso = async (nome, o, fn) => {
    const p = await open(browser, o); tot++;
    try { await fn(p); await settle(p); const m = await p.evaluate(medir); const ok = m.n > 0 && !m.ruim.length; if (!ok) bad++; console.log(ok ? 'ok  ' : 'ERRO', nome, m.n + ' ícones', m.ruim.slice(0, 4).join(' | ')); }
    catch (e) { bad++; console.log('ERRO', nome, e.message.split('\n')[0]); }
    await p.context().close();
  };
  const D = {}, M = { v: 'm' }, nada = async () => {};
  const editar = async p => { await p.evaluate(() => { const e = document.querySelector('#dock [data-app], #pages [data-app]'); e.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 5, clientY: 5 })); }); await settle(p); const b = await p.$('text=/editar/i'); if (b) await b.click(); await p.waitForSelector('#os.edit', { timeout: 4000 }); };
  await caso('desktop', D, nada);
  await caso('desktop, mouse num grupo', D, p => p.hover('[data-stack="arquivos"]'));
  await caso('desktop, mouse num app', D, p => p.hover('#dock [data-app="grafana"]'));
  await caso('desktop, grupo aberto', D, p => p.click('[data-stack="midia"]'));
  await caso('desktop, todos os apps', D, p => p.click('[data-sys="launcher"]'));
  await caso('desktop, A a Z', D, async p => { await p.click('[data-sys="launcher"]'); await p.click('[data-ord="az"]'); });
  await caso('desktop, Serviços', D, async p => { await p.click('[data-sys="launcher"]'); await p.click('.lp [data-app="servicos"]'); await p.click('.svg [data-v="sonarr"]'); });
  await caso('desktop, editando', D, editar);
  await caso('celular', M, nada);
  await caso('celular, página 2', M, p => p.evaluate(() => document.querySelector('#pages').scrollTo({ left: 390, behavior: 'instant' })));
  await caso('celular, grupo aberto', M, p => p.click('#pages [data-stack="midia"]'));
  await caso('celular, todos os apps', M, p => p.click('[data-sys="launcher"]'));
  await caso('celular, A a Z', M, async p => { await p.click('[data-sys="launcher"]'); await p.click('[data-ord="az"]'); });
  await caso('celular, Serviços', M, async p => { await p.click('[data-sys="launcher"]'); await p.click('.lp [data-app="servicos"]'); await p.click('[data-go="fn:downloads"]'); });
  await caso('celular, editando', M, editar);
  console.log(`${tot - bad}/${tot} sem sobreposição; erros de página: ${errs.length}`, errs.slice(0, 3)); await browser.close(); process.exit(bad || errs.length ? 1 : 0);
})();
