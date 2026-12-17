'use strict';
/* ---------- temas: um tema é DADO (ver TEMAS.md) ----------
   Este módulo não toca na página: formato, validação, contraste, papéis de parede e a tradução para variáveis de estilo.
   Tudo o que chega ao CSS sai daqui, montado a partir de números e cores #rrggbb já validados. */
const FORMATO = 'paapeos.tema', VERSAO = 1, MAX_TEXTO = 32768, MAX_NOME = 24;
const CORES = ['destaque', 'sobreDestaque', 'destaqueTexto', 'destaqueBrilho', 'superficie', 'fundo', 'texto', 'textoSecundario', 'textoNoPapel', 'atencao', 'foco'];
const MOVS = ['mola', 'suave', 'glitch', 'nenhum'];
const PAPEIS = ['mare', 'duna', 'bruma', 'cidade', 'horizonte', 'circuito', 'vidraca', 'orbita'];
const EMBUTIDOS = {
  claro: {
    formato: FORMATO, versao: VERSAO, nome: 'Claro', base: 'clara',
    cores: { destaque: '#0b7d77', sobreDestaque: '#ffffff', destaqueTexto: '#0a6b66', destaqueBrilho: '#39b8b0', superficie: '#f7f9f9', fundo: '#f3f5f5', texto: '#111a20', textoSecundario: '#44525c', textoNoPapel: '#0d1b22', atencao: '#f2a31b', foco: '#0d1b22' },
    transparencia: 50, cantos: 100, brilho: { forca: 0, cor: '#39b8b0', cor2: '#0b7d77' }, movimento: 'mola', papel: { tipo: 'embutido', nome: 'mare', veu: 0 },
  },
  escuro: {
    formato: FORMATO, versao: VERSAO, nome: 'Escuro', base: 'escura',
    cores: { destaque: '#0b7d77', sobreDestaque: '#ffffff', destaqueTexto: '#62d6cd', destaqueBrilho: '#39b8b0', superficie: '#141a1f', fundo: '#12171b', texto: '#eef3f6', textoSecundario: '#b7c3cb', textoNoPapel: '#f3f8fa', atencao: '#f2a31b', foco: '#ffffff' },
    transparencia: 50, cantos: 100, brilho: { forca: 0, cor: '#39b8b0', cor2: '#0b7d77' }, movimento: 'mola', papel: { tipo: 'embutido', nome: 'mare', veu: 0 },
  },
  cyberpunk: {
    formato: FORMATO, versao: VERSAO, nome: 'Cyberpunk', base: 'escura',
    cores: { destaque: '#ff2f92', sobreDestaque: '#16000c', destaqueTexto: '#5cf2ff', destaqueBrilho: '#27e3ff', superficie: '#0c0a1c', fundo: '#08070f', texto: '#f0f4ff', textoSecundario: '#b4bfe6', textoNoPapel: '#f6fbff', atencao: '#ffb52e', foco: '#c6ff3d' },
    transparencia: 45, cantos: 40, brilho: { forca: 70, cor: '#ff2f92', cor2: '#27e3ff' }, movimento: 'glitch', papel: { tipo: 'embutido', nome: 'cidade', veu: 0 },
  },
  /* Cores de temas livres do mundo Linux, com crédito em TEMAS.md. Só as cores vêm deles; os papéis são nossos. */
  synthwave: {
    formato: FORMATO, versao: VERSAO, nome: 'Synthwave', base: 'escura',
    cores: { destaque: '#ff7edb', sobreDestaque: '#2a0a22', destaqueTexto: '#36f9f6', destaqueBrilho: '#f97e72', superficie: '#241b2f', fundo: '#171520', texto: '#ffffff', textoSecundario: '#cbc3e0', textoNoPapel: '#ffffff', atencao: '#fede5d', foco: '#36f9f6' },
    transparencia: 65, cantos: 90, brilho: { forca: 55, cor: '#ff7edb', cor2: '#36f9f6' }, movimento: 'suave', papel: { tipo: 'embutido', nome: 'horizonte', veu: 0 },
  },
  cyberdream: {
    formato: FORMATO, versao: VERSAO, nome: 'Cyberdream', base: 'escura',
    cores: { destaque: '#5ef1ff', sobreDestaque: '#04181b', destaqueTexto: '#5ef1ff', destaqueBrilho: '#ff5ef1', superficie: '#16181a', fundo: '#101214', texto: '#ffffff', textoSecundario: '#b9c0cc', textoNoPapel: '#ffffff', atencao: '#ffbd5e', foco: '#f1ff5e' },
    transparencia: 75, cantos: 55, brilho: { forca: 40, cor: '#5ef1ff', cor2: '#ff5ef1' }, movimento: 'suave', papel: { tipo: 'embutido', nome: 'circuito', veu: 0 },
  },
  tokyonight: {
    formato: FORMATO, versao: VERSAO, nome: 'Tokyo Night', base: 'escura',
    cores: { destaque: '#7aa2f7', sobreDestaque: '#10121c', destaqueTexto: '#7dcfff', destaqueBrilho: '#bb9af7', superficie: '#1a1b26', fundo: '#16161e', texto: '#d5dcfa', textoSecundario: '#b3bbdf', textoNoPapel: '#ffffff', atencao: '#e0af68', foco: '#7dcfff' },
    transparencia: 80, cantos: 100, brilho: { forca: 20, cor: '#7aa2f7', cor2: '#bb9af7' }, movimento: 'mola', papel: { tipo: 'embutido', nome: 'vidraca', veu: 0 },
  },
  fluoromachine: {
    formato: FORMATO, versao: VERSAO, nome: 'Fluoromachine', base: 'escura',
    cores: { destaque: '#fc199a', sobreDestaque: '#17000d', destaqueTexto: '#61e2ff', destaqueBrilho: '#af6df9', superficie: '#1c1528', fundo: '#130e1c', texto: '#ffffff', textoSecundario: '#c9bcdf', textoNoPapel: '#ffffff', atencao: '#ffcc00', foco: '#61e2ff' },
    transparencia: 60, cantos: 70, brilho: { forca: 60, cor: '#fc199a', cor2: '#61e2ff' }, movimento: 'glitch', papel: { tipo: 'embutido', nome: 'orbita', veu: 0 },
  },
};
const padraoDa = base => EMBUTIDOS[base === 'escura' ? 'escuro' : 'claro'];

