/* Cidade: desenho original, gerado com semente fixa. Letreiros só com formas abstratas: nenhuma letra, marca ou lugar real. */
function cidade(dk) {
  let sd = 20261; const rn = () => { sd = (sd + 0x6D2B79F5) | 0; let t = Math.imul(sd ^ (sd >>> 15), 1 | sd); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; };
  const en = (a, b) => a + (b - a) * rn(), it = (a, b) => Math.round(en(a, b)), um = a => a[Math.floor(rn() * a.length)];
  const P = dk
    ? { ceu: ['#04040d', '#0d0a26', '#2c1150', '#5d1a5e'], nev: '#ff2f92', nev2: '#1fb8ff', L: ['#2b1a52', '#1c1240', '#110c2b', '#090717'], J: ['#ffb668', '#37e2ff', '#ff6bb5', '#b9c6ff'], luz: 1, chao: '#05040d', chuva: '#cfe3ff', ch: .15, N: ['#ff2f92', '#27e3ff', '#9b6bff', '#ff8a3d'] }
    : { ceu: ['#c9d6f1', '#dcd5ee', '#f3d4e2', '#fbe4d6'], nev: '#ffd9ea', nev2: '#d5ecff', L: ['#cfc6e4', '#beb3da', '#b0a6d0', '#a69dc9'], J: ['#fff1d8', '#e4f8ff', '#ffe3f0', '#ffffff'], luz: .55, chao: '#b3abd3', chuva: '#7d7fae', ch: .16, N: ['#e0428f', '#1f9fc4', '#7f5bd6', '#e07a3a'] };
  const o = [], jan = P.J.map(() => ({ a: '', b: '' }));
  /* uma fileira de prédios: um caminho só, com topos retos, em degrau, inclinados e antenas */
  const fila = (cor, y0, y1, w0, w1, vao, janelas) => {
    let d = '', x = -30; const T = [];
    while (x < 1470) {
      const w = it(w0, w1), y = it(y0, y1), k = rn();
      if (k < .34) d += `M${x} 900V${y}h${w}V900z`;
      else if (k < .62) { const s = it(w * .18, w * .32), h = it(14, 46); d += `M${x} 900V${y + h}h${s}V${y}h${w - 2 * s}v${h}h${s}V900z`; }
      else if (k < .82) d += `M${x} 900V${y + it(16, 44)}L${x + w} ${y}V900z`;
      else { const m = Math.round(x + w * en(.3, .7)); d += `M${x} 900V${y}h${w}V900zM${m - 1.5} ${y}v-${it(30, 84)}h3V${y}z`; }
      T.push([x, y, w]);
      if (janelas) {
        const c = Math.floor((w - 14) / 9), L = Math.floor((600 - y - 46) / 12), viva = um([.06, .12, .2, .3]), J = um(jan);
        for (let r = 0; r < L; r++) { const acesa = rn() < .06; for (let i = 0; i < c; i++) if (rn() < (acesa ? .8 : viva * (1 - r / L * .75))) J[rn() < .35 ? 'a' : 'b'] += `M${x + 8 + i * 9} ${y + 46 + r * 12}h4.5v5h-4.5z`; }
      }
      x += w + it(-vao * .5, vao);
    }
    o.push(`<path d="${d}" fill="${cor}"/>`); return T;
  };
  const solta = () => { jan.forEach((j, i) => { if (j.a) o.push(`<path d="${j.a}" fill="${P.J[i]}" opacity="${.85 * P.luz}"/>`); if (j.b) o.push(`<path d="${j.b}" fill="${P.J[i]}" opacity="${.4 * P.luz}"/>`); j.a = j.b = ''; }); };
  const nevoa = (cx, cy, rx, ry, c, a) => o.push(`<ellipse cx="${cx}" cy="${cy}" rx="${rx}" ry="${ry}" fill="${c}" opacity="${a}" filter="url(#n)"/>`);
  /* letreiro: tubo de neon com marcas geométricas; o halo é o mesmo traço, desfocado */
  const neon = (d, c, w, a) => o.push(`<g fill="none" stroke-linecap="round" stroke-linejoin="round"><path d="${d}" stroke="${c}" stroke-width="${w * 3.2}" opacity="${.55 * a * P.luz}" filter="url(#h)"/><path d="${d}" stroke="${c}" stroke-width="${w}" opacity="${a}"/><path d="${d}" stroke="#fff" stroke-width="${(w * .34).toFixed(1)}" opacity="${.75 * a}"/></g>`);
  const marcas = [
    (x, y, s) => `M${x} ${y}h${s}M${x} ${y + s * .4}h${s * .6}M${x} ${y + s * .8}h${s}`,
    (x, y, s) => `M${x + s / 2} ${y}a${s * .42} ${s * .42} 0 1 0 .1 0z`,
    (x, y, s) => `M${x} ${y + s * .8}L${x + s / 2} ${y}L${x + s} ${y + s * .8}z`,
    (x, y, s) => `M${x} ${y}l${s / 2} ${s * .4}l${s / 2} ${-s * .4}M${x} ${y + s * .45}l${s / 2} ${s * .4}l${s / 2} ${-s * .4}`,
    (x, y, s) => `M${x} ${y + s * .4}q${s / 4} ${-s * .6} ${s / 2} 0t${s / 2} 0`,
    (x, y, s) => `M${x} ${y}h${s}v${s * .8}h${-s}z`,
  ];
  const placa = (x, y, w, n, c, c2) => { const s = w - 16, h = n * (s + 7) + 11; o.push(`<rect x="${x}" y="${y}" width="${w}" height="${h}" rx="5" fill="${dk ? '#0a0718' : '#f4eefc'}" opacity="${dk ? .82 : .7}"/>`); neon(`M${x + 4} ${y}h${w - 8}q4 0 4 4v${h - 8}q0 4-4 4h${-(w - 8)}q-4 0-4-4v${-(h - 8)}q0-4 4-4z`, c, 2, .9); let m = -1; for (let i = 0; i < n; i++) { let k; do k = Math.floor(rn() * marcas.length); while (k === m); m = k; neon(marcas[k](x + 8, y + 10 + i * (s + 7), s), i % 2 ? c2 : c, 2.6, .95); } };

  o.push('<rect width="1440" height="900" fill="url(#c)"/>');
  nevoa(930, 500, 620, 190, P.nev, dk ? .42 : .75); nevoa(330, 470, 420, 130, P.nev2, dk ? .22 : .7);
  /* halo atrás das torres */
  o.push(`<circle cx="962" cy="300" r="150" fill="url(#o)"/><circle cx="962" cy="300" r="136" fill="none" stroke="url(#a)" stroke-width="9" opacity="${dk ? .5 : .5}" filter="url(#h)"/><circle cx="962" cy="300" r="136" fill="none" stroke="url(#a)" stroke-width="2.4" opacity=".95"/>`);
  fila(P.L[0], 330, 480, 34, 78, 10, false); nevoa(720, 560, 900, 60, P.nev, dk ? .28 : .6);
  fila(P.L[1], 300, 500, 48, 104, 22, true); solta(); nevoa(1020, 610, 700, 56, P.nev2, dk ? .16 : .6);
  /* via elevada com rastro de luz */
  o.push(`<path d="M-20 596C280 556 520 600 800 566S1260 520 1460 552v13C1260 534 1060 552 800 580S280 572-20 610z" fill="${P.L[2]}"/>`);
  neon('M-20 594C280 554 520 598 800 564S1260 518 1460 550', P.N[0], 1.8, .75);
  /* torres da frente: duas molduras laterais e uma no centro-direita, que o celular também enxerga */
  const torre = (x, y, w, deg) => { o.push(`<path d="M${x} 900V${y + deg}h${w * .22}V${y}h${w * .56}v${deg}h${w * .22}V900z" fill="${P.L[2]}"/>`); const J = um(jan), c = Math.floor((w - 20) / 11); for (let r = 0; r < (560 - y - deg) / 15; r++) { const f = rn() < .12; for (let i = 0; i < c; i++) if (rn() < (f ? .85 : .1)) J[rn() < .4 ? 'a' : 'b'] += `M${x + 11 + i * 11} ${y + deg + 18 + r * 15}h6v6h-6z`; } };
  torre(60, 210, 130, 34); torre(236, 350, 96, 22); torre(842, 262, 112, 30); torre(1010, 372, 92, 20); torre(1216, 176, 148, 40); solta();
  placa(196, 280, 38, 5, P.N[1], P.N[0]); placa(806, 330, 34, 4, P.N[0], P.N[1]); placa(1104, 396, 32, 3, P.N[2], P.N[1]); placa(1172, 246, 42, 5, P.N[0], P.N[3]);
  neon('M72 244h106', P.N[0], 2, .8); neon('M856 292h84', P.N[1], 2, .85); neon('M1236 216h108M1236 226h64', P.N[1], 2, .8); neon('M1020 392h70', P.N[3], 1.8, .7);
  /* cabos entre as torres */
  o.push(`<path d="M-10 176C60 250 120 262 190 262M162 226C420 330 640 330 842 282M954 296C1040 372 1130 330 1216 236M1330 196C1390 250 1420 262 1460 262M-10 330C40 372 70 380 236 372" fill="none" stroke="${P.L[3]}" stroke-width="1.6" opacity="${dk ? .95 : .7}"/>`);
  /* luzes no ar */
  for (let i = 0; i < 9; i++) { const x = it(120, 1340), y = it(96, 250), c = um(P.N); o.push(`<path d="M${x} ${y}h${it(5, 12)}" stroke="${c}" stroke-width="2" stroke-linecap="round" opacity="${(.5 + rn() * .4).toFixed(2)}"/>`); }
  /* embaixo: névoa escura, chão molhado e reflexos. É onde ficam os nomes: aqui nada pode brilhar */
  o.push('<rect y="520" width="1440" height="380" fill="url(#p)"/>');
  const ref = P.N.map(() => ['', '', '']);
  [[215, 1, 30], [125, 0, 46], [823, 0, 30], [898, 1, 40], [1055, 3, 30], [1120, 2, 26], [1193, 0, 36], [1290, 1, 52]].forEach(([x, c, w]) => { for (let y = 664; y < 884; y += it(7, 12)) { const q = (y - 664) / 220, l = w * en(.5, 1.5) * (1 + q * .5); ref[c][q < .33 ? 0 : q < .66 ? 1 : 2] += `M${(x - l / 2 + en(-7, 7)).toFixed(0)} ${y}h${l.toFixed(0)}`; } });
  o.push(`<g filter="url(#r)" fill="none" stroke-linecap="round" stroke-width="3.4">${ref.map((l, c) => l.map((d, i) => d ? `<path d="${d}" stroke="${P.N[c]}" opacity="${((dk ? [.42, .26, .12] : [.34, .24, .12])[i])}"/>` : '').join('')).join('')}</g>`);
  let g1 = '', g2 = ''; for (let i = 0; i < 150; i++) { const x = it(-60, 1480), y = it(-20, 860), l = it(16, 52), s = `M${x} ${y}l${(-l * .2).toFixed(1)} ${l}`; if (i % 3) g1 += s; else g2 += s; }
  o.push(`<g stroke="${P.chuva}" stroke-linecap="round" fill="none"><path d="${g1}" stroke-width="1" opacity="${P.ch}"/><path d="${g2}" stroke-width="1.6" opacity="${(P.ch * .75).toFixed(2)}"/></g>`);
  const st = (l, f) => l.map(([of, c, a]) => `<stop offset="${of}" stop-color="${c}"${a == null ? '' : ` stop-opacity="${a}"`}/>`).join('') + (f || '');
  return `<svg xmlns="http://www.w3.org/2000/svg" width="1440" height="900" viewBox="0 0 1440 900" preserveAspectRatio="xMidYMid slice"><defs><linearGradient id="c" x1="0" y1="0" x2="0" y2="1">${st([[0, P.ceu[0]], [.26, P.ceu[1]], [.48, P.ceu[2]], [.66, P.ceu[3]]])}</linearGradient><linearGradient id="p" x1="0" y1="0" x2="0" y2="1">${st([[0, P.chao, 0], [.22, P.chao, .72], [.5, P.chao, .93], [1, P.chao, 1]])}</linearGradient><linearGradient id="a" x1="0" y1="0" x2="1" y2="1">${st([[0, P.N[0]], [1, P.N[1]]])}</linearGradient><radialGradient id="o">${st([[0, P.N[0], dk ? .34 : .16], [1, P.N[2], dk ? .06 : .05]])}</radialGradient><filter id="n" x="-40%" y="-120%" width="180%" height="340%"><feGaussianBlur stdDeviation="46"/></filter><filter id="h" x="-100%" y="-100%" width="300%" height="300%"><feGaussianBlur stdDeviation="6"/></filter><filter id="r" x="-5%" y="-10%" width="110%" height="130%"><feGaussianBlur stdDeviation="5 1.6"/></filter></defs>${o.join('')}</svg>`;
}
