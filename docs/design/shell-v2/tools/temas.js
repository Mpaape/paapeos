// Temas: formato e validação, cyberpunk, cópia dos embutidos, editor, desfazer, contraste, exportar e importar, imagem, glitch.
// uso: node temas.js [regex de grupo]   (dentro do pod, com index.html e lib.js em /w)
const fs = require('fs');
const { chromium, open, settle, errs } = require('./lib.js');
const only = process.argv[2] ? new RegExp(process.argv[2]) : null;
let n = 0, fails = 0;
const ok = (id, c, msg, extra) => { n++; if (!c) fails++; console.log(`${c ? 'PASSA ' : 'FALHA '} ${id}  ${msg}${extra !== undefined && extra !== '' ? '  -> ' + (typeof extra === 'string' ? extra : JSON.stringify(extra)).slice(0, 400) : ''}`); };
const html = fs.readFileSync('/w/index.html', 'utf8');
/* o mesmo código da página, sem a página: do começo do script até os dados do shell */
const src = html.split('<script>\n(function(){\n')[1].split('/* paapeOS shell v2. Dados')[0];
const M = new Function(src + ';return { lerTema, lerTexto, textoDoTema, EMBUTIDOS, medir, falhas, corrigir, variaveis, poeDestaque, poeBase, rgbDe, razao, hslDe, deHsl, CORES, cidade };')();
const clone = o => JSON.parse(JSON.stringify(o));
const G = []; const group = (k, f) => G.push([k, f]);
const os = (p, k) => p.evaluate(k => getComputedStyle(document.querySelector('#os')).getPropertyValue(k).trim(), k);
const sv = p => p.evaluate(() => JSON.parse(localStorage.getItem('paapeos.aparencia') || 'null'));
const toastNow = p => p.evaluate(() => { const t = document.querySelector('#toast'); return t.classList.contains('on') ? t.innerText.replace(/\s+/g, ' ').trim() : ''; });
const ajD = async p => { await p.click('#b-brand'); await p.waitForTimeout(150); await p.click('[data-m="ajustes"]'); await settle(p, 250); };
const ajM = async p => { await p.click('#dots button >> nth=1'); await p.waitForTimeout(700); await p.click('#pages [data-app="ajustes"]'); await settle(p, 250); await p.click('[data-go="sec:aparencia"]'); await settle(p, 200); };
const temas = async p => { await p.click('[data-go="temas"]'); await p.waitForTimeout(250); };
const editar = async p => { await temas(p); await p.click('[data-act="editar"]'); await p.waitForTimeout(300); };
const mexe = async (p, sel, v) => { await p.locator(sel).fill(String(v)); await p.waitForTimeout(120); };
const lerT = p => p.evaluate(() => { const a = JSON.parse(localStorage.getItem('paapeos.aparencia')); const id = a.tema === 'auto' ? a.auto.clara : a.tema; const t = a.temas.find(x => x.id === id); return t ? t.doc : null; });
const daArquivo = async (p, sel, f) => { const [fc] = await Promise.all([p.waitForEvent('filechooser'), p.click(sel)]); await fc.setFiles(f); await p.waitForTimeout(700); };
const J = (o, name = 'tema.json') => ({ name, mimeType: 'application/json', buffer: Buffer.from(typeof o === 'string' ? o : JSON.stringify(o)) });