/* ---------- validação: o que entra é sempre desconfiado ---------- */
const tem = (o, k) => Object.prototype.hasOwnProperty.call(o, k);
const ehObj = o => !!o && typeof o === 'object' && !Array.isArray(o);
const limpaNome = s => String(s).replace(/[\u0000-\u001f\u007f-\u009f\u200b-\u200f\u2028-\u202e\u2066-\u2069\ufeff]/g, ' ').replace(/\s+/g, ' ').trim();
/* devolve { tema } só com campos conhecidos, ou { erro } numa frase que diz qual campo está errado */
function lerTema(x) {
  const erro = m => { throw new Error(m); };
  const cor = (v, onde) => typeof v === 'string' && /^#[0-9a-fA-F]{6}$/.test(v) ? v.toLowerCase() : erro(`A cor "${onde}" precisa ser do tipo #rrggbb.`);
  const num = (v, a, b, onde) => typeof v === 'number' && Number.isFinite(v) && v >= a && v <= b ? Math.round(v) : erro(`"${onde}" precisa ser um número de ${a} a ${b}.`);
  const um = (v, l, onde) => typeof v === 'string' && l.includes(v) ? v : erro(`"${onde}" precisa ser um destes: ${l.join(', ')}.`);
  const op = (o, k, f, d) => tem(o, k) ? f(o[k]) : d;
  const obj = (v, onde) => ehObj(v) ? v : erro(`"${onde}" está no formato errado.`);
  const lista = (v, onde) => Array.isArray(v) && v.length >= 2 && v.length <= 3 ? v.map((c, i) => cor(c, onde + ' ' + (i + 1))) : erro(`"${onde}" precisa ter 2 ou 3 cores.`);
  try {
    if (!ehObj(x) || !tem(x, 'formato') || x.formato !== FORMATO) erro('Este arquivo não é um tema do paapeOS.');
    if (!tem(x, 'versao') || !Number.isInteger(x.versao) || x.versao < 1) erro('O tema não diz a versão do formato.');
    if (x.versao > VERSAO) erro('Este tema é de uma versão mais nova do paapeOS.');
    const nome = tem(x, 'nome') && typeof x.nome === 'string' ? limpaNome(x.nome) : '';
    if (!nome || nome.length > MAX_NOME) erro(`O nome precisa ter de 1 a ${MAX_NOME} letras.`);
    const base = um(tem(x, 'base') ? x.base : '', ['clara', 'escura'], 'base'), D = padraoDa(base);
    const c = op(x, 'cores', v => obj(v, 'cores'), {}), cores = {};
    for (const k of CORES) cores[k] = op(c, k, v => cor(v, k), D.cores[k]);
    const b = op(x, 'brilho', v => obj(v, 'brilho'), {});
    const p = op(x, 'papel', v => obj(v, 'papel'), D.papel), tipo = um(tem(p, 'tipo') ? p.tipo : '', ['embutido', 'degrade', 'imagem'], 'papel.tipo');
    const papel = { tipo };
    if (tipo === 'embutido') papel.nome = um(tem(p, 'nome') ? p.nome : '', PAPEIS, 'papel.nome');
    else papel.cores = lista(tem(p, 'cores') ? p.cores : null, 'papel.cores');
    if (tipo === 'degrade') papel.angulo = op(p, 'angulo', v => num(v, 0, 360, 'papel.angulo'), 180);
    if (tipo === 'imagem' && tem(p, 'ref') && typeof p.ref === 'string' && /^[a-z0-9]{1,16}$/.test(p.ref)) papel.ref = p.ref;
    papel.veu = op(p, 'veu', v => num(v, 0, 80, 'papel.veu'), 0);
    return { tema: {
      formato: FORMATO, versao: VERSAO, nome, base, cores,
      transparencia: op(x, 'transparencia', v => num(v, 0, 100, 'transparencia'), D.transparencia),
      cantos: op(x, 'cantos', v => num(v, 0, 150, 'cantos'), D.cantos),
      brilho: { forca: op(b, 'forca', v => num(v, 0, 100, 'brilho.forca'), 0), cor: op(b, 'cor', v => cor(v, 'brilho.cor'), cores.destaqueBrilho), cor2: op(b, 'cor2', v => cor(v, 'brilho.cor2'), cores.destaque) },
      movimento: op(x, 'movimento', v => um(v, MOVS, 'movimento'), D.movimento), papel,
    } };
  } catch (e) { return { erro: e.message }; }
}
function lerTexto(tx) {
  if (typeof tx !== 'string' || tx.length > MAX_TEXTO) return { erro: 'O arquivo é grande demais para ser um tema.' };
  let o; try { o = JSON.parse(tx.replace(/^\ufeff/, '')); } catch (e) { return { erro: 'O arquivo não é um JSON válido.' }; }
  const r = lerTema(o);
  if (r.tema) delete r.tema.papel.ref; /* a imagem mora no aparelho: a referência de outro não vale aqui */
  return r;
}
function textoDoTema(t) { const o = JSON.parse(JSON.stringify(t)); delete o.papel.ref; return JSON.stringify(o, null, 2) + '\n'; }

