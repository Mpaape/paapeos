/* Horizonte, Circuito, Vidraça e Órbita: desenhos originais, por código e com semente fixa. Sem letras, marcas nem imagens.
   O terço de baixo é sempre calmo: é onde ficam os nomes. */
function fundoNeon(nome, dk) {
  let sd = { horizonte: 7, circuito: 41, vidraca: 93, orbita: 12 }[nome];
  const rn = () => { sd = (sd + 0x6D2B79F5) | 0; let t = Math.imul(sd ^ (sd >>> 15), 1 | sd); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
  const en = (a, b) => a + (b - a) * rn(), um = a => a[Math.floor(rn() * a.length)], n1 = v => +v.toFixed(1);
  const o = [], P = {
    horizonte: dk ? { ceu: ['#0d0820', '#241b45', '#6a2470', '#1a1030'], N: ['#ff7edb', '#36f9f6', '#fede5d', '#f97e72'], chao: '#120a22', serra: ['#2a1747', '#1a0f30'] }
      : { ceu: ['#dfe3fb', '#f0dcf3', '#ffdccf', '#eee4f6'], N: ['#e89ad0', '#7fcfd6', '#ffe6a8', '#ffb5a5'], chao: '#eee6f6', serra: ['#d9c9ea', '#e4d8f0'] },
    circuito: dk ? { ceu: ['#0c0e11', '#12171b', '#0f1c22', '#0b0d10'], N: ['#5ef1ff', '#ff5ef1', '#5ea1ff', '#bd5eff'], tr: '#2c3942' }
      : { ceu: ['#f2f6f8', '#eaf1f4', '#e2eef1', '#f1f5f7'], N: ['#5cc3cf', '#d98fd2', '#86aee6', '#b79be0'], tr: '#cbd8de' },
    vidraca: dk ? { ceu: ['#0f1019', '#1a1b2e', '#262a4a', '#12131c'], N: ['#7aa2f7', '#bb9af7', '#f7768e', '#2ac3de', '#ff9e64'], ag: '#dfe8ff' }
      : { ceu: ['#e6eaf6', '#dfe5f7', '#ebe2f3', '#eff1f7'], N: ['#a9c0f5', '#cdb9f4', '#f5b8c4', '#a3dbe6', '#fbcfae'], ag: '#ffffff' },
    orbita: dk ? { ceu: ['#0a0712', '#161024', '#221432', '#0d0916'], N: ['#fc199a', '#61e2ff', '#af6df9', '#ffcc00'], pl: ['#5a2a86', '#160c26'], es: '#e8e4ff' }
      : { ceu: ['#ece8f7', '#f1e6f3', '#fbe6ec', '#f1eef8'], N: ['#eb8fc0', '#8ccbe0', '#bda0ea', '#ecd183'], pl: ['#e3cff3', '#f7eef9'], es: '#b9abd2' },
  }[nome];
  const N = P.N, forca = dk ? 1 : .8;
  const neon = (d, c, w, a = 1) => o.push(`<g fill="none" stroke="${c}" stroke-linecap="round" stroke-linejoin="round"><path d="${d}" stroke-width="${w * 4}" opacity="${n1(.5 * a * forca * 10) / 10}" filter="url(#h)"/><path d="${d}" stroke-width="${w}" opacity="${a * forca}"/></g>`);
  const luz = (x, y, rx, ry, c, a) => o.push(`<ellipse cx="${x}" cy="${y}" rx="${rx}" ry="${ry}" fill="${c}" opacity="${a}" filter="url(#n)"/>`);
  let extra = '';
  o.push('<rect width="1440" height="900" fill="url(#c)"/>');
  if (nome === 'horizonte') {
    for (let i = 0; i < 90; i++) o.push(`<circle cx="${n1(en(0, 1440))}" cy="${n1(en(0, 300))}" r="${n1(en(.5, 1.6))}" fill="${dk ? '#fff' : '#fff'}" opacity="${n1(en(.2, .8) * 10) / 10}"/>`);
    luz(720, 470, 760, 130, N[0], dk ? .5 : .55); luz(720, 360, 320, 260, N[3], dk ? .35 : .5);
    extra = `<linearGradient id="q" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${N[2]}"/><stop offset=".55" stop-color="${N[3]}"/><stop offset="1" stop-color="${N[0]}"/></linearGradient><mask id="m"><rect width="1440" height="900" fill="#fff"/>${[[372, 4], [396, 6], [422, 8], [450, 10], [480, 13]].map(([y, h]) => `<rect x="480" y="${y}" width="480" height="${h}" fill="#000"/>`).join('')}</mask>`;
    o.push('<circle cx="720" cy="350" r="168" fill="url(#q)" mask="url(#m)"/>');
    const serra = (y, h, c, l) => { let d = `M-20 560V${y}`, x = -20; while (x < 1460) { x += en(44, 96); const p = Math.abs(x - 720) / 720; d += `L${n1(x)} ${n1(y - en(.2, 1) * h * (.25 + p))}`; } o.push(`<path d="${d}L1460 560z" fill="${c}"/>`); if (l) neon(d.replace(/^M-20 560V/, 'M-20 '), l, 1.4, .7); };
    serra(512, 150, P.serra[0], null); serra(530, 100, P.serra[1], N[1]);
    o.push(`<rect y="528" width="1440" height="372" fill="${P.chao}"/>`);
    let g = ''; for (let i = -22; i <= 22; i++) g += `M${720 + i * 34} 530L${720 + i * 210} 900`;
    for (let k = 0; k < 12; k++) { const y = n1(530 + 370 * Math.pow(k / 11, 2.1)); g += `M0 ${y}H1440`; }
    o.push(`<g fill="none" stroke="${N[0]}"><path d="${g}" stroke-width="5" opacity="${dk ? .28 : .25}" filter="url(#h)"/><path d="${g}" stroke-width="1.3" opacity="${dk ? .5 : .55}"/></g>`);
    neon('M0 530H1440', N[1], 2, .9);
  }
  if (nome === 'circuito') {
    luz(1020, 260, 460, 260, N[0], dk ? .16 : .35); luz(380, 420, 420, 240, N[1], dk ? .12 : .3);
    let fraco = '', nos = ''; const fortes = [];
    for (let i = 0; i < 74; i++) {
      /* cada trilha segue num sentido só: reta, curva de 45 graus, reta. Nunca volta sobre si */
      let x = Math.round(en(0, 72)) * 20, y = Math.round(en(0, 45)) * 20, d = `M${x} ${y}`, v = rn() < .5; const dx = rn() < .5 ? 20 : -20, dy = rn() < .5 ? 20 : -20;
      for (let k = 0; k < 3; k++) { const l = Math.round(en(2, 9)); if (v) { y += l * dy; d += `V${y}`; } else { x += l * dx; d += `H${x}`; } if (k < 2) { x += dx; y += dy; d += `L${x} ${y}`; } v = !v; }
      if (i % 8 === 0 && y < 560) fortes.push([d, x, y]); else { fraco += d; nos += `M${x - 4} ${y}a4 4 0 1 0 8 0a4 4 0 1 0-8 0`; }
    }
    o.push(`<path d="${fraco}" fill="none" stroke="${P.tr}" stroke-width="2" stroke-linejoin="round"/><path d="${nos}" fill="${dk ? '#0c0e11' : '#f2f6f8'}" stroke="${P.tr}" stroke-width="2"/>`);
    fortes.forEach(([d, x, y], i) => { const c = N[i % 4]; neon(d, c, 2, .85); o.push(`<circle cx="${x}" cy="${y}" r="5" fill="${c}"/>`); });
    const cx = 620, cy = 250, s = 200; let pinos = ''; for (let i = 0; i < 8; i++) { const q = 22 + i * 22; pinos += `M${cx + q} ${cy}v-22M${cx + q} ${cy + s}v22M${cx} ${cy + q}h-22M${cx + s} ${cy + q}h22`; }
    neon(pinos, N[2], 2, .6);
    o.push(`<rect x="${cx}" y="${cy}" width="${s}" height="${s}" rx="18" fill="${dk ? '#101519' : '#f8fbfc'}"/>`);
    neon(`M${cx + 18} ${cy}h${s - 36}q18 0 18 18v${s - 36}q0 18-18 18h${36 - s}q-18 0-18-18v${36 - s}q0-18 18-18z`, N[0], 2.2, .95);
    neon(`M${cx + 62} ${cy + 100}a38 38 0 1 1 76 0a38 38 0 1 1-76 0M${cx + 100} ${cy + 34}v28M${cx + 100} ${cy + 138}v28M${cx + 34} ${cy + 100}h28M${cx + 138} ${cy + 100}h28`, N[1], 2, .9);
  }
  if (nome === 'vidraca') {
    luz(500, 330, 420, 200, N[0], dk ? .35 : .5); luz(1010, 380, 420, 180, N[1], dk ? .32 : .5); luz(760, 560, 620, 70, N[2], dk ? .25 : .4);
    for (let i = 0; i < 58; i++) { const r = en(12, 54), y = 470 + (rn() + rn() - 1) * 240; o.push(`<circle cx="${n1(en(-20, 1460))}" cy="${n1(y)}" r="${n1(r)}" fill="${um(N)}" opacity="${n1(en(.12, .5) * (dk ? 1 : .9) * 100) / 100}" filter="url(#${r > 34 ? 'h' : 'f'})"/>`); }
    let fios = '', gotas = '', brilho = '';
    for (let i = 0; i < 250; i++) { const x = en(0, 1440), y = en(0, 880), r = en(1, 4.6); gotas += `M${n1(x - r)} ${n1(y)}a${n1(r)} ${n1(r * 1.25)} 0 1 0 ${n1(2 * r)} 0a${n1(r)} ${n1(r * 1.25)} 0 1 0 ${n1(-2 * r)} 0`; if (r > 2.6) brilho += `M${n1(x - r * .4)} ${n1(y - r * .5)}h.1`; if (i % 9 === 0) fios += `M${n1(x)} ${n1(y)}q${n1(en(-5, 5))} ${n1(-en(30, 70))} ${n1(en(-4, 4))} ${n1(-en(90, 210))}`; }
    o.push(`<path d="${fios}" fill="none" stroke="${P.ag}" stroke-width="2.6" stroke-linecap="round" opacity="${dk ? .1 : .5}"/><path d="${gotas}" fill="${P.ag}" opacity="${dk ? .2 : .6}"/><path d="${brilho}" stroke="#fff" stroke-width="1.8" stroke-linecap="round" opacity="${dk ? .6 : .9}"/>`);
  }
  if (nome === 'orbita') {
    for (let i = 0; i < 190; i++) o.push(`<circle cx="${n1(en(0, 1440))}" cy="${n1(en(0, 900))}" r="${n1(en(.5, 1.7))}" fill="${P.es}" opacity="${n1(en(.15, .85) * 10) / 10}"/>`);
    luz(820, 320, 520, 240, N[2], dk ? .34 : .5); luz(520, 470, 360, 120, N[0], dk ? .22 : .4);
    extra = `<radialGradient id="q" cx=".34" cy=".28" r=".85"><stop offset="0" stop-color="${P.pl[0]}"/><stop offset="1" stop-color="${P.pl[1]}"/></radialGradient>`;
    const anel = (rx, ry, c, w, a, f) => neon(f ? `M${720 - rx} 340a${rx} ${ry} 0 0 0 ${2 * rx} 0` : `M${720 - rx} 340a${rx} ${ry} 0 0 1 ${2 * rx} 0`, c, w, a);
    o.push('<g transform="rotate(-16 720 340)">'); anel(300, 62, N[1], 2.4, .5, 0); anel(340, 74, N[0], 1.6, .45, 0);
    o.push('<circle cx="720" cy="340" r="150" fill="url(#q)"/>'); neon('M576 300A150 150 0 0 1 790 207', N[0], 2.4, .9);
    anel(300, 62, N[1], 2.4, .95, 1); anel(340, 74, N[0], 1.6, .8, 1); o.push(`<circle cx="1034" cy="368" r="9" fill="${N[3]}"/></g>`);
  }
  o.push('<rect y="500" width="1440" height="400" fill="url(#p)"/>');
  const st = l => l.map(([q, c, a]) => `<stop offset="${q}" stop-color="${c}"${a == null ? '' : ` stop-opacity="${a}"`}/>`).join(''), b = P.ceu[3];
  return `<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="900" viewBox="0 0 1440 900" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="c" x1="0" y1="0" x2="0" y2="1">${st([[0, P.ceu[0]], [.3, P.ceu[1]], [.58, P.ceu[2]], [1, b]])}</linearGradient><linearGradient id="p" x1="0" y1="0" x2="0" y2="1">${st([[0, b, 0], [.35, b, .62], [1, b, .8]])}</linearGradient><filter id="n" x="-60%" y="-120%" width="220%" height="340%"><feGaussianBlur stdDeviation="70"/></filter><filter id="h" x="-40%" y="-40%" width="180%" height="180%"><feGaussianBlur stdDeviation="7"/></filter><filter id="f" x="-40%" y="-40%" width="180%" height="180%"><feGaussianBlur stdDeviation="2"/></filter>${extra}</defs>${o.join('')}</svg>`;
}