group('formato', async () => {
  const E = M.EMBUTIDOS;
  ok('V1', Object.values(E).every(t => { const r = M.lerTema(t); return r.tema && JSON.stringify(r.tema) === JSON.stringify(t); }) && Object.keys(E).join() === 'claro,escuro,cyberpunk,synthwave,cyberdream,tokyonight,fluoromachine', 'Os sete temas embutidos são documentos do formato e passam no mesmo validador');
  ok('V2', Object.values(E).every(t => M.lerTexto(M.textoDoTema(t)).tema && JSON.stringify(M.lerTexto(M.textoDoTema(t)).tema) === JSON.stringify(t)), 'exportar e importar devolve o mesmo tema');
  const min = M.lerTema({ formato: 'paapeos.tema', versao: 1, nome: 'Mínimo', base: 'escura' });
  ok('V3', min.tema && min.tema.cores.texto === E.escuro.cores.texto && min.tema.papel.nome === 'mare', 'o tema mínimo (nome e base) vale: o que falta vem do padrão da base');
  const b = (f) => { const t = clone(E.cyberpunk); f(t); return M.lerTema(t); };
  const ruins = {
    'formato alheio': t => { t.formato = 'x'; }, 'versão futura': t => { t.versao = 2; }, 'versão em texto': t => { t.versao = '1'; }, 'nome vazio': t => { t.nome = '  '; }, 'nome longo': t => { t.nome = 'a'.repeat(25); }, 'nome que não é texto': t => { t.nome = ['a']; },
    'base inventada': t => { t.base = 'neon'; }, 'cor com url': t => { t.cores.texto = 'url(http://x/y)'; }, 'cor com css': t => { t.cores.texto = '#ffffff;background:red'; }, 'cor por nome': t => { t.cores.texto = 'red'; }, 'cor com var': t => { t.cores.foco = 'var(--x)'; }, 'cor curta': t => { t.cores.foco = '#fff'; }, 'cor com quebra de linha': t => { t.cores.foco = '#ffffff\n'; },
    'número em texto': t => { t.transparencia = '50'; }, 'acima da faixa': t => { t.transparencia = 101; }, 'abaixo da faixa': t => { t.cantos = -1; }, 'infinito': t => { t.cantos = Infinity; }, 'NaN': t => { t.brilho.forca = NaN; },
    'movimento inventado': t => { t.movimento = 'steps(1)'; }, 'papel por url': t => { t.papel = { tipo: 'url', url: 'http://x' }; }, 'papel sem nome conhecido': t => { t.papel.nome = '../x'; }, 'papel constructor': t => { t.papel.nome = 'constructor'; }, 'degradê com 1 cor': t => { t.papel = { tipo: 'degrade', cores: ['#000000'] }; }, 'degradê com css': t => { t.papel = { tipo: 'degrade', cores: ['#000000', 'red);x:url(a'] }; }, 'ângulo fora': t => { t.papel = { tipo: 'degrade', angulo: 361, cores: ['#000000', '#111111'] }; }, 'véu demais': t => { t.papel.veu = 95; }, 'cores em lista': t => { t.cores = []; }, 'papel nulo': t => { t.papel = null; },
  };
  const passou = Object.entries(ruins).filter(([, f]) => !b(f).erro).map(([k]) => k);
  ok('V4', passou.length === 0, `${Object.keys(ruins).length} documentos ruins recusados, cada um com uma frase que diz o campo`, passou.join(', ') || b(ruins['cor com url']).erro);
  const extra = b(t => { t.css = 'body{}'; t.cores.extra = 'x'; t.papel.url = 'http://x'; t.script = '<b>'; });
  ok('V5', extra.tema && JSON.stringify(extra.tema) === JSON.stringify(E.cyberpunk), 'campos desconhecidos são jogados fora, nunca guardados');
  const pol = M.lerTexto('{"__proto__":{"nome":"x"},"formato":"paapeos.tema","versao":1,"nome":"Ok","base":"clara","cores":{"__proto__":{"texto":"#000000"}}}');
  ok('V6', pol.tema && ({}).nome === undefined && pol.tema.cores.texto === E.claro.cores.texto, '"__proto__" no arquivo não contamina nada');
  ok('V7', !!M.lerTexto('[1,2').erro && !!M.lerTexto('null').erro && !!M.lerTexto('"' + 'a'.repeat(40000) + '"').erro, 'JSON quebrado, nulo ou grande demais é recusado sem erro');
  ok('V8', M.lerTexto(JSON.stringify(Object.assign(clone(E.claro), { papel: { tipo: 'imagem', ref: 'abc1', cores: ['#000000', '#111111'] } }))).tema.papel.ref === undefined && !/"ref"/.test(M.textoDoTema(Object.assign(clone(E.claro), { papel: { tipo: 'imagem', ref: 'abc1', cores: ['#000000', '#111111'], veu: 0 } }))), 'a referência de imagem é só do aparelho: não sai na exportação nem entra na importação');
  const safe = /^[#a-z0-9 .,()%\/-]+$/i; const ruimCss = [];
  for (const t of Object.values(E)) for (const [k, v] of Object.entries(M.variaveis(t))) if (!safe.test(v) || /url|expression|;|</i.test(v)) ruimCss.push(k);
  ok('V9', ruimCss.length === 0, 'o que vai para o estilo são só números, cores e funções fixas do próprio código', ruimCss.join());
  // conserto: muitos temas sorteados, inclusive impossíveis
  let seed = 7; const r = () => (seed = (seed * 16807) % 2147483647) / 2147483647, hx = () => '#' + [0, 0, 0].map(() => Math.floor(r() * 256).toString(16).padStart(2, '0')).join('');
  let antes = 0, depois = 0;
  for (let i = 0; i < 400; i++) {
    const base = r() < .5 ? 'clara' : 'escura', cores = {}; M.CORES.forEach(k => { cores[k] = hx(); }); const pc = [hx(), hx(), hx()];
    const t = M.lerTema({ formato: 'paapeos.tema', versao: 1, nome: 'S' + i, base, cores, transparencia: Math.floor(r() * 101), papel: { tipo: 'degrade', cores: pc } }).tema, am = { tudo: pc.map(M.rgbDe), texto: pc.map(M.rgbDe) };
    if (M.falhas(t, am).length) antes++; const c = M.corrigir(t, am); if (M.falhas(c, am).length) depois++; if (M.lerTema(c).erro) depois++;
  }
  ok('V10', antes > 300 && depois === 0, '"Corrigir" leva a AA todos os 400 temas sorteados, e o resultado continua válido', `${antes} com falha antes, ${depois} depois`);
});

group('cyber', async b => {
  for (const v of ['d', 'm']) {
    const p = await open(b, { v }), nome = v === 'm' ? 'celular' : 'desktop';
    await (v === 'm' ? ajM : ajD)(p);
    const nomes = await p.evaluate(() => [...document.querySelectorAll('.tms .tn')].map(e => e.textContent).join(' '));
    ok('C1 ' + nome, nomes === 'Automático Claro Escuro Cyberpunk Synthwave Cyberdream Tokyo Night Fluoromachine', 'os temas neon ao lado de Claro e Escuro em Ajustes > Aparência', nomes);
    await p.click('.tms [data-v="cyberpunk"]'); await settle(p, 500);
    const a = { acc: await os(p, '--acc'), base: await p.evaluate(() => document.querySelector('#os').dataset.theme), wall: await p.evaluate(() => getComputedStyle(document.querySelector('#wall')).backgroundImage.length), dock: await p.evaluate(() => getComputedStyle(document.querySelector('#dock')).boxShadow) };
    ok('C2 ' + nome, a.acc === '#ff2f92' && a.base === 'dark' && a.wall > 20000 && /inset/.test(a.dock) && /255, 47, 146|255 47 146/.test(a.dock), 'aplica ao vivo: cores, papel da cidade e brilho na borda do vidro', { acc: a.acc, base: a.base });
    await p.reload(); await p.waitForTimeout(600);
    ok('C3 ' + nome, await os(p, '--acc') === '#ff2f92' && (await sv(p)).tema === 'cyberpunk', 'continua depois de recarregar');
    const ic = await p.evaluate(() => [...document.querySelectorAll('#dock .ic, #pages .ic')].filter(e => getComputedStyle(e).filter !== 'none' || (e.querySelector('b') && getComputedStyle(e.querySelector('b')).filter !== 'none')).length);
    ok('C4 ' + nome, ic === 0, 'os ícones dos apps não são recoloridos (nenhum filtro)');
    const bord = await p.evaluate(() => [...document.querySelectorAll('#os *')].filter(e => ['Top', 'Left'].some(s => parseFloat(getComputedStyle(e)['border' + s + 'Width']) > 0)).length);
    ok('C5 ' + nome, bord === 0, 'nenhum elemento com borda de caixa');
    await p.context().close();
  }
  const txt = M.cidade(true) + M.cidade(false);
  ok('C6', !/<text|<image|href|http(?!:\/\/www\.w3\.org\/2000\/svg)/.test(txt), 'papel de parede próprio: sem letras, sem imagem embutida, sem endereço');
  const p = await open(b, { q: { theme: 'cyberpunk' } });
  const g1 = await p.evaluate(() => { document.querySelector('#dock [data-app="grafana"]').click(); return document.querySelector('.win').getAnimations().some(a => a.effect.getKeyframes && a.effect.getKeyframes().some(k => /inset/.test(k.clipPath || ''))); });
  await settle(p, 500);
  const parado = await p.evaluate(() => document.getAnimations().filter(a => a.playState === 'running').length);
  ok('C7', g1 && parado === 0, 'abrir uma janela dá um tranco curto de glitch, e depois nada mais se move na tela', { glitch: g1, animando: parado });
  await p.context().close();
  const c = await b.newContext({ viewport: { width: 1440, height: 900 }, reducedMotion: 'reduce' }), q = await c.newPage(); await q.goto('file:///w/index.html?rev=0&first=0&clock=09:41&theme=cyberpunk'); await q.waitForTimeout(400);
  const rmv = await q.evaluate(() => { document.querySelector('#dock [data-app="grafana"]').click(); return document.querySelector('.win').getAnimations().filter(a => a.constructor.name === 'Animation').length; });
  await q.keyboard.press('Control+k'); await q.waitForTimeout(200); await q.keyboard.type('tema'); await q.keyboard.press('Enter'); await q.waitForTimeout(60);
  ok('C8', rmv === 0 && await q.evaluate(() => !document.querySelector('.gx')), 'com "reduzir movimento" não há glitch em janela nem na troca de tema');
  await c.close();
});

group('editor', async b => {
  const p = await open(b, {});
  await ajD(p); await p.click('.tms [data-v="cyberpunk"]'); await settle(p, 400); await temas(p);
  const acoes = await p.evaluate(() => [...document.querySelectorAll('.lks button')].map(x => x.innerText.trim()).join('|'));
  ok('D1', acoes === 'Editar uma cópia|Duplicar|Exportar|Importar', 'embutido é somente leitura: só dá para editar uma cópia, e não há "Excluir"', acoes);
  await p.click('[data-act="editar"]'); await p.waitForTimeout(300);
  const a = await sv(p);
  ok('D2', a.temas.length === 1 && a.temas[0].doc.nome === 'Meu Cyberpunk' && a.tema === a.temas[0].id, 'editar o embutido cria e usa uma cópia', a.temas.map(t => t.doc.nome).join());
  const campos = await p.evaluate(() => [...document.querySelectorAll('.win.on .fld > span:first-child, .win.on .fld > label')].map(x => x.textContent));
  ok('D3', campos.join() === 'Cor de destaque,Papel de parede,Transparência,Cantos,Movimento', 'primeiro só cinco escolhas; o resto fica atrás de "Mais cores"', campos.join());
  await mexe(p, '#rg-ca', 120); await mexe(p, '#rg-t', 20);
  ok('D4', await os(p, '--r') === '1.20' && parseFloat(await os(p, '--ga')) > .9 && (await lerT(p)).cantos === 120, 'prévia ao vivo: cantos e transparência mudam o sistema inteiro na hora, e gravam');
  await p.click('[data-v="cores.destaque"]'); await p.waitForTimeout(200); await mexe(p, '[data-h="0"]', 120); await mexe(p, '[data-h="1"]', 80); await mexe(p, '[data-h="2"]', 45);
  const t1 = await lerT(p);
  ok('D5', t1.cores.destaque === M.deHsl(120, 80, 45) && await os(p, '--acc') === t1.cores.destaque && M.razao(M.rgbDe(t1.cores.sobreDestaque), M.rgbDe(t1.cores.destaque)) >= 4.5, 'cor de destaque livre, por matiz, saturação e luz; o texto dos botões se ajusta sozinho', t1.cores.destaque + ' / ' + t1.cores.sobreDestaque);
  await p.fill('[data-hex]', 'url(x)'); await p.keyboard.press('Enter'); await p.waitForTimeout(200);
  ok('D6', (await lerT(p)).cores.destaque === t1.cores.destaque && /código/.test(await toastNow(p)), 'o campo do código só aceita #rrggbb', await toastNow(p));
  await p.fill('[data-hex]', '#27e3ff'); await p.keyboard.press('Enter'); await p.waitForTimeout(200);
  ok('D7', (await lerT(p)).cores.destaque === '#27e3ff', 'e aceita um código certo');
  await p.click('[data-act="maisCores"]'); await p.waitForTimeout(200);
  const mais = await p.evaluate(() => document.querySelectorAll('.win.on .cr').length);
  ok('D8', mais === 12, '"Mais cores" abre base, as 10 cores restantes e o brilho', mais);
  await p.click('.seg [data-v="clara"]'); await p.waitForTimeout(300);
  const t2 = await lerT(p);
  ok('D9', t2.base === 'clara' && t2.cores.texto === '#111a20' && await p.evaluate(() => document.querySelector('#os').dataset.theme) === 'light', 'trocar a base troca os neutros juntos');
  await p.click('[data-act="desfaz"]'); await p.waitForTimeout(250);
  ok('D10', (await lerT(p)).base === 'escura', 'Desfazer volta um passo');
  await p.locator('.win.on').focus(); await p.keyboard.press('Control+z'); await p.waitForTimeout(250);
  ok('D11', (await lerT(p)).cores.destaque === t1.cores.destaque, 'Ctrl Z também');
  await p.fill('[data-nome]', '<img src=x onerror=alert(1)>'); await p.keyboard.press('Enter'); await p.waitForTimeout(200);
  await p.click('.win.on [data-w="back"]'); await p.waitForTimeout(250);
  ok('D12', await p.evaluate(() => !document.querySelector('#os img') && [...document.querySelectorAll('.big .tn')].at(-1).textContent === '<img src=x onerror=alert'), 'nome do tema nunca vira marcação (e tem no máximo 24 letras)');
  await p.click('[data-act="duplicar"]'); await p.waitForTimeout(250);
  ok('D13', (await sv(p)).temas.length === 2, 'duplicar cria outro tema', (await sv(p)).temas.map(t => t.doc.nome).join(' | '));
  await p.click('[data-act="excluir"]'); await p.waitForTimeout(250);
  const ex = await sv(p), tt = await toastNow(p);
  ok('D14', ex.temas.length === 1 && ex.tema === 'escuro' && /Desfazer/.test(tt), 'excluir tira o tema próprio, volta ao embutido da mesma base e oferece desfazer', tt);
  await p.click('#toast [data-undo]'); await p.waitForTimeout(250);
  ok('D15', (await sv(p)).temas.length === 2, 'o "Desfazer" do aviso traz o tema de volta');
  await p.reload(); await p.waitForTimeout(600);
  ok('D16', (await sv(p)).temas.length === 2 && await os(p, '--r') === '1.20', 'os temas próprios continuam depois de recarregar');
  await p.keyboard.press('Control+k'); await p.waitForTimeout(250); await p.keyboard.type('cyberpunk'); await p.waitForTimeout(200); await p.keyboard.press('Enter'); await p.waitForTimeout(400);
  ok('D17', (await sv(p)).tema === 'cyberpunk', 'a busca troca de tema pelo nome');
  await p.context().close();
});

group('rapido', async b => {
  const p = await open(b, {}); await ajD(p);
  await p.click('.pane [data-act="accent"][data-v="coral"]'); await p.waitForTimeout(300);
  let a = await sv(p); const nm = id => a.temas.find(t => t.id === id).doc;
  ok('R1', a.tema === 'auto' && nm(a.auto.clara).cores.destaque === '#c2452f' && nm(a.auto.escura).cores.destaque === '#c2452f' && nm(a.auto.escura).cores.destaqueTexto === '#ff9c88', 'no Automático, mudar a cor vale para o dia e para a noite (como antes), em cópias; os embutidos não mudam', a.temas.map(t => t.doc.nome).join(' e '));
  await p.emulateMedia({ colorScheme: 'dark' }); await p.waitForTimeout(1200);
  ok('R2', await p.evaluate(() => document.querySelector('#os').dataset.theme) === 'dark' && await os(p, '--acc') === '#c2452f', 'o Automático segue o sistema e leva a cor escolhida');
  await p.emulateMedia({ colorScheme: 'light' }); await p.waitForTimeout(1200);
  await p.focus('#rg-t'); for (let i = 0; i < 10; i++) await p.keyboard.press('ArrowRight'); await p.waitForTimeout(200);
  a = await sv(p);
  ok('R3', a.temas.length === 2 && nm(a.auto.clara).transparencia === 60 && await p.evaluate(() => document.activeElement.id) === 'rg-t', 'mexer de novo edita as mesmas cópias; o foco fica no controle', [a.temas.length, nm(a.auto.clara).transparencia, nm(a.auto.escura).transparencia, await p.evaluate(() => document.activeElement.id)]);
  await p.reload(); await p.waitForTimeout(600);
  ok('R4', await os(p, '--acc') === '#c2452f', 'cor, papel e transparência agora persistem');
  await p.context().close();
});

group('contraste', async b => {
  const p = await open(b, {}); await ajD(p); await editar(p);
  ok('K1', await p.evaluate(() => document.querySelector('.ctw').innerText.trim()) === '', 'tema legível: nenhum aviso');
  await p.click('[data-act="maisCores"]'); await p.click('[data-v="cores.textoSecundario"]'); await p.waitForTimeout(200); await mexe(p, '[data-h="2"]', 78); await p.waitForTimeout(300);
  const w = await p.evaluate(() => ({ t: document.querySelector('.ctw').innerText.replace(/\s+/g, ' ').trim(), r: document.querySelector('[data-rz="textoSecundario"]').innerText.replace(/\s+/g, ' ').trim() }));
  ok('K2', /Difícil de ler: texto secundário\./.test(w.t) && /^\d,\d de 4,5/.test(w.r), 'texto abaixo de AA: aviso com o nome da cor e a medida na linha dela', w);
  await p.click('[data-rz="textoSecundario"] [data-act="corrigir"]'); await p.waitForTimeout(300);
  const t = await lerT(p);
  ok('K3', M.razao(M.rgbDe(t.cores.textoSecundario), M.rgbDe(t.cores.superficie)) >= 4.5 && await p.evaluate(() => document.querySelector('.ctw').innerText.trim()) === '', '"Corrigir" ajusta a cor e o aviso some', t.cores.textoSecundario);
  // texto da cor do fundo: o aviso continua legível
  await p.click('[data-v="cores.texto"]'); await p.waitForTimeout(150); await p.fill('[data-hex]', t.cores.superficie); await p.keyboard.press('Enter'); await p.waitForTimeout(300);
  const c = await p.evaluate(() => getComputedStyle(document.querySelector('.ctw')).color.match(/\d+/g).slice(0, 3).map(Number));
  ok('K4', M.razao(c, M.rgbDe(t.cores.superficie)) >= 7, 'mesmo com o texto da cor do fundo, o aviso e o "Corrigir" se leem', c.join());
  await p.click('.ctw [data-act="corrigir"]'); await p.waitForTimeout(250);
  ok('K5', await p.evaluate(() => document.querySelector('.ctw').innerText.trim()) === '', 'e um toque resolve');
  await p.context().close();
});

group('arquivo', async b => {
  const p = await open(b, {}); await ajD(p); await temas(p);
  const E = clone(M.EMBUTIDOS.cyberpunk); E.nome = 'Noite Violeta'; E.cores.destaque = '#9b6bff'; E.cores.sobreDestaque = '#0b0d10'; E.papel = { tipo: 'degrade', angulo: 200, cores: ['#120a2a', '#2c1150'], veu: 0 };
  await daArquivo(p, '[data-act="importar"]', J(E));
  ok('A1', await os(p, '--acc') === '#9b6bff' && await p.evaluate(() => /linear-gradient\(200deg/.test(document.querySelector('#wall').style.backgroundImage)), 'importar um JSON cria o tema e já usa', await toastNow(p));
  const antes = (await sv(p)).temas.length;
  const ruim = clone(E); ruim.cores.texto = 'url(http://exemplo.invalid/a.png)'; await daArquivo(p, '[data-act="importar"]', J(ruim));
  const m1 = await toastNow(p); await daArquivo(p, '[data-act="importar"]', J('{quebrado')); const m2 = await toastNow(p);
  ok('A2', (await sv(p)).temas.length === antes && /texto/.test(m1) && /JSON/.test(m2), 'arquivo ruim não entra e a frase diz por quê', m1 + ' | ' + m2);
  const xss = clone(E); xss.nome = '<script>1</script>'; await daArquivo(p, '[data-act="importar"]', J(xss));
  ok('A3', await p.evaluate(() => document.querySelectorAll('#os script').length) === 0 && (await sv(p)).temas.length === antes + 1, 'nome com marcação entra como texto');
  const [dl] = await Promise.all([p.waitForEvent('download'), p.click('[data-act="exportar"]')]);
  const tx = fs.readFileSync(await dl.path(), 'utf8'), r = M.lerTexto(tx);
  ok('A4', r.tema && r.tema.nome === '<script>1</script>' && /^tema-[a-z0-9-]+\.json$/.test(dl.suggestedFilename()), 'exportar baixa um JSON que o próprio validador aceita', dl.suggestedFilename());
  // imagem do aparelho
  await p.click('[data-act="editar"]'); await p.waitForTimeout(250);
  const png = await (async () => { const q = await b.newPage({ viewport: { width: 800, height: 600 } }); await q.setContent('<body style="margin:0;background:linear-gradient(90deg,#fff,#000 70%,#e33)">'); const x = await q.screenshot(); await q.close(); return x; })();
  await daArquivo(p, '[data-act="foto"]', { name: 'f.png', mimeType: 'image/png', buffer: png }); await p.waitForTimeout(600);
  const im = await p.evaluate(() => ({ wall: document.querySelector('#wall').style.backgroundImage.slice(0, 30), keys: Object.keys(localStorage).filter(k => k.startsWith('paapeos.imagem.')).length, doc: JSON.parse(localStorage.getItem('paapeos.aparencia')).temas.at(-1).doc.papel, warn: document.querySelector('.ctw').innerText.replace(/\s+/g, ' ') }));
  ok('A5', /data:image\/jpeg/.test(im.wall) && im.keys === 1 && im.doc.tipo === 'imagem' && im.doc.cores.length === 3, 'imagem do aparelho vira papel de parede (redesenhada, guardada só aqui)', im.doc);
  ok('A6', /nomes no papel de parede/.test(im.warn), 'foto que atrapalha os nomes: o editor avisa', im.warn);
  await p.click('.ctw [data-act="corrigir"]'); await p.waitForTimeout(400);
  ok('A7', await p.evaluate(() => document.querySelector('.ctw').innerText.trim() === '' && JSON.parse(localStorage.getItem('paapeos.aparencia')).temas.at(-1).doc.papel.veu > 0), '"Corrigir" suaviza a imagem com um véu');
  await daArquivo(p, '[data-act="foto"]', { name: 'f.svg', mimeType: 'image/svg+xml', buffer: Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" onload="alert(1)"/>') });
  ok('A8', /PNG/.test(await toastNow(p)), 'SVG e outros tipos não entram como imagem', await toastNow(p));
  await p.reload(); await p.waitForTimeout(600);
  ok('A9', await p.evaluate(() => /data:image\/jpeg/.test(document.querySelector('#wall').style.backgroundImage)), 'a imagem continua depois de recarregar');
  // dado guardado adulterado
  await p.evaluate(() => { const a = JSON.parse(localStorage.getItem('paapeos.aparencia')); a.temas[0].doc.cores.texto = 'red;}'; a.temas[0].doc.base = 'x'; a.tema = '__proto__'; a.auto.clara = 'constructor'; localStorage.setItem('paapeos.aparencia', JSON.stringify(a)); });
  await p.reload(); await p.waitForTimeout(600);
  ok('A10', await os(p, '--acc') === '#0b7d77', 'aparência guardada e adulterada é saneada ao abrir, sem erro');
  await p.evaluate(() => localStorage.setItem('paapeos.aparencia', '{{{')); await p.reload(); await p.waitForTimeout(600);
  ok('A11', await os(p, '--acc') === '#0b7d77' && await p.evaluate(() => document.querySelectorAll('#dock .di').length) === 11, 'aparência ilegível volta ao padrão');
  await p.context().close();
});

group('celular', async b => {
  const p = await open(b, { v: 'm' }); await ajM(p); await editar(p);
  const small = () => p.evaluate(() => [...document.querySelectorAll('.mapp button, .mapp input')].filter(e => { const r = e.getBoundingClientRect(); return r.width > 1 && (r.width < 43.5 || r.height < 43.5); }).map(e => (e.className || e.id || e.type) + ' ' + Math.round(e.getBoundingClientRect().width) + 'x' + Math.round(e.getBoundingClientRect().height)));
  let s = await small(); const larg = () => p.evaluate(() => { const b = document.querySelector('.mapp .wb'); return b.scrollWidth - b.clientWidth; });
  ok('M1', await p.evaluate(() => !!document.querySelector('.pv .mini') && document.querySelector('.pv').getBoundingClientRect().height > 150), 'no celular o editor mostra a prévia no alto');
  const c0 = await p.evaluate(() => document.querySelector('.pv .mini').getAttribute('style'));
  await mexe(p, '#rg-ca', 0); const c1 = await p.evaluate(() => document.querySelector('.pv .mini').getAttribute('style'));
  ok('M2', c0 !== c1, 'a prévia acompanha o dedo no controle');
  await p.click('[data-act="maisCores"]'); await p.click('[data-v="cores.texto"]'); await p.waitForTimeout(250); s = s.concat(await small());
  ok('M3', s.length === 0 && await larg() <= 0, 'editor com alvos de 44 px e sem rolar para o lado', [...new Set(s)].join(', ') + ' sobra ' + await larg());
  await p.evaluate(() => history.back()); await p.waitForTimeout(350);
  ok('M4', await p.evaluate(() => document.querySelector('.mapp h1').textContent) === 'Temas', 'o voltar do aparelho sai do editor para a lista');
  s = await small(); ok('M5', s.length === 0, 'lista de temas com alvos de 44 px', s.join());
  await p.context().close();
  const q = await open(b, { v: 'm', q: { theme: 'cyberpunk' } }); await ajM(q); await q.waitForTimeout(200);
  const f = await q.evaluate(() => { const w = document.querySelector('.mapp .wb'), r = document.querySelector('.mapp .tms [aria-pressed="true"] .mq').getBoundingClientRect(); return { sobra: w.scrollWidth - w.clientWidth, esq: Math.round(r.left), dir: Math.round(r.right), tela: innerWidth }; });
  ok('M6', f.sobra <= 0 && f.esq >= 0 && f.dir <= f.tela, 'Aparência no celular não rola para o lado, e o tema em uso aparece inteiro na fileira', f);
  await editar(q);
  const anel = await q.evaluate(() => getComputedStyle(document.querySelector('.swt.outra[aria-pressed="true"] i')).boxShadow);
  ok('M7', /0px 0px 0px 5px/.test(anel), 'a cor de destaque própria aparece marcada como escolhida', anel);
  await q.context().close();
});

group('teclado', async b => {
  const p = await open(b, {}); await ajD(p);
  await p.focus('.tms [data-v="cyberpunk"]'); await p.keyboard.press('Enter'); await settle(p, 400);
  ok('T1', await p.evaluate(() => document.activeElement.dataset.v) === 'cyberpunk' && await os(p, '--focus') === '#c6ff3d', 'Enter no tema aplica; o foco fica nele, com a cor de foco do tema');
  await p.focus('[data-go="temas"]'); await p.keyboard.press('Enter'); await p.waitForTimeout(300); await p.focus('[data-act="editar"]'); await p.keyboard.press('Enter'); await p.waitForTimeout(300);
  await p.focus('#rg-ca'); for (let i = 0; i < 5; i++) await p.keyboard.press('ArrowRight');
  ok('T2', (await lerT(p)).cantos === 45, 'os controles andam com as setas', (await lerT(p)).cantos);
  await p.keyboard.press('Escape'); await p.waitForTimeout(250);
  ok('T3', await p.evaluate(() => !!document.querySelector('.win')), 'Esc não fecha a janela à toa');
  await p.context().close();
});

(async () => {
  const b = await chromium.launch();
  for (const [k, f] of G) { if (only && !only.test(k)) continue; try { await f(b); } catch (e) { ok(k, false, 'o roteiro quebrou', e.message.split('\n').slice(0, 3).join(' ')); } }
  await b.close();
  if (!only) ok('Z', errs.length === 0, 'nenhum erro de página, de console nem pedido de rede', [...new Set(errs)].slice(0, 4).join(' | '));
  console.log(`\nTOTAL ${n} verificações, ${fails} falha(s)`);
})();