/* ---------- cor e contraste (WCAG 2) ---------- */
const rgbDe = h => [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16));
const hexDe = c => '#' + c.map(v => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0')).join('');
const mistura = (a, b, p) => a.map((v, i) => v * p + b[i] * (1 - p));
const lin = v => { v /= 255; return v <= .03928 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4; };
const lum = c => .2126 * lin(c[0]) + .7152 * lin(c[1]) + .0722 * lin(c[2]);
const razao = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + .05) / (Math.min(x, y) + .05); };
function hslDe(h) {
  const [r, g, b] = rgbDe(h).map(v => v / 255), M = Math.max(r, g, b), m = Math.min(r, g, b), l = (M + m) / 2, d = M - m;
  if (!d) return [0, 0, l * 100];
  const s = d / (1 - Math.abs(2 * l - 1)), q = M === r ? ((g - b) / d + 6) % 6 : M === g ? (b - r) / d + 2 : (r - g) / d + 4;
  return [q * 60, s * 100, l * 100];
}
function deHsl(h, s, l) {
  s /= 100; l /= 100;
  const f = n => { const k = (n + h / 30) % 12; return 255 * (l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1))); };
  return hexDe([f(0), f(8), f(4)]);
}
const ESCURO_PRETO = '#0b0d10', CLARO_BRANCO = '#ffffff';
const legivelSobre = h => razao(rgbDe(CLARO_BRANCO), rgbDe(h)) >= 4.5 ? CLARO_BRANCO : ESCURO_PRETO;

