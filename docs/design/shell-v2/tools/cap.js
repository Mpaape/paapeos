// Capturas do shell v2: desktop 1440x900 (d*) e celular 390x844 (m*).
const { chromium, open, shot, settle, errs } = require('./lib.js');
const only = process.argv[2] ? new RegExp(process.argv[2]) : null;
(async () => {
  const browser = await chromium.launch();
  const run = async (name, o, fn) => {
    if (only && !only.test(name)) return;
    const page = await open(browser, o);
    try { await fn(page); if (!o.keep) await page.mouse.move(o.v === 'm' ? 195 : 720, o.v === 'm' ? 470 : 60); await shot(page, name, o.wait); } catch (e) { console.log('FALHOU', name, e.message.split('\n')[0]); }
    await page.context().close();
  };
  const D = {}, DD = { dark: true }, Mo = { v: 'm' }, MD = { v: 'm', dark: true };
  const st = (o, state) => Object.assign({}, o, { q: { state } });
  const dockApp = (p, id) => p.click(`#dock [data-app="${id}"]`);
  const viaStack = async (p, k, id) => { await p.click(`[data-stack="${k}"]`); await settle(p); await p.click(`.pop [data-app="${id}"]`); await settle(p); };

  // ---------- desktop ----------
  await run('d01-inicial-claro', D, async p => {});
  await run('d02-inicial-escuro', DD, async p => {});
  await run('d03-inicial-em-ordem', st(D, 'ok'), async p => {});
  await run('d04-dock-nome-ao-passar', { keep: 1 }, async p => { await p.hover('[data-stack="arquivos"]'); });
  await run('d05-stack-aberta', D, async p => { await p.click('[data-stack="midia"]'); });
  await run('d06-stack-aberta-escuro', DD, async p => { await p.click('[data-stack="arquivos"]'); });
  await run('d07-todos-os-apps', D, async p => { await p.click('[data-sys="launcher"]'); });
  await run('d08-busca-vazia', D, async p => { await p.click('#b-search'); });
  await run('d09-busca-resultados', D, async p => { await p.click('#b-search'); await p.keyboard.type('ma'); });
  await run('d10-busca-acao', D, async p => { await p.keyboard.press('Control+k'); await p.keyboard.type('tema'); });
  await run('d12-avisos', D, async p => { await p.click('#b-bell'); });
  await run('d13-frase-de-saude', D, async p => { await p.click('#b-health'); });
  await run('d14-menu-do-sistema', D, async p => { await p.click('#b-brand'); });
  await run('d16-app-armazenamento', D, async p => { await viaStack(p, 'arquivos', 'armazenamento'); });
  await run('d17-ficha-disco', D, async p => { await viaStack(p, 'arquivos', 'armazenamento'); await p.click('.warnrow'); });
  await run('d18-ficha-disco-mais', D, async p => { await viaStack(p, 'arquivos', 'armazenamento'); await p.click('.warnrow'); await p.click('[data-act="mais"]'); });
  await run('d19-app-tocando-agora', D, async p => { await viaStack(p, 'midia', 'tocando'); });
  await run('d19b-tocando', D, async p => { await viaStack(p, 'midia', 'tocando'); await p.click('.cv >> nth=0'); });
  await run('d20-app-de-terceiros', D, async p => { await dockApp(p, 'grafana'); });
  await run('d21-varias-janelas', D, async p => {
    await dockApp(p, 'grafana'); await p.waitForTimeout(500);
    await viaStack(p, 'midia', 'tocando');
    await viaStack(p, 'arquivos', 'armazenamento');
    const drag = async (sel, dx, dy) => { const b = await p.locator(sel + ' .tt').boundingBox(); await p.mouse.move(b.x + b.width / 2, b.y + 10); await p.mouse.down(); await p.mouse.move(b.x + b.width / 2 + dx, b.y + 10 + dy, { steps: 8 }); await p.mouse.up(); };
    await drag('.win[aria-label="Tocando agora"]', -250, 150);
    await drag('.win[aria-label="Armazenamento"]', 330, -110);
    await p.mouse.move(700, 450);
  });
  await run('d22-janela-minimizada', D, async p => {
    await dockApp(p, 'grafana'); await p.waitForTimeout(500);
    await viaStack(p, 'arquivos', 'armazenamento');
    await p.click('.win[aria-label="Grafana"] .tb', { position: { x: 300, y: 20 } });
    await p.click('.win.on [data-w="min"]'); await p.mouse.move(700, 300);
  });
  await run('d24-ajustes-aparencia', D, async p => { await p.click('#b-brand'); await p.click('[data-m="ajustes"]'); });
  await run('d25-transparencia-maxima', D, async p => { await dockApp(p, 'grafana'); await p.click('#b-brand'); await p.click('[data-m="ajustes"]'); await p.waitForTimeout(500); await p.focus('#rg-t'); for (let i = 0; i < 50; i++) await p.keyboard.press('ArrowRight'); await p.evaluate(() => document.activeElement.blur()); });
  await run('d26-transparencia-minima', D, async p => { await dockApp(p, 'grafana'); await p.click('#b-brand'); await p.click('[data-m="ajustes"]'); await p.waitForTimeout(500); await p.focus('#rg-t'); for (let i = 0; i < 50; i++) await p.keyboard.press('ArrowLeft'); await p.evaluate(() => document.activeElement.blur()); });
  await run('d27-ajustes-avisos', D, async p => { await p.click('#b-brand'); await p.click('[data-m="ajustes"]'); await p.click('[data-v="avisos"]'); });
  await run('d28-o-que-ocupa-espaco', D, async p => { await viaStack(p, 'arquivos', 'armazenamento'); await p.click('[data-go="usa"]'); });
  await run('d23-janelas-escuro', DD, async p => {
    await viaStack(p, 'midia', 'tocando'); await p.click('.cv >> nth=2'); await viaStack(p, 'arquivos', 'armazenamento');
    const drag = async (sel, dx, dy) => { const b = await p.locator(sel + ' .tt').boundingBox(); await p.mouse.move(b.x + 40, b.y + 10); await p.mouse.down(); await p.mouse.move(b.x + 40 + dx, b.y + 10 + dy, { steps: 8 }); await p.mouse.up(); };
    await drag('.win[aria-label="Armazenamento"]', 440, 50); await drag('.win[aria-label="Tocando agora"]', -200, -60); await p.mouse.move(700, 760);
  });
  await run('d29-ajustes-escuro', DD, async p => { await dockApp(p, 'plex'); await p.click('#b-brand'); await p.click('[data-m="ajustes"]'); });
  await run('d30-offline-inicial', st(D, 'off'), async p => {});
  await run('d31-offline-frase', st(D, 'off'), async p => { await p.click('#b-health'); });
  await run('d34-offline-busca', st(D, 'off'), async p => { await p.click('#b-search'); await p.keyboard.type('pl'); });
  await run('d36-offline-escuro', st(DD, 'off'), async p => {});
  const hop = p => p.evaluate(() => document.getAnimations().forEach(a => { if (a.animationName === 'hop') { a.pause(); a.currentTime = 700 + 315; } }));
  await run('d40-primeira-execucao', { q: { first: '1' } }, hop);

  // ---------- celular ----------
  await run('m01-inicial-claro', Mo, async p => {});
  await run('m02-inicial-escuro', MD, async p => {});
  await run('m03-inicial-em-ordem', st(Mo, 'ok'), async p => {});
  await run('m04-pagina-2', Mo, async p => { await p.click('#dots button >> nth=1'); });
  await run('m05-stack-aberta', Mo, async p => { await p.click('[data-stack="midia"]'); });
  await run('m06-stack-aberta-escuro', MD, async p => { await p.click('[data-stack="downloads"]'); });
  await run('m07-gaveta', Mo, async p => { await p.click('[data-sys="launcher"]'); });
  await run('m08-busca-vazia', Mo, async p => { await p.click('[data-sys="buscar"]'); });
  await run('m09-busca-resultados', Mo, async p => { await p.click('[data-sys="buscar"]'); await p.keyboard.type('ma'); });
  await run('m10-avisos', Mo, async p => { await p.click('#b-bell'); });
  await run('m11-controles', Mo, async p => { await p.click('#b-bell'); await p.click('[data-tab="controles"]'); await p.click('[data-qs="dnd"]'); await p.mouse.move(195, 700); });
  await run('m12-frase-de-saude', Mo, async p => { await p.click('#b-health'); });
  await run('m13-app-armazenamento', Mo, async p => { await viaStack(p, 'arquivos', 'armazenamento'); });
  await run('m14-ficha-disco', Mo, async p => { await viaStack(p, 'arquivos', 'armazenamento'); await p.click('.warnrow'); });
  await run('m15-ficha-disco-mais', Mo, async p => { await viaStack(p, 'arquivos', 'armazenamento'); await p.click('.warnrow'); await p.click('[data-act="mais"]'); });
  await run('m16-app-tocando-agora', Mo, async p => { await p.click('#pages [data-app="tocando"]'); });
  await run('m17-tocando', Mo, async p => { await p.click('#pages [data-app="tocando"]'); await p.waitForTimeout(500); await p.click('.cv >> nth=0'); });
  await run('m18-app-de-terceiros', Mo, async p => { await p.click('#dock [data-app="plex"]'); });
  await run('m20-ajustes', Mo, async p => { await p.click('#dots button >> nth=1'); await p.waitForTimeout(700); await p.click('#pages [data-app="ajustes"]'); });
  await run('m21-ajustes-aparencia', Mo, async p => { await p.click('#dots button >> nth=1'); await p.waitForTimeout(700); await p.click('#pages [data-app="ajustes"]'); await p.waitForTimeout(500); await p.click('[data-go="sec:aparencia"]'); });
  await run('m22-o-que-ocupa-espaco', Mo, async p => { await viaStack(p, 'arquivos', 'armazenamento'); await p.click('[data-go="usa"]'); });
  await run('m30-offline-inicial', st(Mo, 'off'), async p => {});
  await run('m31-offline-frase', st(Mo, 'off'), async p => { await p.click('#b-health'); });
  await run('m23-app-escuro', MD, async p => { await viaStack(p, 'arquivos', 'armazenamento'); });
  await run('m24-avisos-escuro', MD, async p => { await p.click('#b-bell'); });
  await run('m34-offline-escuro', st(MD, 'off'), async p => {});
  await run('m40-primeira-execucao', { v: 'm', q: { first: '1' } }, hop);
  // ---------- modo de edição ----------
  const ctr = (p, sel) => p.evaluate(s => { const e = document.querySelector(s); const i = e.querySelector('.ic, .pile') || e, r = i.getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }, sel);
  const editD = async p => { await p.click('#dock [data-app="plex"]', { button: 'right' }); await settle(p, 250); await p.click('.cm [data-c="edit"]'); await settle(p, 300); };
  const editM = async p => { const a = await ctr(p, '#pages [data-app="seerr"]'); await p.mouse.move(a[0], a[1]); await p.mouse.down(); await p.waitForTimeout(650); await p.mouse.up(); await settle(p, 300); };
  // pega um ícone e para em cima do destino, sem soltar (o.drop solta)
  const carry = async (p, from, to, o = {}) => {
    const a = await ctr(p, from); await p.mouse.move(a[0], a[1]); await p.mouse.down(); if (o.press) await p.waitForTimeout(o.press);
    await p.mouse.move(a[0] + 4, a[1] - 9, { steps: 3 }); await p.waitForTimeout(150);
    if (o.via) { const v = await ctr(p, o.via); await p.mouse.move(v[0], v[1], { steps: 10 }); await p.waitForTimeout(o.viaWait || 500); }
    const b = typeof to === 'string' ? await ctr(p, to) : to;
    await p.mouse.move(b[0] + (o.dx || 0), b[1] + (o.dy || 0), { steps: 14 }); await p.waitForTimeout(o.dwell || 500);
    await p.mouse.move(b[0] + (o.dx || 0) + 1, b[1] + (o.dy || 0) + 1); await p.waitForTimeout(300);
    if (o.drop) { await p.mouse.up(); await settle(p, 500); }
  };
  const K = { keep: 1 }, KD = { keep: 1, dark: true }, KM = { keep: 1, v: 'm' }, KMD = { keep: 1, v: 'm', dark: true };
  // desktop
  await run('d50-menu-do-icone', K, async p => { await p.click('#dock [data-app="grafana"]', { button: 'right' }); await p.mouse.move(900, 400); });
  await run('d51-edicao-claro', D, async p => { await editD(p); });
  await run('d52-edicao-escuro', DD, async p => { await editD(p); });
  await run('d53-edicao-arrastando', K, async p => { await editD(p); await carry(p, '#dock [data-app="forgejo"]', '#dock [data-app="plex"]', { dx: -34, dy: -22 }); });
  await run('d54-edicao-arrastando-escuro', KD, async p => { await editD(p); await carry(p, '#dock [data-app="grafana"]', [760, 470]); });
  await run('d55-edicao-soltar-na-stack', K, async p => { await editD(p); await carry(p, '#dock [data-app="hermes"]', '#dock [data-stack="ferramentas"]', { dwell: 700 }); });
  await run('d56-edicao-juntar', K, async p => { await editD(p); await carry(p, '#dock [data-app="hermes"]', '#dock [data-app="forgejo"]', { dwell: 800 }); });
  await run('d57-edicao-stack-nova', D, async p => { await editD(p); await carry(p, '#dock [data-app="hermes"]', '#dock [data-app="forgejo"]', { dwell: 800, drop: 1 }); });
  await run('d58-edicao-stack-nova-escuro', DD, async p => { await editD(p); await carry(p, '#dock [data-app="hermes"]', '#dock [data-app="forgejo"]', { dwell: 800, drop: 1 }); await p.keyboard.type('Trabalho'); });
  await run('d59-edicao-renomeando', D, async p => { await editD(p); await p.click('#dock [data-stack="downloads"]'); await settle(p); await p.click('.pop .stn'); await p.keyboard.press('Control+a'); await p.keyboard.type('Baixar'); });
  await run('d60-edicao-arrastando-dentro-da-stack', K, async p => { await editD(p); await p.click('#dock [data-stack="downloads"]'); await settle(p); await carry(p, '.pop [data-app="bazarr"]', '.pop [data-app="qbittorrent"]', { dx: -20 }); });
  await run('d61-edicao-tirando-da-stack', K, async p => { await editD(p); await p.click('#dock [data-stack="midia"]'); await settle(p); await carry(p, '.pop [data-app="kavita"]', '#dock [data-app="grafana"]', { via: '#dock [data-sys="launcher"]', dx: 40 }); });
  await run('d62-edicao-menu', K, async p => { await editD(p); await p.click('#dock [data-stack="arquivos"]', { button: 'right' }); await p.mouse.move(900, 400); });
  await run('d63-edicao-tirar-e-desfazer', D, async p => { await editD(p); await p.focus('#dock [data-app="grafana"]'); await p.keyboard.press('Delete'); await p.evaluate(() => document.activeElement.blur()); });
  await run('d64-edicao-teclado-segurando', K, async p => { await editD(p); await p.focus('#dock [data-app="hermes"]'); await p.keyboard.press('Space'); await p.waitForTimeout(200); await p.keyboard.press('ArrowLeft'); await p.mouse.move(900, 400); });
  await run('d65-edicao-todos-os-apps', D, async p => { await editD(p); await p.click('[data-sys="launcher"]'); });
  await run('d66-busca-editar', D, async p => { await p.click('#b-search'); await p.keyboard.type('editar'); });
  await run('d67-depois-de-editar', D, async p => {
    await editD(p);
    await carry(p, '#dock [data-app="hermes"]', '#dock [data-app="forgejo"]', { dwell: 800, drop: 1 }); await p.keyboard.type('Trabalho'); await p.keyboard.press('Enter'); await settle(p, 300);
    await p.keyboard.press('Escape'); await settle(p, 300);
    if (await p.evaluate(() => document.querySelector('#os').classList.contains('edit'))) { await p.keyboard.press('Escape'); await settle(p, 300); }
    await p.reload(); await p.waitForTimeout(600);
  });
  // celular
  await run('m50-edicao-claro', Mo, async p => { await editM(p); });
  await run('m51-edicao-escuro', MD, async p => { await editM(p); });
  await run('m52-edicao-arrastando', KM, async p => { await carry(p, '#pages [data-app="seerr"]', '#pages [data-app="vaultwarden"]', { press: 650, dx: 26 }); });
  await run('m53-edicao-arrastando-escuro', KMD, async p => { await carry(p, '#pages [data-app="tocando"]', [200, 330], { press: 650 }); });
  await run('m54-edicao-soltar-na-stack', KM, async p => { await carry(p, '#pages [data-app="kavita"]', '#pages [data-stack="arquivos"]', { press: 650, dwell: 700 }); });
  await run('m55-edicao-juntar', KM, async p => { await carry(p, '#pages [data-app="seerr"]', '#pages [data-app="tocando"]', { press: 650, dwell: 800 }); });
  await run('m56-edicao-stack-nova', Mo, async p => { await carry(p, '#pages [data-app="seerr"]', '#pages [data-app="tocando"]', { press: 650, dwell: 800, drop: 1 }); });
  await run('m57-edicao-renomeando', Mo, async p => { await editM(p); await p.click('#pages [data-stack="downloads"]'); await settle(p); await p.click('.pop .stn'); await p.keyboard.press('Control+a'); await p.keyboard.type('Baixar'); });
  await run('m58-edicao-renomeando-escuro', MD, async p => { await carry(p, '#pages [data-app="seerr"]', '#pages [data-app="tocando"]', { press: 650, dwell: 800, drop: 1 }); await p.click('.pop .stn'); await p.keyboard.press('Control+a'); await p.keyboard.type('Assistir'); });
  await run('m59-edicao-mudando-de-pagina', KM, async p => { await carry(p, '#pages [data-app="seerr"]', [200, 420], { press: 650, via: '#b-bell', viaWait: 10 }); const y = 420; await p.mouse.move(384, y, { steps: 8 }); await p.waitForTimeout(950); await p.mouse.move(210, y - 20, { steps: 8 }); await p.waitForTimeout(500); });
  await run('m60-edicao-pagina-nova', KM, async p => { await editM(p); await p.click('#dots button >> nth=2'); await p.waitForTimeout(700); await p.mouse.move(195, 300); });
  await run('m61-edicao-tirar-e-desfazer', Mo, async p => { await editM(p); const c = await p.evaluate(() => { const r = document.querySelector('#pages [data-app="vaultwarden"] .rm').getBoundingClientRect(); return [r.left + r.width / 2, r.top + r.height / 2]; }); await p.mouse.click(c[0], c[1]); });
  await run('m62-edicao-gaveta', Mo, async p => { await editM(p); await p.click('[data-sys="launcher"]'); });
  await run('m63-edicao-dock', KM, async p => { await editM(p); await carry(p, '#dock [data-app="hermes"]', '#dock [data-app="plex"]', { dx: -30 }); });
  await run('m64-edicao-stack-aberta-escuro', MD, async p => { await editM(p); await p.click('#pages [data-stack="midia"]'); });
  await run('m65-busca-editar', Mo, async p => { await p.click('[data-sys="buscar"]'); await p.keyboard.type('editar'); });
  // ---------- tema Cyberpunk e editor de temas ----------
  const TC = { q: { theme: 'cyberpunk' } }, TCK = { keep: 1, q: { theme: 'cyberpunk' } }, TM = { v: 'm', q: { theme: 'cyberpunk' } }, TMK = { keep: 1, v: 'm', q: { theme: 'cyberpunk' } };
  const aj = async p => { await p.click('#b-brand'); await p.click('[data-m="ajustes"]'); await settle(p, 300); };
  const ajm = async p => { await p.click('#dots button >> nth=1'); await p.waitForTimeout(700); await p.click('#pages [data-app="ajustes"]'); await settle(p, 300); await p.click('[data-go="sec:aparencia"]'); await settle(p, 200); };
  const edt = async p => { await p.click('[data-go="temas"]'); await p.waitForTimeout(250); await p.click('[data-act="editar"]'); await settle(p, 200); };
  const rola = (p, y) => p.evaluate(y => { document.querySelector('.win.on .wb, .mapp .wb').scrollTop = y; }, y);
  const temaJson = { formato: 'paapeos.tema', versao: 1, nome: 'Jardim', base: 'clara', cores: { destaque: '#2f7d32', destaqueTexto: '#25632a', destaqueBrilho: '#7fc784', superficie: '#fbfaf3', fundo: '#f5f4ea', texto: '#1b2416', textoSecundario: '#4c5745', textoNoPapel: '#16200f', foco: '#16200f' }, cantos: 140, transparencia: 35, movimento: 'suave', papel: { tipo: 'degrade', angulo: 165, cores: ['#eef4d8', '#cfe6c3', '#9fcbb0'] } };
  const importa = async p => { const [fc] = await Promise.all([p.waitForEvent('filechooser'), p.click('[data-act="importar"]')]); await fc.setFiles({ name: 'jardim.json', mimeType: 'application/json', buffer: Buffer.from(JSON.stringify(temaJson)) }); await p.waitForTimeout(900); };
  const semToast = p => p.evaluate(() => { const t = document.querySelector('#toast'); t.classList.remove('on', 'act'); });
  await run('d70-cyberpunk-inicial', TC, async p => {});
  await run('d71-cyberpunk-stack', TC, async p => { await p.click('[data-stack="midia"]'); });
  await run('d72-cyberpunk-janelas', TCK, async p => {
    await dockApp(p, 'grafana'); await p.waitForTimeout(500); await viaStack(p, 'midia', 'tocando'); await viaStack(p, 'arquivos', 'armazenamento');
    const drag = async (sel, dx, dy) => { const b = await p.locator(sel + ' .tt').boundingBox(); await p.mouse.move(b.x + 40, b.y + 10); await p.mouse.down(); await p.mouse.move(b.x + 40 + dx, b.y + 10 + dy, { steps: 8 }); await p.mouse.up(); };
    await drag('.win[aria-label="Tocando agora"]', -250, 150); await drag('.win[aria-label="Armazenamento"]', 330, -110); await p.mouse.move(700, 450);
  });
  await run('d73-cyberpunk-busca', TC, async p => { await p.click('#b-search'); await p.keyboard.type('ma'); });
  await run('d74-cyberpunk-avisos', TC, async p => { await p.click('#b-bell'); });
  await run('d75-cyberpunk-ajustes', TC, aj);
  await run('d76-cyberpunk-edicao', TC, async p => { await editD(p); });
  await run('d77-cyberpunk-edicao-arrastando', TCK, async p => { await editD(p); await carry(p, '#dock [data-app="hermes"]', '#dock [data-stack="ferramentas"]', { dwell: 700 }); });
  await run('d78-cyberpunk-todos-os-apps', TC, async p => { await p.click('[data-sys="launcher"]'); });
  await run('d79-cyberpunk-foco-teclado', TC, async p => { await p.focus('#b-brand'); for (let i = 0; i < 6; i++) await p.keyboard.press('Tab'); });
  await run('d80-temas-lista', D, async p => { await aj(p); await p.click('[data-go="temas"]'); await importa(p); await p.click('.big [data-v="cyberpunk"]'); await p.waitForTimeout(600); await p.click('.big [data-v="claro"]'); await semToast(p); });
  await run('d81-temas-editor', TC, async p => { await aj(p); await edt(p); });
  await run('d82-temas-mais-cores', TC, async p => { await aj(p); await edt(p); await p.click('[data-act="maisCores"]'); await p.click('[data-v="cores.destaqueTexto"]'); await p.waitForTimeout(250); await rola(p, 420); });
  await run('d83-temas-aviso-contraste', D, async p => { await aj(p); await edt(p); await p.click('[data-act="maisCores"]'); await p.click('[data-v="cores.textoSecundario"]'); await p.waitForTimeout(200); await p.locator('[data-h="2"]').fill('72'); await p.waitForTimeout(300); await rola(p, 0); });
  await run('d84-temas-corrigir-na-linha', D, async p => { await aj(p); await edt(p); await p.click('[data-act="maisCores"]'); await p.click('[data-v="cores.textoSecundario"]'); await p.waitForTimeout(200); await p.locator('[data-h="2"]').fill('72'); await p.waitForTimeout(300); await rola(p, 380); });
  await run('d85-tema-proprio-degrade', D, async p => { await aj(p); await p.click('[data-go="temas"]'); await importa(p); await p.click('[data-act="editar"]'); await semToast(p); });
  await run('d86-papel-cidade-de-dia', D, async p => { await aj(p); await p.click('.wl[data-v="cidade"]'); await p.waitForTimeout(300); await p.click('.win.on [data-w="close"]'); });
  await run('d87-cyberpunk-sem-contato', { q: { theme: 'cyberpunk', state: 'off' } }, async p => { await p.click('#b-health'); });
  await run('d90-tema-synthwave', { q: { theme: 'synthwave' } }, async p => {});
  await run('d91-tema-cyberdream', { q: { theme: 'cyberdream' } }, async p => {});
  await run('d92-tema-tokyonight', { q: { theme: 'tokyonight' } }, async p => {});
  await run('d93-tema-fluoromachine', { q: { theme: 'fluoromachine' } }, async p => {});
  await run('m90-tema-synthwave', { v: 'm', q: { theme: 'synthwave' } }, async p => {});
  await run('m91-tema-cyberdream', { v: 'm', q: { theme: 'cyberdream' } }, async p => {});
  await run('m92-tema-tokyonight', { v: 'm', q: { theme: 'tokyonight' } }, async p => {});
  await run('m93-tema-fluoromachine', { v: 'm', q: { theme: 'fluoromachine' } }, async p => {});
  await run('d94-tema-cyberdream-janelas', { q: { theme: 'cyberdream' } }, async p => { await aj(p); });
  await run('d95-papel-horizonte-de-dia', D, async p => { await aj(p); await p.click('.wl[data-v="horizonte"]'); await p.waitForTimeout(300); await semToast(p); await p.click('.win.on [data-w="close"]'); });
  await run('d95-papel-circuito-de-dia', D, async p => { await aj(p); await p.click('.wl[data-v="circuito"]'); await p.waitForTimeout(300); await semToast(p); await p.click('.win.on [data-w="close"]'); });
  await run('d95-papel-vidraca-de-dia', D, async p => { await aj(p); await p.click('.wl[data-v="vidraca"]'); await p.waitForTimeout(300); await semToast(p); await p.click('.win.on [data-w="close"]'); });
  await run('d95-papel-orbita-de-dia', D, async p => { await aj(p); await p.click('.wl[data-v="orbita"]'); await p.waitForTimeout(300); await semToast(p); await p.click('.win.on [data-w="close"]'); });
  const sv = async p => { await p.click('#b-brand'); await p.click('[data-m="servicos"]'); await settle(p); };
  const svm = async p => { await p.click('[data-sys="launcher"]'); await settle(p); await p.click('.lp [data-app="servicos"]'); await settle(p); };
  await run('d96-servicos', D, sv);
  await run('d97-servicos-ficha', D, async p => { await sv(p); await p.click('[data-act="fn"][data-v="downloads"]'); await p.click('[data-act="svc"][data-v="sonarr"]'); });
  await run('d98-servicos-lista-cyberpunk', TC, async p => { await sv(p); await p.click('[data-act="fn"][data-v="em-nas"]'); await p.click('[data-act="modo"][data-v="l"]'); await p.click('[data-act="svc"][data-v="plex"]'); });
  await run('d99-todos-os-apps-synthwave', { q: { theme: 'synthwave' } }, async p => { await p.click('[data-sys="launcher"]'); });
  await run('m96-servicos', Mo, svm);
  await run('m97-servicos-funcao', Mo, async p => { await svm(p); await p.click('[data-go="fn:downloads"]'); });
  await run('m98-servicos-ficha', TM, async p => { await svm(p); await p.click('[data-go="fn:downloads"]'); await settle(p); await p.click('[data-go="ficha:sonarr"]'); });
  await run('m70-cyberpunk-inicial', TM, async p => {});
  await run('m71-cyberpunk-stack', TM, async p => { await p.click('[data-stack="midia"]'); });
  await run('m72-cyberpunk-app', TM, async p => { await viaStack(p, 'arquivos', 'armazenamento'); });
  await run('m73-cyberpunk-busca', TM, async p => { await p.click('[data-sys="buscar"]'); await p.keyboard.type('ma'); });
  await run('m74-cyberpunk-avisos', TM, async p => { await p.click('#b-bell'); });
  await run('m75-cyberpunk-ajustes', TM, ajm);
  await run('m76-cyberpunk-edicao', TM, async p => { await editM(p); });
  await run('m77-cyberpunk-edicao-arrastando', TMK, async p => { await carry(p, '#pages [data-app="kavita"]', '#pages [data-stack="arquivos"]', { press: 650, dwell: 700 }); });
  await run('m78-cyberpunk-pagina-2', TM, async p => { await p.click('#dots button >> nth=1'); });
  await run('m79-cyberpunk-gaveta', TM, async p => { await p.click('[data-sys="launcher"]'); });
  await run('m80-temas-lista', Mo, async p => { await ajm(p); await p.click('[data-go="temas"]'); await importa(p); await semToast(p); });
  await run('m81-temas-editor', TM, async p => { await ajm(p); await edt(p); });
  await run('m82-temas-mais-cores', TM, async p => { await ajm(p); await edt(p); await p.click('[data-act="maisCores"]'); await p.click('[data-v="cores.texto"]'); await p.waitForTimeout(250); await rola(p, 480); });
  await run('m83-temas-aviso-contraste', Mo, async p => { await ajm(p); await edt(p); await p.click('[data-act="maisCores"]'); await p.click('[data-v="cores.textoSecundario"]'); await p.waitForTimeout(200); await p.locator('[data-h="2"]').fill('72'); await p.waitForTimeout(300); await rola(p, 0); });
  await run('m84-papel-cidade-de-dia', Mo, async p => { await ajm(p); await p.click('.wl[data-v="cidade"]'); await p.waitForTimeout(300); await semToast(p); await p.click('.bk'); await p.waitForTimeout(250); await p.click('.bk'); await p.waitForTimeout(500); await p.click('#dots button >> nth=0'); await p.waitForTimeout(700); });
  await browser.close();
  console.log(errs.length ? 'ERROS:\n' + [...new Set(errs)].join('\n') : 'sem erros de página nem rede');
})();