/* ---------- vidro: um número só (transparência) vira opacidade, desfoque e reforço do texto ---------- */
function vidro(tr) {
  const t = Math.max(0, Math.min(100, tr)) / 100, ex = Math.round(Math.max(0, t - .5) * 200);
  return { ga: 1 - .38 * t, gd: .72 - .52 * t, gb: Math.round(6 + 44 * t), tm: ex, tma: Math.min(100, 22 + ex), gw: Math.min(1, 1 - .38 * t + .08) };
}

/* ---------- o que o editor mede ---------- */
/* am: amostras do papel de parede, { tudo: [[r,g,b]...], texto: [[r,g,b]...] } (texto = onde ficam a barra e os nomes) */
const p5 = (a, f) => { const r = a.map(f).sort((x, y) => x - y); return r.length ? r[Math.floor(r.length * .05)] : 21; };
function fundosDeVidro(t, am) {
  const s = rgbDe(t.cores.superficie), a = vidro(t.transparencia).ga;
  /* sempre valem: o fundo opaco do celular e o vidro sobre um app todo escuro ou todo claro */
  return [rgbDe(t.cores.fundo), mistura(s, [20, 23, 27], a), mistura(s, [241, 243, 244], a), ...am.tudo.map(w => mistura(s, w, a))];
}
function corNoVidro(t, k, h) {
  const v = vidro(t.transparencia), ink = rgbDe(t.cores.texto);
  return k === 'texto' ? rgbDe(h) : mistura(ink, rgbDe(h), (k === 'textoSecundario' ? v.tm : v.tma) / 100);
}
const comVeu = (t, w) => mistura(t.base === 'escura' ? [0, 0, 0] : [255, 255, 255], w, t.papel.veu / 100);
const NOMES_TX = { texto: 'texto', textoSecundario: 'texto secundário', destaqueTexto: 'links', sobreDestaque: 'texto dos botões', textoNoPapel: 'nomes no papel de parede' };
function medir(t, am0) {
  const am = { tudo: am0.tudo.map(w => comVeu(t, w)), texto: am0.texto.map(w => comVeu(t, w)) }, r = {};
  const fv = fundosDeVidro(t, am), fixos = fv.slice(0, 3), resto = fv.slice(3);
  for (const k of ['texto', 'textoSecundario', 'destaqueTexto']) { const c = corNoVidro(t, k, t.cores[k]); r[k] = Math.min(...fixos.map(b => razao(c, b)), p5(resto, b => razao(c, b))); }
  r.sobreDestaque = razao(rgbDe(t.cores.sobreDestaque), rgbDe(t.cores.destaque));
  const n = rgbDe(t.cores.textoNoPapel); r.textoNoPapel = p5(am.texto, b => razao(n, b));
  return r;
}
const AA = 4.5;
const falhas = (t, am) => { const m = medir(t, am); return Object.keys(NOMES_TX).filter(k => m[k] < AA).map(k => ({ k, r: m[k] })); };
/* muda o mínimo: primeiro a luz da própria cor; só quando nenhuma cor resolve, mexe no vidro ou no véu */
function corrigir(t0, am) {
  const t = JSON.parse(JSON.stringify(t0)), M = k => medir(t, am)[k];
  const ajusta = k => {
    const orig = t.cores[k], [h, s, l] = hslDe(orig); let melhor = [M(k), orig];
    for (let d = 1; d <= 100; d++) for (const l2 of [l - d, l + d]) {
      if (l2 <= -1 || l2 >= 101) continue;
      t.cores[k] = deHsl(h, s, Math.max(0, Math.min(100, l2)));
      const r = M(k); if (r >= AA + .1) return true; if (r > melhor[0]) melhor = [r, t.cores[k]];
    }
    t.cores[k] = melhor[1]; return melhor[0] >= AA;
  };
  /* vidro claro com fundo escuro (ou o contrário): nenhum texto serve aos dois, então o fundo se aproxima do vidro */
  const cabeTexto = () => [[0, 0, 0], [255, 255, 255]].some(c => ['superficie', 'fundo'].every(k => razao(c, rgbDe(t.cores[k])) >= AA + .4));
  for (let p = 1; p <= 10 && !cabeTexto(); p++) t.cores.fundo = hexDe(mistura(rgbDe(t0.cores.superficie), rgbDe(t0.cores.fundo), p / 10));
  for (let volta = 0; volta < 3; volta++) for (const { k } of falhas(t, am)) {
    if (k === 'sobreDestaque') { if (!ajusta(k)) t.cores[k] = legivelSobre(t.cores.destaque); continue; }
    while (!ajusta(k)) {
      if (k === 'textoNoPapel') { if (t.papel.veu >= 80) break; t.papel.veu = Math.min(80, t.papel.veu + 5); }
      else { if (t.transparencia <= 0) break; t.transparencia = Math.max(0, t.transparencia - 5); }
    }
  }
  return t;
}

/* ---------- destaque: de uma cor só, saem as quatro ---------- */
const DESTAQUES = [
  ['mare', 'Maré', '#0b7d77', '#0a6b66', '#62d6cd', '#39b8b0'], ['coral', 'Coral', '#c2452f', '#a53a27', '#ff9c88', '#f08268'], ['ambar', 'Âmbar', '#96600a', '#7f5200', '#f1ba55', '#e0a23a'],
  ['violeta', 'Violeta', '#6a4de0', '#5a3fd0', '#b6a6ff', '#9d88f5'], ['azul', 'Azul', '#1f66d6', '#1a57b8', '#8db8ff', '#6ea2f2'], ['grafite', 'Grafite', '#4b5560', '#3e4750', '#c6cfd7', '#8b97a3'],
];
function poeDestaque(t, cor) {
  const d = DESTAQUES.find(x => x[2] === cor), esc = t.base === 'escura', C = t.cores, antes = C.destaqueBrilho;
  C.destaque = cor; C.sobreDestaque = legivelSobre(cor);
  if (d) { C.destaqueTexto = esc ? d[4] : d[3]; C.destaqueBrilho = d[5]; }
  else {
    const [h, s, l] = hslDe(cor), sf = rgbDe(C.superficie); let x = l;
    while (x > 2 && x < 98 && razao(rgbDe(deHsl(h, s, x)), sf) < 6) x += esc ? 2 : -2;
    C.destaqueTexto = deHsl(h, s, x); C.destaqueBrilho = deHsl(h, s, Math.max(l, 62));
  }
  t.brilho.cor = t.brilho.forca ? cor : C.destaqueBrilho; if (t.brilho.cor2 === antes && !t.brilho.forca) t.brilho.cor2 = cor;
}
/* trocar a base troca os neutros juntos: texto claro sobre superfície clara não ajuda ninguém */
function poeBase(t, base) {
  if (t.base === base) return;
  const D = padraoDa(base).cores, cor = t.cores.destaque, sob = t.cores.sobreDestaque;
  t.base = base;
  for (const k of ['superficie', 'fundo', 'texto', 'textoSecundario', 'textoNoPapel', 'foco']) t.cores[k] = D[k];
  poeDestaque(t, cor); t.cores.sobreDestaque = sob;
}

/* ---------- variáveis de estilo ---------- */
const rgba = (h, a) => `rgb(${rgbDe(h).join(' ')}/${(+a).toFixed(3)})`;
function variaveis(t) {
  const C = t.cores, v = vidro(t.transparencia), f = t.brilho.forca / 100, a = t.brilho.cor, b = t.brilho.cor2, esc = t.base === 'escura', nada = '0 0 0 0 transparent';
  return {
    '--acc': C.destaque, '--on-acc': C.sobreDestaque, '--acc-textb': C.destaqueTexto, '--acc-hi': C.destaqueBrilho,
    '--surf': rgbDe(C.superficie).join(' '), '--bg': C.fundo, '--ink': C.texto, '--ink2b': C.textoSecundario, '--on-wall': C.textoNoPapel,
    '--warn': C.atencao, '--on-warn': legivelSobre(C.atencao) === CLARO_BRANCO ? CLARO_BRANCO : '#3b2600', '--focus': C.foco,
    '--ga': v.ga.toFixed(3), '--gd': v.gd.toFixed(3), '--gb': v.gb + 'px', '--tm': v.tm + '%', '--tma': v.tma + '%', '--gw': v.gw.toFixed(3),
    /* cor que se lê sempre, para o aviso de contraste e o Corrigir, seja qual for o tema */
    '--safe': legivelSobre(C.superficie), '--safe2': legivelSobre(C.fundo),
    '--r': (t.cantos / 100).toFixed(2),
    /* brilho: fio de luz por dentro da borda e halo por fora, nas duas cores */
    '--neon': f ? `inset 0 1px 0 ${rgba(b, .75 * f)},inset 0 0 0 1px ${rgba(a, .42 * f)},0 0 ${Math.round(10 + 26 * f)}px -4px ${rgba(a, .5 * f)}` : nada,
    '--neon-on': f ? `inset 0 1px 0 ${rgba(b, .95 * f)},inset 0 0 0 1px ${rgba(b, .55 * f)},0 0 ${Math.round(16 + 44 * f)}px -6px ${rgba(b, .6 * f)},0 0 ${Math.round(30 + 70 * f)}px -10px ${rgba(a, .6 * f)}` : nada,
    '--neon-ic': f ? `0 0 0 1px ${rgba(b, .28 * f)},0 2px ${Math.round(6 + 14 * f)}px -2px ${rgba(a, .55 * f)}` : nada,
    '--neon-dot': f ? `0 0 ${Math.round(4 + 8 * f)}px 1px ${rgba(b, .9 * f)}` : nada,
    '--wall-glow': esc ? (f ? `0 1px 3px rgb(0 0 0/.9),0 0 ${Math.round(6 + 8 * f)}px ${rgba(a, .6 * f)}` : '0 1px 10px rgba(0,0,0,.55)') : '0 0 12px rgba(255,255,255,.55)',
    '--aura': f ? `radial-gradient(120% 46% at 100% 0,${rgba(a, .17 * f)},transparent 72%),radial-gradient(90% 40% at 0 100%,${rgba(b, .10 * f)},transparent 72%)` : 'none',
  };
}

/* ---------- papéis de parede: todos desenhados aqui, nenhum arquivo de fora ---------- */
const uriSvg = svg => `url("data:image/svg+xml,${encodeURIComponent(svg).replace(/'/g, '%27')}")`;
function ondas(name, dk) {
  const P = {
    mare: dk
      ? { sky: ['#0a1320', '#0d2230', '#10303c'], glow: '#2a8f8a', go: .5, sun: '#bfeee6', so: .16, L: ['#0f3542', '#0e404c', '#0c4a55', '#0a545e', '#085d66'] }
      : { sky: ['#f6eee4', '#f3e6da', '#e3eeee'], glow: '#ffd2a8', go: .95, sun: '#fff6ea', so: .9, L: ['#cfe7e6', '#b7dcdc', '#9ed0d2', '#86c4c8', '#70b8be'] },
    duna: dk
      ? { sky: ['#15101a', '#231824', '#3a2226'], glow: '#c2553a', go: .42, sun: '#ffd9b0', so: .14, L: ['#3d2428', '#46282a', '#4e2c2b', '#57302c', '#5f342d'] }
      : { sky: ['#f4ecf0', '#f8e6da', '#f7dcc4'], glow: '#ffc79a', go: .9, sun: '#fff3e2', so: .95, L: ['#f3d3b6', '#eec5a4', '#e8b792', '#e1a981', '#d99c72'] },
  }[name];
  const paths = name === 'mare' ? [
    'M0,560 C220,500 420,612 700,560 S1180,468 1440,540 V900 H0Z', 'M0,640 C260,598 520,702 800,640 S1240,578 1440,630 V900 H0Z',
    'M0,716 C300,670 560,762 860,716 S1260,668 1440,702 V900 H0Z', 'M0,786 C280,750 620,822 900,780 S1300,748 1440,776 V900 H0Z',
    'M0,850 C320,824 640,882 940,850 S1320,828 1440,846 V900 H0Z',
  ] : [
    'M0,600 C320,470 620,520 900,610 S1300,640 1440,560 V900 H0Z', 'M0,690 C240,640 520,560 820,660 S1220,720 1440,640 V900 H0Z',
    'M0,740 C360,700 600,660 900,730 S1280,770 1440,720 V900 H0Z', 'M0,800 C300,760 700,750 980,800 S1320,820 1440,790 V900 H0Z',
    'M0,856 C380,830 660,838 960,858 S1340,862 1440,848 V900 H0Z',
  ];
  const sx = name === 'mare' ? 1130 : 300, sy = name === 'mare' ? 310 : 380;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="900" viewBox="0 0 1440 900" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="s" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${P.sky[0]}"/><stop offset=".5" stop-color="${P.sky[1]}"/><stop offset="1" stop-color="${P.sky[2]}"/></linearGradient><radialGradient id="g" cx="${sx}" cy="${sy}" r="560" gradientUnits="userSpaceOnUse"><stop offset="0" stop-color="${P.glow}" stop-opacity="${P.go}"/><stop offset="1" stop-color="${P.glow}" stop-opacity="0"/></radialGradient><filter id="b"><feGaussianBlur stdDeviation="1.2"/></filter><filter id="sb" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="5"/></filter></defs><rect width="1440" height="900" fill="url(#s)"/><rect width="1440" height="900" fill="url(#g)"/><circle cx="${sx}" cy="${sy}" r="58" fill="${P.sun}" opacity="${P.so}" filter="url(#sb)"/><g filter="url(#b)">${paths.map((d, i) => `<path d="${d}" fill="${P.L[i]}"/>`).join('')}</g></svg>`;
}
/*CIDADE*/
const BRUMA = { true: ['#22365c', '#3a2a5e', '#12424a', '#0c1018'], false: ['#d7e4fb', '#e9dcf8', '#cfeeea', '#eef1f6'] };
const CACHE_P = new Map();
/* imagens(ref) devolve o endereço data: da imagem guardada neste aparelho, ou nada */
function papelCss(p, dk, imagens) {
  if (p.tipo === 'embutido') {
    const k = p.nome + dk;
    if (!CACHE_P.has(k)) {
      const B = BRUMA[dk];
      CACHE_P.set(k, p.nome === 'bruma'
        ? `radial-gradient(90% 70% at 18% 20%,${B[0]} 0,transparent 60%),radial-gradient(80% 70% at 86% 30%,${B[1]} 0,transparent 62%),radial-gradient(90% 80% at 60% 100%,${B[2]} 0,transparent 60%),linear-gradient(${B[3]},${B[3]})`
        : uriSvg(p.nome === 'cidade' ? cidade(dk) : p.nome === 'mare' || p.nome === 'duna' ? ondas(p.nome, dk) : fundoNeon(p.nome, dk)));
    }
    return CACHE_P.get(k);
  }
  const d = p.tipo === 'imagem' && p.ref && imagens ? imagens(p.ref) : null;
  return d ? `url("${d}")` : `linear-gradient(${p.tipo === 'degrade' ? p.angulo : 180}deg,${p.cores.join(',')})`;
}
/* cores que se conhecem sem desenhar; null = precisa desenhar para medir */
function amostraDireta(p, dk) {
  if (p.tipo === 'embutido') return p.nome === 'bruma' ? { tudo: BRUMA[dk].map(rgbDe), texto: BRUMA[dk].map(rgbDe) } : null;
  if (p.tipo === 'imagem' && p.ref) return null;
  const c = p.cores.map(rgbDe), o = [];
  for (let i = 0; i < c.length - 1; i++) for (let k = 0; k <= 8; k++) o.push(mistura(c[i + 1], c[i], k / 8));
  return { tudo: o, texto: o };
}
