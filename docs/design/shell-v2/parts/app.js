/* paapeOS shell v2. Dados de EXEMPLO genéricos: nenhum IP, domínio, máquina ou pessoa real. */
const ICON = /*ICONS*/{};
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const os = $('#os'), stage = $('#stage'), dock = $('#dock'), pages = $('#pages'), layers = $('#layers'), wins = $('#wins');
const Q = new URLSearchParams(location.search);
const mqDark = matchMedia('(prefers-color-scheme: dark)'), mqRM = matchMedia('(prefers-reduced-motion: reduce)');
const S = { ord: '', mode: Q.get('v') || (innerWidth < 700 ? 'm' : 'd'), state: Q.get('state') || 'warn', dnd: false, pause: false, eco: false, unread: true, q1: '22:00', q2: '07:00' };
const mob = () => S.mode === 'm';
const dark = () => T().base === 'escura';
/* parado: o sistema pede menos movimento, ou o tema não tem nenhum */
const rm = () => mqRM.matches || T().movimento === 'nenhum';
const norm = s => s.normalize('NFD').replace(/[̀-ͯ]/g, '').toLowerCase();
const spr = () => T().movimento === 'mola' ? 'cubic-bezier(.2,.9,.24,1.12)' : 'cubic-bezier(.2,.7,.2,1)';

/* ---------- glifos da interface (desenhados para o paapeOS) ---------- */
const sv = (d, w = 2.2) => `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${w}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${d}</svg>`;
const G = {
  mark: sv('<path d="M7 4.6v15"/><circle cx="13.3" cy="10.3" r="5.7"/>', 2.7),
  search: sv('<circle cx="10.5" cy="10.5" r="6.4"/><path d="m15.4 15.4 4.6 4.6"/>', 2.3),
  bell: sv('<path d="M6.2 16.6V11a5.8 5.8 0 0 1 11.6 0v5.6l1.6 2H4.6z"/><path d="M10 20.6a2.2 2.2 0 0 0 4 0"/>', 2),
  chev: sv('<path d="m9 5 7 7-7 7"/>', 2.5),
  back: sv('<path d="m15 5-7 7 7 7"/>', 2.5),
  x: sv('<path d="M6 6l12 12M18 6 6 18"/>', 3),
  minus: sv('<path d="M5 12h14"/>', 3),
  check: sv('<path d="m5 12.5 4.5 4.5L19 7.5"/>', 2.6),
  foto: sv('<rect x="3.5" y="5" width="17" height="14" rx="3"/><circle cx="9" cy="10" r="1.6"/><path d="m5 17 4.6-4.2 3 2.6 3.4-3.6L20 15.6"/>', 2),
  pen: sv('<path d="M4.5 19.5l.9-4.2L16.2 4.5a2.1 2.1 0 0 1 3 3L8.4 18.3z"/><path d="m14.2 6.5 3 3"/>', 2),
  pause: '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><rect x="6" y="5" width="4.2" height="14" rx="1.4"/><rect x="13.8" y="5" width="4.2" height="14" rx="1.4"/></svg>',
  play: '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M8 5.6v12.8a.8.8 0 0 0 1.2.7l10.4-6.4a.8.8 0 0 0 0-1.4L9.2 4.9a.8.8 0 0 0-1.2.7z"/></svg>',
  moon: sv('<path d="M19.5 14.2A8 8 0 0 1 9.8 4.5a8 8 0 1 0 9.7 9.7z"/>', 2),
  dnd: sv('<circle cx="12" cy="12" r="8.4"/><path d="M8 12h8"/>'),
  down: sv('<path d="M12 4v11M7 11l5 5 5-5M5 20h14"/>'),
  leaf: sv('<path d="M5 19c0-8 5-13 14-14 0 9-4 14-11 14"/><path d="M5 19c2-4 5-7 9-9"/>', 2),
  person: sv('<circle cx="12" cy="8" r="3.8"/><path d="M4.8 20a7.2 7.2 0 0 1 14.4 0"/>'),
  theme: '<svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8.5" fill="none" stroke="currentColor" stroke-width="2.2"/><path d="M12 3.5a8.5 8.5 0 0 1 0 17z" fill="currentColor"/></svg>',
  server: sv('<rect x="4" y="4.5" width="16" height="6" rx="2"/><rect x="4" y="13.5" width="16" height="6" rx="2"/>'),
};
/* Apps nativos: glifo em duas camadas (fundo translúcido + frente cheia), cada um com sua cor */
const g2 = d => `<svg viewBox="0 0 24 24" aria-hidden="true">${d}</svg>`;
const DOTS = ['#e5503c', '#e08e0b', '#0b8079', '#2a6fe0', '#6a4de0', '#d83a5a', '#48525c', '#39b8b0', '#f2a31b'];
const SYS = {
  tocando: g2('<circle class="a" cx="12" cy="12" r="9.8"/><path class="b" d="M9.7 7.5v9a.7.7 0 0 0 1.07.6l7.2-4.5a.7.7 0 0 0 0-1.2l-7.2-4.5a.7.7 0 0 0-1.07.6z"/>'),
  pastas: g2('<path class="a" d="M2.8 7A2.3 2.3 0 0 1 5.1 4.7h4l2.3 2.4h7.5A2.3 2.3 0 0 1 21.2 9.4v2H2.8z"/><path class="b" d="M2.8 10.2h18.4V17a2.3 2.3 0 0 1-2.3 2.3H5.1A2.3 2.3 0 0 1 2.8 17z"/>'),
  armazenamento: g2('<path class="a" d="M4.4 7v10c0 2 3.4 3.5 7.6 3.5s7.6-1.5 7.6-3.5V7z"/><ellipse class="b" cx="12" cy="7" rx="7.6" ry="3.5"/>'),
  maquinas: g2('<rect class="a" x="3.4" y="3.8" width="17.2" height="7.4" rx="2.5"/><rect class="b" x="3.4" y="12.8" width="17.2" height="7.4" rx="2.5"/><circle cx="7.3" cy="16.5" r="1.25" fill="var(--g2)"/><circle cx="11" cy="16.5" r="1.25" fill="var(--g2)"/>'),
  rede: g2('<path class="s" d="M12 6.2 5.8 17.6h12.4z"/><circle class="b" cx="12" cy="6.2" r="3.1"/><circle class="b" cx="5.8" cy="17.6" r="3.1"/><circle class="b" cx="18.2" cy="17.6" r="3.1"/>'),
  tarefas: g2('<rect class="a" x="3.8" y="3.4" width="16.4" height="17.2" rx="3.6"/><path class="k" d="m8 12.3 2.8 2.9L16.2 9"/>'),
  alertas: g2('<path class="a" d="M10.9 3.5 2.5 18.2a1.3 1.3 0 0 0 1.1 1.9h16.8a1.3 1.3 0 0 0 1.1-1.9L13.1 3.5a1.3 1.3 0 0 0-2.2 0z"/><path class="k" d="M12 9.2v4.6"/><circle class="b" cx="12" cy="16.9" r="1.35"/>'),
  terminal: g2('<path d="m5.4 8 4.6 4-4.6 4" fill="none" stroke="#6ff0dc" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/><path d="M12.6 16.4h6" fill="none" stroke="#fff" stroke-width="2.6" stroke-linecap="round" opacity=".6"/>'),
  ajustes: g2('<path class="s" d="M3.6 8.2h16.8M3.6 15.8h16.8" stroke-linecap="round" stroke-width="2.4"/><circle class="b" cx="15.2" cy="8.2" r="3.2"/><circle class="b" cx="8.8" cy="15.8" r="3.2"/>'),
  hangar: g2('<path d="M2.8 19.6V13a9.2 9.2 0 0 1 18.4 0v6.6z" fill="#ffc65c" opacity=".38"/><path d="M8 19.6v-5a4 4 0 0 1 8 0v5z" fill="#ffc65c"/>'),
  servicos: g2('<rect class="b" x="3.4" y="3.4" width="7.6" height="7.6" rx="2.3"/><rect class="a" x="13" y="3.4" width="7.6" height="7.6" rx="2.3"/><rect class="a" x="3.4" y="13" width="7.6" height="7.6" rx="2.3"/><circle class="s" cx="16" cy="16" r="3.4" style="opacity:1"/><path class="k" d="m18.6 18.6 2.4 2.4" style="stroke-width:2.2"/>'),
  launcher: g2(DOTS.map((c, i) => `<circle cx="${6 + (i % 3) * 6}" cy="${6 + Math.floor(i / 3) * 6}" r="2.15" fill="${c}"/>`).join('')),
  buscar: g2('<circle cx="10.6" cy="10.6" r="6.2" fill="#39b8b0" opacity=".3"/><circle cx="10.6" cy="10.6" r="6.2" fill="none" stroke="#22303a" stroke-width="2.5"/><path d="m15.3 15.3 4.7 4.7" stroke="#22303a" stroke-width="2.8" stroke-linecap="round"/>'),
  paapeos: g2('<path d="M7 4.6v15" fill="none" stroke="#fff" stroke-width="2.7" stroke-linecap="round" opacity=".6"/><circle cx="13.3" cy="10.3" r="5.7" fill="none" stroke="#fff" stroke-width="2.7"/>'),
};

/* ---------- apps ---------- */
/* Com logotipo público: ícone real embutido (ICON). Com "g": desenhado para o paapeOS. */
const APPS = {
  plex: { n: 'Plex', bg: '#1f2326', fit: '56%', c: '#e5a00d', dk: 1, kw: 'filme filmes serie series assistir video' },
  seerr: { n: 'Seerr', bg: '#131928', c: '#7b6cf6', dk: 1, kw: 'pedir pedido filme serie' },
  kavita: { n: 'Kavita', bg: '#4ac694', fit: '100%', c: '#4ac694', kw: 'livro livros ler quadrinho' },
  tocando: { n: 'Tocando agora', g: ['#ff9a76', '#e5503c'], kw: 'midia musica assistindo continuar' },
  sonarr: { n: 'Sonarr', c: '#35c5f4', dk: 1, kw: 'serie episodio' },
  radarr: { n: 'Radarr', c: '#ffc230', dk: 1, kw: 'filme' },
  prowlarr: { n: 'Prowlarr', c: '#e66001', dk: 1, kw: 'fonte indexador' },
  bazarr: { n: 'Bazarr', c: '#9c36b5', kw: 'legenda legendas' },
  qbittorrent: { n: 'qBittorrent', c: '#2f67ba', kw: 'torrent baixar download downloads' },
  pastas: { n: 'Pastas', g: ['#6cb6ff', '#2a6fe0'], kw: 'arquivo arquivos foto fotos documento' },
  armazenamento: { n: 'Armazenamento', g: ['#4fd0c4', '#0b8079'], kw: 'disco discos espaco livre hd' },
  vaultwarden: { n: 'Vaultwarden', c: '#175ddc', kw: 'senha senhas cofre' },
  forgejo: { n: 'Forgejo', c: '#f56b0c', kw: 'codigo git repositorio' },
  hangar: { n: 'Hangar', g: ['#303746', '#1a1f2b'], kw: 'modelo modelos ia' },
  hermes: { n: 'Hermes', c: '#3a4450', kw: 'agente assistente ia' },
  terminal: { n: 'Terminal', g: ['#343c45', '#14181c'], kw: 'comando shell console' },
  servicos: { n: 'Serviços', g: ['#5fd3ff', '#0f7fb8'], kw: 'servico servicos explorar explorador funcao onde roda' },
  maquinas: { n: 'Máquinas', g: ['#8894a0', '#48525c'], kw: 'maquina servidor node' },
  rede: { n: 'Rede', g: ['#a996ff', '#6a4de0'], kw: 'internet wifi nome' },
  tarefas: { n: 'Tarefas', g: ['#ffd166', '#e08e0b'], kw: 'tarefa agendada rotina copia' },
  longhorn: { n: 'Longhorn', bg: '#5f224a', fit: '74%', c: '#5f224a', dk: 1, kw: 'volume volumes' },
  traefik: { n: 'Traefik', c: '#24a1c1', kw: 'rota entrada proxy' },
  alertas: { n: 'Alertas', g: ['#ff8fa0', '#d83a5a'], kw: 'alerta problema' },
  grafana: { n: 'Grafana', bg: '#181b1f', c: '#f46800', dk: 1, kw: 'grafico graficos painel' },
  prometheus: { n: 'Prometheus', c: '#e6522c', kw: 'metrica medicao' },
  alertmanager: { n: 'Alertmanager', bg: '#1c1f24', c: '#e6522c', kw: 'alerta notificacao' },
  gatus: { n: 'Gatus', c: '#2ea44f', dk: 1, kw: 'status teste disponibilidade' },
  ajustes: { n: 'Ajustes', g: ['#c3ccd4', '#7c8791'], loc: 1, kw: 'configuracao preferencias opcoes' },
};
const SYSX = { launcher: { n: 'Todos os apps', g: ['#ffffff', '#dde5e8'], loc: 1 }, buscar: { n: 'Buscar', g: ['#ffffff', '#dde5e8'], loc: 1 }, paapeos: { n: 'paapeOS', g: ['#4fd0c4', '#0b8079'], loc: 1 } };
const STACKS = {
  midia: { n: 'Mídia', items: ['plex', 'seerr', 'kavita', 'tocando'] },
  downloads: { n: 'Downloads', items: ['qbittorrent', 'sonarr', 'radarr', 'prowlarr', 'bazarr'] },
  arquivos: { n: 'Arquivos', items: ['pastas', 'armazenamento', 'vaultwarden'] },
  ferramentas: { n: 'Ferramentas', items: ['forgejo', 'hangar', 'hermes', 'terminal'] },
  lab: { n: 'Lab', items: ['servicos', 'maquinas', 'rede', 'tarefas', 'longhorn', 'traefik'] },
  monitor: { n: 'Monitoramento', items: ['alertas', 'grafana', 'prometheus', 'alertmanager', 'gatus'] },
};
/* A função de cada app não depende da arrumação da pessoa: vem do manifesto do app. Os nomes são os mesmos dos grupos. */
const FUN = {
  midia: ['Mídia', ['plex', 'tocando', 'seerr', 'kavita']],
  downloads: ['Downloads', ['qbittorrent', 'sonarr', 'radarr', 'prowlarr', 'bazarr']],
  arquivos: ['Arquivos', ['pastas', 'armazenamento', 'vaultwarden']],
  ferramentas: ['Ferramentas', ['forgejo', 'hangar', 'hermes', 'terminal']],
  monitor: ['Monitoramento', ['alertas', 'grafana', 'prometheus', 'alertmanager', 'gatus']],
  lab: ['Lab', ['servicos', 'maquinas', 'rede', 'tarefas', 'longhorn', 'traefik', 'ajustes']],
};
/* Serviço: para que serve, onde roda e do que precisa. "Quem usa" é o inverso, calculado. */
const SVC = {
  plex: ['Passa filmes e séries na TV e no celular.', 'nas', ['longhorn']],
  seerr: ['Recebe os pedidos de filmes e séries.', 'node-1', ['plex', 'sonarr', 'radarr']],
  kavita: ['Guarda e abre os livros e quadrinhos.', 'node-2', ['longhorn']],
  qbittorrent: ['Baixa os arquivos.', 'nas', []],
  sonarr: ['Acompanha as séries e busca episódios novos.', 'node-1', ['prowlarr', 'qbittorrent', 'plex']],
  radarr: ['Busca os filmes pedidos.', 'node-1', ['prowlarr', 'qbittorrent', 'plex']],
  prowlarr: ['Reúne as fontes onde os outros buscam.', 'node-2', []],
  bazarr: ['Encontra as legendas.', 'node-2', ['sonarr', 'radarr']],
  vaultwarden: ['Guarda as senhas da casa.', 'node-3', ['longhorn']],
  forgejo: ['Guarda os projetos e o histórico deles.', 'node-3', ['longhorn']],
  hangar: ['Guarda e serve os modelos de IA.', 'nas', []],
  hermes: ['Assistente que cuida de tarefas do lab.', 'node-3', ['hangar', 'forgejo']],
  longhorn: ['Mantém cópias dos dados em mais de uma máquina.', 'node-1', []],
  traefik: ['Leva cada endereço ao serviço certo.', 'node-2', []],
  grafana: ['Desenha os gráficos do lab.', 'node-1', ['prometheus']],
  prometheus: ['Mede tudo o que roda.', 'node-2', ['longhorn']],
  alertmanager: ['Decide quais problemas viram aviso.', 'node-2', ['prometheus']],
  gatus: ['Testa se os serviços respondem.', 'node-3', []],
};
const DOCK_D = ['plex', 'forgejo', 'grafana', 'hermes'];
const DOCK_M = ['plex', 'pastas', 'hermes'];
const PAGES_M = [['seerr', 'kavita', 'vaultwarden', 'tocando', '@midia', '@arquivos', '@ferramentas', '@downloads'], ['forgejo', 'grafana', 'terminal', 'ajustes', '@lab', '@monitor']];
const MEDIA = [{ n: 'Estação Norte', h: 200 }, { n: 'Maré Alta', h: 168 }, { n: 'Noite de Inverno', h: 250 }, { n: 'Os Vizinhos de Cima', h: 18 }, { n: 'A Última Estação', h: 322 }, { n: 'Cartas do Sul', h: 44 }];
const USE = [{ n: 'Filmes e séries', v: 14, c: '#0b8079' }, { n: 'Cópias de segurança', v: 6, c: '#2a6fe0' }, { n: 'Fotos e documentos', v: 3, c: '#e08e0b' }, { n: 'Apps do lab', v: 2, c: '#6a4de0' }];
const MACH = ['node-1', 'node-2', 'node-3', 'nas'];
const WALLS = [['mare', 'Maré'], ['duna', 'Duna'], ['bruma', 'Bruma'], ['cidade', 'Cidade'], ['horizonte', 'Horizonte'], ['circuito', 'Circuito'], ['vidraca', 'Vidraça'], ['orbita', 'Órbita']];
let NOTES = [
  { id: 1, app: 'armazenamento', tx: 'Um disco do nas dá sinais de desgaste.', tm: '09:12', view: 'disco', warn: 1 },
  { id: 2, app: 'plex', tx: 'Novo filme: Maré Alta.', tm: 'ontem' },
  { id: 3, app: 'plex', tx: 'Nova temporada de Estação Norte.', tm: 'ontem' },
  { id: 4, app: 'kavita', tx: 'O Kavita foi atualizado.', tm: 'seg' },
];
const notes = () => NOTES.filter(n => !n.warn || S.state === 'warn');

/* Capa genérica: um horizonte em gradiente, sem imagem de ninguém */
const cover = h => `background:radial-gradient(circle at 70% 28%,hsl(${h + 40} 95% 88%/.95) 0 9%,transparent 9.8%),linear-gradient(168deg,transparent 0 63%,hsl(${h + 12} 46% 27%/.92) 63.5% 100%),linear-gradient(193deg,transparent 0 72%,hsl(${h} 52% 19%/.94) 72.5% 100%),linear-gradient(180deg,hsl(${h + 32} 72% 70%),hsl(${h} 60% 46%))`;

/* ---------- ícones ---------- */
function ic(id) {
  const a = APPS[id] || SYSX[id];
  if (a.g) return `<span class="ic sys${a.loc ? ' loc' : ''}" style="--g1:${a.g[0]};--g2:${a.g[1]}">${SYS[id]}</span>`;
  return `<span class="ic i-${id}"${a.bg || a.fit ? ` style="${a.bg ? `--tile:${a.bg};` : ''}${a.fit ? `--fit:${a.fit}` : ''}"` : ''}><b></b></span>`;
}
const BDG = '<i class="bdg" aria-hidden="true">!</i>';
const badge = id => S.state === 'warn' && id === 'armazenamento' ? BDG : '';
const sbadge = (k, shown) => S.state === 'warn' && stk(k).items.includes('armazenamento') && !shown.includes('armazenamento') ? BDG : '';
/* Grupo: um ícone só, com o assunto dele. Os apps de verdade aparecem quando o grupo abre. */
const GRP = {
  midia: ['#ff8f6b', '#d63f2c', '<rect class="a" x="3" y="5" width="18" height="14" rx="3"/><path class="b" d="M10 8.6v6.8a.6.6 0 0 0 .92.5l5.3-3.4a.6.6 0 0 0 0-1l-5.3-3.4a.6.6 0 0 0-.92.5z"/>'],
  downloads: ['#6cb6ff', '#2a6fe0', '<path class="a" d="M3.4 14.4h4.2l1.3 2.3h6.2l1.3-2.3h4.2v3.4a2.6 2.6 0 0 1-2.6 2.6H6a2.6 2.6 0 0 1-2.6-2.6z"/><path class="k" d="M12 4v8.6M8.4 9.4 12 13l3.6-3.6"/>'],
  arquivos: ['#4fd0c4', '#0b8079', '<rect class="a" x="3.6" y="3.8" width="16.8" height="7.4" rx="2.4"/><rect class="b" x="3.6" y="12.8" width="16.8" height="7.4" rx="2.4"/><path d="M10 16.5h4" stroke="var(--g2)" stroke-width="2" stroke-linecap="round"/>'],
  ferramentas: ['#8894a0', '#48525c', '<path class="b" d="M20.2 7.1a5 5 0 0 1-6.6 5.9l-6.4 6.4a1.9 1.9 0 0 1-2.7-2.7l6.4-6.4a5 5 0 0 1 5.9-6.6l-2.9 2.9.5 2.4 2.4.5z"/>'],
  lab: ['#a996ff', '#6a4de0', '<path class="s" d="M9.4 3.8h5.2M10.4 4v5.6l-5.2 8.3a1.7 1.7 0 0 0 1.4 2.5h10.8a1.7 1.7 0 0 0 1.4-2.5l-5.2-8.3V4" stroke-linecap="round"/><path class="b" d="M8.3 14.6h7.4l2 3.3a.7.7 0 0 1-.6 1.1H6.9a.7.7 0 0 1-.6-1.1z"/>'],
  monitor: ['#ffcb5c', '#d9820a', '<path class="k" d="M3.4 12.6h3.8l2.4-6 4.6 11 2.4-5h4"/>'],
};
const GRUPO = ['#9aa7b3', '#5a6672', '<rect class="b" x="4" y="4" width="7" height="7" rx="2.2"/><rect class="a" x="13" y="4" width="7" height="7" rx="2.2"/><rect class="a" x="4" y="13" width="7" height="7" rx="2.2"/><rect class="b" x="13" y="13" width="7" height="7" rx="2.2"/>'];
function pile(k) {
  const [a, b, d] = tem(GRP, k) ? GRP[k] : GRUPO;
  return `<span class="pile"><span class="ic sys" style="--g1:${a};--g2:${b}">${g2(d)}</span></span>`;
}
const att = x => x ? ', pede atenção' : '';
const RM = '<i class="rm" aria-hidden="true"></i>';
/* mv === true: item da tela inicial, que a pessoa pode mover no modo de edição */
const gi = (id, i, mv) => `<button class="gi${mv === true ? ' mv' : ''}" data-app="${id}"${mv === true ? ` style="--i:${i}"${edAttr()}` : ''}${badge(id) ? ` aria-label="${APPS[id].n}${att(1)}"` : ''}>${ic(id)}${badge(id)}${mv === true ? RM : ''}<span class="nm">${APPS[id].n}</span></button>`;

/* ---------- tela inicial ---------- */
function hg() {
  if (S.state === 'warn') return '<svg class="hg" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="10" fill="var(--warn)"/><path d="M12 6.6v6.4" stroke="var(--on-warn)" stroke-width="2.8" stroke-linecap="round"/><circle cx="12" cy="17" r="1.6" fill="var(--on-warn)"/></svg>';
  if (S.state === 'off') return '<svg class="hg" viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="8.4" fill="none" stroke="var(--mute)" stroke-width="2.8"/></svg>';
  return '<svg class="hg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round" stroke-linejoin="round" opacity=".7" aria-hidden="true"><circle cx="12" cy="12" r="8.4"/><path d="m8.4 12.3 2.5 2.5 4.7-5"/></svg>';
}
const HEALTH = { ok: 'Tudo em ordem.', warn: 'Um disco do nas dá sinais de desgaste.', off: 'Sem contato com o lab há 4 min.' };
function drawBar() {
  $('#b-brand').innerHTML = G.mark;
  $('#b-search').innerHTML = G.search;
  $('#b-done').innerHTML = '<i>' + G.check + '</i>Concluído';
  $('#b-health').innerHTML = hg();
  $('#b-health').setAttribute('aria-label', 'Saúde do lab: ' + { ok: 'em ordem', warn: 'atenção', off: 'sem contato' }[S.state]);
  $('#b-bell').innerHTML = G.bell + (S.unread && notes().length ? '<i class="dot"></i>' : '');
}
function tick() { $('#clock').textContent = Q.get('clock') || new Date().toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit' }); }
function renderDock() {
  const f = F(), ea = edAttr();
  const app = (id, i, mv) => `<button class="di${mv ? ' mv' : ''}${W.has(id) ? ' open' : ''}" data-app="${id}"${mv ? ` style="--i:${i}"${ea}` : ''} aria-label="${APPS[id].n}${att(badge(id))}">${ic(id)}${badge(id)}${mv ? RM : ''}<span class="tip" aria-hidden="true">${APPS[id].n}</span><i class="run"></i></button>`;
  const sys = id => `<button class="di" data-sys="${id}" aria-label="${SYSX[id].n}" aria-haspopup="dialog">${ic(id)}<span class="tip" aria-hidden="true">${SYSX[id].n}</span></button>`;
  if (mob()) { dock.innerHTML = sys('buscar') + f.dock.map((id, i) => app(id, i, true)).join('') + sys('launcher'); return; }
  const extra = [...W.keys()].filter(id => !f.dock.includes(id)), vis = [...f.dock, ...extra];
  dock.innerHTML = sys('launcher') + f.dock.map((id, i) => app(id, i, true)).join('') + extra.map(id => app(id)).join('') + (f.rail.length ? '<i class="dsep" aria-hidden="true"></i>' : '')
    + f.rail.map((x, i) => { const k = x.slice(1), n = esc(stk(k).n); return `<button class="di mv" data-stack="${k}" style="--i:${i + f.dock.length}"${ea} aria-label="${n}, grupo${att(sbadge(k, vis))}" aria-haspopup="dialog">${pile(k, f.dock)}${sbadge(k, vis)}${RM}<span class="tip" aria-hidden="true">${n}</span></button>`; }).join('');
}
const pageIdx = () => Math.max(0, Math.round(pages.scrollLeft / (pages.clientWidth || 1)));
/* em edição há sempre uma página vazia no fim, para onde se pode levar um ícone */
function renderPages(keep) {
  if (!mob()) { pages.innerHTML = ''; $('#dots').innerHTML = ''; return; }
  const f = F(), shown = shownApps(), at = keep ? pageIdx() : 0, ea = edAttr();
  const pg = ED && f.pages.length < 3 && f.pages.at(-1).length ? [...f.pages, []] : f.pages;
  pages.innerHTML = pg.map(p => `<section class="pg">${p.map((x, i) => {
    if (x[0] !== '@') return `<button class="hi mv" data-app="${x}" style="--i:${i}"${ea}>${ic(x)}${RM}<span class="nm">${APPS[x].n}</span></button>`;
    const k = x.slice(1), b = sbadge(k, shown), n = esc(stk(k).n);
    return `<button class="hi mv" data-stack="${k}" style="--i:${i}"${ea} aria-haspopup="dialog"${b ? ` aria-label="${n}${att(1)}"` : ''}>${pile(k, shown)}${b}${RM}<span class="nm">${n}</span></button>`;
  }).join('')}</section>`).join('');
  pages.scrollTo({ left: Math.min(at, pg.length - 1) * pages.clientWidth, behavior: 'instant' });
  drawDots();
}
function renderAll() { drawBar(); renderDock(); renderPages(true); W.forEach(render); if (M) render(M); }
let toastT = 0, toastU = null;
/* undoable: true desfaz a arrumação; uma função desfaz outra coisa */
function toast(tx, undoable) {
  toastU = typeof undoable === 'function' ? undoable : undo;
  const t = $('#toast');
  t.innerHTML = `<span>${esc(tx)}</span>${undoable ? '<button class="lnk" data-undo>Desfazer</button>' : ''}`;
  t.classList.toggle('act', !!undoable); t.classList.add('on');
  clearTimeout(toastT); toastT = setTimeout(hideToast, undoable ? 6000 : Math.max(2600, tx.length * 70));
}
function hideToast() { const t = $('#toast'); clearTimeout(toastT); t.classList.remove('on', 'act'); setTimeout(() => { if (!t.classList.contains('on')) t.textContent = ''; }, 320); }

/* ---------- camadas pedidas (uma por vez) ---------- */
let LY = null, lyOpener = null, hbT = 0, thru = false;
function closeLayers(refocus = true) {
  clearTimeout(hbT);
  if (!LY) return;
  const l = LY; LY = null;
  l.classList.add('out'); setTimeout(() => l.remove(), 150);
  os.classList.remove('hush'); syncHist();
  if (lyOpener && document.contains(lyOpener)) { lyOpener.removeAttribute('aria-expanded'); if (refocus) lyOpener.focus({ preventScroll: true }); }
  lyOpener = null;
}
function layer(cls, html, opener) {
  closeLayers(false);
  const l = document.createElement('div');
  l.className = 'ly ' + cls; l.innerHTML = html; layers.append(l);
  LY = l; lyOpener = opener || null;
  if (lyOpener) lyOpener.setAttribute('aria-expanded', 'true');
  os.classList.toggle('hush', mob() && !l.classList.contains('hl')); syncHist();
  l.addEventListener('click', e => {
    if (e.target.closest('button,input,label,.pop,.box,.panel,.menu,.hb,.sheet')) return;
    const was = lyOpener;
    closeLayers();
    if (mob()) return;
    const under = document.elementFromPoint(e.clientX, e.clientY), b = under && under.closest('#dock button,#bar button');
    if (b && b !== was) { thru = true; b.click(); thru = false; }
  });
  return l;
}
const isOpen = cls => LY && LY.classList.contains(cls);
/* voltar do aparelho (gesto ou botão): no celular fecha um nível em vez de sair da página */
let guard = false, ignorePop = false, syncQ = false;
const depth = () => (LY ? 1 : 0) + (M ? M.views.length : 0) + (ED ? 1 : 0);
function syncHist() {
  if (syncQ) return;
  syncQ = true;
  Promise.resolve().then(() => {
    syncQ = false;
    try {
      const d = mob() ? depth() : 0;
      if (d > 0 && !guard) { history.pushState({ paapeos: 1 }, ''); guard = true; }
      else if (d === 0 && guard) { guard = false; ignorePop = true; history.back(); }
    } catch (e) { }
  });
}

/* Stack: balão de vidro preso à pilha; os ícones saem de dentro dela */
const nameField = k => `<label class="stw"><input class="stn" type="text" value="${esc(stk(k).n)}" aria-label="Nome do grupo" maxlength="20" autocomplete="off" spellcheck="false"></label>`;
const stackHTML = k => { const s = stk(k), n = s.items.length; return `${ED ? nameField(k) : `<h2>${esc(s.n)}</h2>`}<div class="grid" style="--c:${mob() ? (n === 4 ? 2 : Math.min(n, 3)) : n}">${s.items.map((id, i) => gi(id, i, true)).join('')}</div>`; };
function placePop(pop, from) {
  const o = os.getBoundingClientRect(), f = from.getBoundingClientRect(), p = pop.getBoundingClientRect();
  const x = Math.max(10, Math.min(o.width - p.width - 10, f.left - o.left + f.width / 2 - p.width / 2));
  let y = f.top - o.top - p.height - 16;
  if (y < 44) y = f.bottom - o.top + 12;
  pop.style.left = x + 'px'; pop.style.top = y + 'px';
}
/* o: keep = não fecha se já está aberta; quiet = sem animação nem foco; nofocus = sem foco */
function openStack(k, from, o = {}) {
  if (isOpen('st-' + k)) return o.keep ? refreshStack() : closeLayers();
  const s = stk(k); if (!s || !from) return;
  const l = layer('st st-' + k + (mob() ? ' dim' : ''), `<div class="pop glass" role="dialog" aria-label="${esc(s.n)}">${stackHTML(k)}</div>`, from);
  l.dataset.k = k;
  const pop = $('.pop', l);
  placePop(pop, from);
  const f = from.getBoundingClientRect(), cx = f.left + f.width / 2, cy = f.top + f.height / 2, pr = pop.getBoundingClientRect();
  if (!o.quiet && !rm() && pop.animate) {
    const rs = $$('.gi', pop).map(g => [g, g.getBoundingClientRect()]);
    if (T().movimento === 'glitch') glitch(pop);
    pop.style.transformOrigin = `${cx - pr.left}px ${cy - pr.top}px`;
    pop.animate([{ transform: 'scale(.35)', opacity: 0 }, { transform: 'none', opacity: 1 }], { duration: 280, easing: spr() });
    rs.forEach(([g, r], i) => g.animate([{ transform: `translate(${cx - r.left - r.width / 2}px,${cy - r.top - r.height / 2}px) scale(.3)`, opacity: 0 }, { transform: 'none', opacity: 1 }], { duration: 440, delay: 30 + i * 38, easing: spr(), fill: 'backwards' }));
  }
  if (!o.quiet && !o.nofocus) $('.gi', pop).focus({ preventScroll: true });
}
function refreshStack() {
  if (!LY || !LY.dataset.k) return;
  const k = LY.dataset.k, s = stk(k), from = stackEl(k);
  if (!s || !from) return closeLayers(false);
  const pop = $('.pop', LY);
  pop.innerHTML = stackHTML(k); pop.setAttribute('aria-label', s.n);
  lyOpener = from; from.setAttribute('aria-expanded', 'true');
  placePop(pop, from);
}

/* Todos os apps: grade no desktop, gaveta no celular */
function openLauncher(from) {
  if (isOpen('lp')) return closeLayers();
  const ids = Object.keys(APPS).sort((a, b) => APPS[a].n.localeCompare(APPS[b].n, 'pt'));
  const l = layer('lp', `<div class="lpc${mob() ? ' sheet glass' : ''}" role="dialog" aria-label="Todos os apps">${mob() ? '<button class="grab" aria-label="Fechar"><i></i></button>' : ''}<label class="field">${G.search}<input type="text" placeholder="Buscar apps" aria-label="Buscar apps" autocomplete="off" spellcheck="false"></label><div class="seg lpm" role="group" aria-label="Ordem">${[['', 'Por função'], ['az', 'A a Z']].map(([v, n]) => `<button data-ord="${v}" aria-pressed="${S.ord === v}">${n}</button>`).join('')}</div><div class="lpg"></div></div>`, from);
  const inp = $('input', l), fil = () => {
    const q = norm(inp.value.trim());
    $$('.gi', l).forEach(g => { const a = APPS[g.dataset.app]; g.hidden = !!q && !norm(a.n + ' ' + a.kw).includes(q); });
    $$('.fg', l).forEach(s => { s.hidden = !$('.gi:not([hidden])', s); });
  };
  const monta = () => {
    $('.lpg', l).innerHTML = S.ord ? `<div class="grid">${ids.map(gi).join('')}</div>` : `<div class="fgs">${Object.entries(FUN).map(([k, [n, its]]) => `<section class="fg" aria-labelledby="fg-${k}"><h2 id="fg-${k}">${n}</h2><div class="grid">${its.map(gi).join('')}</div></section>`).join('')}</div>`;
    $$('[data-ord]', l).forEach(b => b.setAttribute('aria-pressed', b.dataset.ord === S.ord)); fil();
  };
  monta();
  $('.lpm', l).addEventListener('click', e => { const b = e.target.closest('[data-ord]'); if (b) { S.ord = b.dataset.ord; monta(); } });
  inp.addEventListener('input', fil);
  inp.addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); const g = $('.gi:not([hidden])', l); if (g) g.click(); } });
  if (mob()) $('.grab', l).addEventListener('click', () => closeLayers()); else inp.focus();
}

/* Busca: o campo sozinho; resultado só quando há texto; a dica aparece só na linha escolhida */
function searchIndex() {
  const act = (n, k, icon, run) => ({ n, k: norm(n + ' ' + k), icon: `<span class="ic sys" style="--g1:#8894a0;--g2:#48525c">${icon.replace('<svg ', '<svg style="color:#fff;filter:none;width:56%;height:56%" ')}</span>`, hint: 'Executar', run });
  return [
    ...Object.entries(APPS).map(([id, a]) => ({ n: a.n, k: norm(a.n + ' ' + a.kw), icon: ic(id), hint: 'Abrir', run: el => openApp(id, el) })),
    ...MEDIA.map((m, i) => ({ n: m.n, k: norm(m.n + ' filme serie'), icon: `<span class="ic cov" style="${cover(m.h)}"></span>`, hint: 'Tocar', run: el => openApp('tocando', el, 'play:' + i) })),
    act('Editar tela inicial', 'editar organizar arrumar mover icones grupos dock', G.pen, () => { closeLayers(false); enterEdit(); }),
    act(dark() ? 'Usar tema claro' : 'Usar tema escuro', 'tema claro escuro aparencia', G.moon, () => { usarEscuro(!dark()); closeLayers(); renderAll(); }),
    ...['cyberpunk', ...A.temas.map(x => x.id)].filter(id => id !== A.tema).map(id => act('Usar tema ' + temaDe(id).nome, 'tema aparencia neon', G.theme, () => { usar(id); closeLayers(); renderAll(); })),
    act('Editar temas', 'tema cor cores papel de parede aparencia criar', G.pen, el => openApp('ajustes', el, 'temas')),
    act(S.dnd ? 'Desligar Não perturbe' : 'Ligar Não perturbe', 'silencio avisos', G.dnd, () => { S.dnd = !S.dnd; closeLayers(); toast(S.dnd ? 'Não perturbe ligado.' : 'Não perturbe desligado.'); }),
    act(S.pause ? 'Retomar downloads' : 'Pausar downloads', 'baixar torrent', G.down, () => { S.pause = !S.pause; closeLayers(); toast(S.pause ? 'Downloads pausados.' : 'Downloads retomados.'); }),
  ];
}
function openSearch(from) {
  if (isOpen('sr')) return closeLayers();
  const l = layer('sr dim', `<div class="box glass${mob() ? ' sheet' : ''}" role="dialog" aria-label="Buscar"><label class="q">${G.search}<input type="text" placeholder="Buscar" aria-label="Buscar" autocomplete="off" spellcheck="false" role="combobox" aria-expanded="false" aria-controls="sr-res"></label><div class="res" id="sr-res" role="listbox" aria-label="Resultados"></div></div>`, from);
  const inp = $('input', l), res = $('.res', l), all = searchIndex();
  let items = [], sel = 0;
  const mark = () => $$('.r', res).forEach((r, i) => { r.classList.toggle('sel', i === sel); r.setAttribute('aria-selected', i === sel); });
  const upd = () => {
    const q = norm(inp.value.trim());
    const rank = it => it.k.startsWith(q) ? 0 : it.k.includes(' ' + q) ? 1 : 2;
    items = q ? all.filter(it => it.k.includes(q)).sort((a, b) => rank(a) - rank(b)).slice(0, 6) : [];
    sel = 0;
    res.innerHTML = !q ? '' : (S.state === 'off' ? '<p class="note">Sem contato com o lab. A busca mostra o que já era conhecido.</p>' : '')
      + (items.length ? items.map((it, i) => `<button class="r" role="option" data-i="${i}">${it.icon}<span>${esc(it.n)}</span><span class="hint">${it.hint}</span></button>`).join('') : '<p class="note">Nada encontrado.</p>');
    inp.setAttribute('aria-expanded', !!items.length);
    mark();
  };
  inp.addEventListener('input', upd);
  inp.addEventListener('keydown', e => {
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') { e.preventDefault(); if (items.length) { sel = (sel + (e.key === 'ArrowDown' ? 1 : items.length - 1)) % items.length; mark(); } }
    else if (e.key === 'Enter' && items[sel]) { e.preventDefault(); items[sel].run($$('.r', res)[sel]); }
  });
  res.addEventListener('pointermove', e => { const r = e.target.closest('.r'); if (r && +r.dataset.i !== sel) { sel = +r.dataset.i; mark(); } });
  res.addEventListener('click', e => { const r = e.target.closest('.r'); if (r) items[+r.dataset.i].run(r); });
  inp.focus();
}

/* Avisos (e, no celular, Controles ao lado): ícone do app de origem, frase e hora */
function notesHTML() {
  const ns = notes();
  if (!ns.length) return '<p class="note">Sem avisos.</p>';
  const g = new Map();
  ns.forEach(n => g.set(n.app, [...(g.get(n.app) || []), n]));
  return [...g].map(([app, l]) => `<div class="ng" role="group" aria-label="${APPS[app].n}">${ic(app)}<div class="ni">${l.map(n => `<button class="n" data-n="${n.id}"><span class="tx">${n.tx}</span><time>${n.tm}</time></button>`).join('')}</div></div>`).join('') + '<button class="lnk clr" data-clear>Limpar</button>';
}
const QS = [['theme', 'Tema escuro', G.moon, () => dark()], ['dnd', 'Não perturbe', G.dnd, () => S.dnd], ['pause', 'Pausar downloads', G.down, () => S.pause], ['eco', 'Economia de energia', G.leaf, () => S.eco]];
function qsToggle(k) {
  if (k === 'theme') { usarEscuro(!dark()); renderAll(); } else S[k] = !S[k];
}
function openShade(from, tab = 'avisos') {
  if (isOpen('sh')) return closeLayers();
  S.unread = false; drawBar();
  const l = layer('sh' + (mob() ? ' dim' : ''), `<div class="panel glass${mob() ? ' sheet' : ''}" role="dialog" aria-label="Avisos">${mob() ? '<div class="tabs" role="tablist"><button role="tab" data-tab="avisos">Avisos</button><button role="tab" data-tab="controles">Controles</button></div>' : ''}<div class="shb"></div></div>`, from);
  const body = $('.shb', l);
  const draw = () => {
    $$('[role=tab]', l).forEach(t => t.setAttribute('aria-selected', t.dataset.tab === tab));
    body.innerHTML = tab === 'avisos' ? notesHTML() : `<div class="qs">${QS.map(([k, n, g, on]) => `<button class="qt" data-qs="${k}" aria-pressed="${!!on()}">${g}<span>${n}</span></button>`).join('')}</div>`;
  };
  draw();
  let sw = null, skip = false;
  l.addEventListener('pointerdown', e => { const n = e.target.closest('.n'); if (n) sw = { n, x: e.clientX, dx: 0 }; });
  l.addEventListener('pointermove', e => { if (!sw) return; sw.dx = e.clientX - sw.x; if (Math.abs(sw.dx) > 8) { sw.n.style.transform = `translateX(${sw.dx}px)`; sw.n.style.opacity = Math.max(.2, 1 - Math.abs(sw.dx) / 220); } });
  const end = () => {
    if (!sw) return;
    const { n, dx } = sw; sw = null;
    if (Math.abs(dx) > 8) { skip = true; setTimeout(() => skip = false, 60); }
    if (Math.abs(dx) > 90) { NOTES = NOTES.filter(x => x.id !== +n.dataset.n); draw(); } else { n.style.transform = ''; n.style.opacity = ''; }
  };
  l.addEventListener('pointerup', end); l.addEventListener('pointercancel', end);
  l.addEventListener('click', e => {
    if (skip) return;
    const b = e.target.closest('button'); if (!b) return;
    if (b.dataset.tab) { tab = b.dataset.tab; draw(); $(`[data-tab=${tab}]`, l).focus(); }
    else if (b.dataset.qs) { qsToggle(b.dataset.qs); draw(); const again = $(`[data-qs=${b.dataset.qs}]`, l); if (again) again.focus(); }
    else if ('clear' in b.dataset) { NOTES = NOTES.filter(n => n.warn && S.state !== 'warn'); draw(); }
    else if (b.dataset.n) { const n = NOTES.find(x => x.id === +b.dataset.n); openApp(n.app, b, n.view); }
  });
  const first = $('button', l); if (first) first.focus({ preventScroll: true });
}

/* Indicador único: a frase aparece ao tocar e some sozinha em 4 s */
function openHealth(from) {
  if (isOpen('hl')) return closeLayers();
  const l = layer('hl', `<div class="hb glass" role="status">${hg()}<span>${HEALTH[S.state]}</span>${S.state === 'warn' ? '<button class="lnk" data-see>Ver</button>' : ''}</div>`, from);
  const o = os.getBoundingClientRect(), f = from.getBoundingClientRect();
  $('.hb', l).style.right = Math.max(8, o.right - f.right - 8) + 'px';
  const see = $('[data-see]', l); if (see) see.addEventListener('click', e => openApp('armazenamento', e.currentTarget, 'disco'));
  hbT = setTimeout(() => { if (isOpen('hl')) closeLayers(false); }, 4000);
}
function openMenu(from) {
  if (isOpen('mn')) return closeLayers();
  const chk = on => on ? G.check : '';
  const l = layer('mn', `<div class="menu glass" role="menu" aria-label="Menu do sistema">
    <button role="menuitem" data-m="sobre">Sobre o paapeOS</button><button role="menuitem" data-m="servicos">Serviços</button><button role="menuitem" data-m="ajustes">Ajustes</button><i></i>
    <button role="menuitemcheckbox" aria-checked="${dark()}" data-m="theme">Tema escuro${chk(dark())}</button>
    <button role="menuitemcheckbox" aria-checked="${S.dnd}" data-m="dnd">Não perturbe${chk(S.dnd)}</button>
    <button role="menuitemcheckbox" aria-checked="${S.pause}" data-m="pause">Pausar downloads${chk(S.pause)}</button><i></i>
    <button role="menuitem" data-m="sair">Sair</button></div>`, from);
  l.addEventListener('click', e => {
    const m = e.target.closest('[data-m]'); if (!m) return;
    const k = m.dataset.m;
    if (k === 'sobre') openApp('ajustes', from, 'sec:sobre');
    else if (k === 'ajustes' || k === 'servicos') openApp(k, from);
    else if (k === 'sair') { closeLayers(); toast('Sem ação neste protótipo.'); }
    else { qsToggle(k); closeLayers(); }
  });
  $('button', l).focus({ preventScroll: true });
}

/* ---------- janelas (desktop) e app em tela cheia (celular) ---------- */
const W = new Map();
let M = null, zTop = 1, active = null;
/* largura e altura; altura 0 = do tamanho do conteúdo */
const SIZE = { tocando: [820, 0], armazenamento: [520, 0], ajustes: [800, 640], pastas: [620, 0], terminal: [640, 400], maquinas: [440, 0], servicos: [1020, 640] };
function fly(el, fr, rev) {
  if (!fr || rm() || !el.animate) return Promise.resolve();
  if (T().movimento === 'glitch') glitch(el, rev);
  const r = el.getBoundingClientRect();
  const dx = fr.left + fr.width / 2 - (r.left + r.width / 2), dy = fr.top + fr.height / 2 - (r.top + r.height / 2), s = Math.max(.06, fr.width / r.width);
  const kf = [{ transform: `translate(${dx}px,${dy}px) scale(${s})`, opacity: 0 }, { transform: 'none', opacity: 1 }];
  return el.animate(rev ? kf.reverse() : kf, { duration: T().movimento === 'glitch' ? 200 : rev ? 280 : 360, easing: rev ? 'cubic-bezier(.5,0,.8,.5)' : T().movimento === 'mola' ? 'cubic-bezier(.2,.9,.24,1.05)' : 'cubic-bezier(.2,.7,.2,1)' }).finished.catch(() => { });
}
const rectOf = el => el && document.contains(el) ? el.getBoundingClientRect() : null;
const dockRect = id => rectOf($(`#dock [data-app="${id}"]`)) || rectOf($('#dock [data-sys=launcher]'));
function openApp(id, from, view) {
  const fr = rectOf(from);
  if (ED) exitEdit();
  closeLayers(false);
  if (mob()) return openMobile(id, fr, view);
  let w = W.get(id);
  if (w) {
    if (view) { setView(w, view); render(w); }
    if (w.min) { w.min = false; w.el.hidden = false; fly(w.el, dockRect(id)); }
    return focusWin(w);
  }
  const a = APPS[id], sz = SIZE[id] || (a.g ? [460, 0] : [940, 600]), o = os.getBoundingClientRect(), n = W.size % 5, hh = sz[1] || 360;
  const el = document.createElement('section');
  el.className = 'win'; el.tabIndex = -1; el.setAttribute('role', 'dialog'); el.setAttribute('aria-label', a.n);
  el.style.cssText = `left:${Math.max(16, (o.width - sz[0]) / 2 - 60 + n * 60)}px;top:${Math.max(46, (o.height - hh) / 2 - 50 + n * 34)}px;width:${sz[0]}px;${sz[1] ? `height:${sz[1]}px` : ''}`;
  el.innerHTML = `<header class="tb"><button class="wc" data-w="close" aria-label="Fechar">${G.x}</button><button class="wc" data-w="min" aria-label="Minimizar">${G.minus}</button><button class="wc" data-w="back" aria-label="Voltar" hidden>${G.back}</button><span class="tt">${a.n}</span></header><div class="wb"></div>`;
  wins.append(el);
  w = { id, el, body: $('.wb', el) }; setView(w, view);
  W.set(id, w); render(w); wire(w); renderDock(); focusWin(w); fly(el, fr);
}
function setView(w, view) {
  if (w.id === 'ajustes' && view && view.startsWith('sec:') && !mob()) { w.sec = view.slice(4); w.views = ['main']; }
  else w.views = view && view !== 'main' ? ['main', view] : ['main'];
}
function focusWin(w) {
  W.forEach(x => x.el.classList.toggle('on', x === w));
  active = w || null;
  $('#appname').textContent = w ? APPS[w.id].n : '';
  if (w) { w.el.style.zIndex = ++zTop; if (!w.el.contains(document.activeElement)) w.el.focus({ preventScroll: true }); }
}
const topWin = () => [...W.values()].filter(w => !w.min).sort((a, b) => b.el.style.zIndex - a.el.style.zIndex)[0];
function closeWin(w) {
  W.delete(w.id); renderDock(); focusWin(topWin());
  const done = () => w.el.remove();
  if (rm() || !w.el.animate) done(); else if (T().movimento === 'glitch') glitch(w.el, true).then(done, done); else w.el.animate([{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'scale(.96)' }], { duration: 150, easing: 'ease-in' }).finished.then(done, done);
}
function minimize(w) {
  w.min = true; focusWin(topWin());
  fly(w.el, dockRect(w.id), true).then(() => { if (w.min) w.el.hidden = true; });
}
function back(w) {
  if (w.views.length > 1) { w.views.pop(); render(w); const b = $('[data-w=back]', w.el); (b && !b.hidden ? b : w.el).focus({ preventScroll: true }); }
  else if (w === M) closeMobile();
}
function wire(w) {
  const el = w.el, tb = $('.tb, .mh', el);
  if (w !== M) {
    el.addEventListener('pointerdown', () => { if (active !== w) focusWin(w); }, true);
    tb.addEventListener('pointerdown', e => {
      if (e.target.closest('button') || e.button) return;
      const r = el.getBoundingClientRect(), o = os.getBoundingClientRect(), dx = e.clientX - r.left, dy = e.clientY - r.top;
      tb.setPointerCapture(e.pointerId); el.classList.add('drag');
      const mv = m => {
        el.style.left = Math.max(140 - r.width, Math.min(o.width - 140, m.clientX - o.left - dx)) + 'px';
        el.style.top = Math.max(36, Math.min(o.height - 130, m.clientY - o.top - dy)) + 'px';
      };
      const up = () => { tb.removeEventListener('pointermove', mv); tb.removeEventListener('pointerup', up); tb.removeEventListener('pointercancel', up); el.classList.remove('drag'); };
      tb.addEventListener('pointermove', mv); tb.addEventListener('pointerup', up); tb.addEventListener('pointercancel', up);
    });
    /* alternativa ao arrasto: com o foco na janela, Alt + setas movem */
    el.addEventListener('keydown', e => {
      if (!e.altKey || !e.key.startsWith('Arrow')) return;
      e.preventDefault();
      const d = { ArrowLeft: [-24, 0], ArrowRight: [24, 0], ArrowUp: [0, -24], ArrowDown: [0, 24] }[e.key];
      el.style.left = parseFloat(el.style.left) + d[0] + 'px'; el.style.top = Math.max(36, parseFloat(el.style.top) + d[1]) + 'px';
    });
  }
  tb.addEventListener('click', e => { const b = e.target.closest('[data-w]'); if (b) ({ close: closeWin, min: minimize, back })[b.dataset.w](w); });
  w.body.addEventListener('click', e => {
    const b = e.target.closest('[data-go],[data-act],[data-open]'); if (!b) return;
    if (b.dataset.open) return openApp(b.dataset.open, b);
    if (b.dataset.go) { w.views.push(b.dataset.go); render(w); const bk = $('[data-w=back]', el); (bk && !bk.hidden ? bk : el).focus({ preventScroll: true }); return; }
    const act = b.dataset.act, v = b.dataset.v;
    ACT[act](w, b); if (!document.contains(w.el)) return; render(w);
    const again = $(`[data-act="${act}"]${v ? `[data-v="${v}"]` : ''}`, w.body); if (again) again.focus({ preventScroll: true });
  });
  w.body.addEventListener('input', e => temaInput(w, e.target));
  el.addEventListener('keydown', e => temaKey(w, e));
  w.body.addEventListener('change', e => {
    if ('hex' in e.target.dataset) return hexChange(w, e.target);
    if (!e.target.classList.contains('tf')) return temaChange(w, e.target);
    const d = e.target.value.replace(/\D/g, '').padStart(4, '0').slice(-4), h = Math.min(23, +d.slice(0, 2)), m = Math.min(59, +d.slice(2));
    e.target.value = String(h).padStart(2, '0') + ':' + String(m).padStart(2, '0');
    S[e.target.dataset.k] = e.target.value;
  });
}
function openMobile(id, fr, view) {
  if (M) { M.el.remove(); M = null; }
  const el = document.createElement('section');
  el.className = 'mapp'; el.tabIndex = -1; el.setAttribute('role', 'dialog'); el.setAttribute('aria-label', APPS[id].n);
  el.innerHTML = `<header class="mh"><button class="bk" data-w="back" aria-label="Voltar">${G.back}</button><span class="tt">${APPS[id].n}</span></header><div class="wb"></div>`;
  wins.append(el);
  M = { id, el, body: $('.wb', el) }; setView(M, view);
  render(M); wire(M); fly(el, fr); $('.bk', el).focus({ preventScroll: true });
}
function closeMobile() {
  if (!M) return;
  const el = M.el; M = null; syncHist();
  const done = () => el.remove();
  if (rm() || !el.animate) done(); else if (T().movimento === 'glitch') glitch(el, true).then(done, done); else el.animate([{ opacity: 1, transform: 'none' }, { opacity: 0, transform: 'scale(.92)' }], { duration: 180, easing: 'ease-in' }).finished.then(done, done);
}

/* ---------- Serviços: o explorador ----------
   À esquerda, por função ou por máquina; no meio, os serviços; à direita, só quando se escolhe um, a ficha dele.
   No celular são três telas, uma de cada vez. */
const svcDe = f => f === 'tudo' ? Object.keys(SVC) : f.startsWith('em-') ? Object.keys(SVC).filter(id => SVC[id][1] === f.slice(3)) : FUN[f][1].filter(id => SVC[id]);
const svcNome = f => f === 'tudo' ? 'Todos os serviços' : f.startsWith('em-') ? f.slice(3) : FUN[f][0];
const usaQuem = id => Object.keys(SVC).filter(x => SVC[x][2].includes(id));
function svcFiltros(atual, at) {
  const li = (f, icone) => `<button class="sb" ${at}="${at === 'data-go' ? 'fn:' : ''}${f}"${at === 'data-go' ? '' : ` data-act="fn" aria-current="${f === atual}"`}>${icone}<span>${f === 'tudo' ? 'Todos' : svcNome(f)}</span>${at === 'data-go' ? G.chev.replace('<svg ', '<svg class="chev" ') : ''}</button>`;
  const si = (a, b, d) => `<span class="si" style="--g1:${a};--g2:${b}">${d}</span>`;
  return li('tudo', si('#5fd3ff', '#0f7fb8', SYS.servicos)) + Object.keys(FUN).map(k => li(k, si(GRP[k][0], GRP[k][1], g2(GRP[k][2])))).join('') + `<h2 class="sdh">Onde roda</h2>` + MACH.map(m => li('em-' + m, si('#8894a0', '#48525c', G.server))).join('');
}
function svcLista(w, f) {
  const ids = svcDe(f).sort((a, b) => APPS[a].n.localeCompare(APPS[b].n, 'pt')), at = id => mob() ? `data-go="ficha:${id}"` : `data-act="svc" data-v="${id}" aria-pressed="${w.svc === id}"`;
  return `<div class="svh"><h1 class="h1">${svcNome(f)}</h1><div class="seg" role="group" aria-label="Mostrar como">${[['', 'Ícones'], ['l', 'Lista']].map(([v, n]) => `<button data-act="modo" data-v="${v}" aria-pressed="${(w.modo || '') === v}">${n}</button>`).join('')}</div></div>`
    + (w.modo ? `<div class="svl">${ids.map(id => `<button class="sv" ${at(id)}>${ic(id)}<span><b>${APPS[id].n}</b><small>${SVC[id][0]}</small></span></button>`).join('')}</div>`
      : `<div class="svg">${ids.map(id => `<button class="gi" ${at(id)}>${ic(id)}<span class="nm">${APPS[id].n}</span></button>`).join('')}</div>`);
}
function svcFicha(id) {
  const [faz, onde, usa] = SVC[id], off = S.state === 'off', q = usaQuem(id), at = x => mob() ? `data-go="ficha:${x}"` : `data-act="svc" data-v="${x}"`;
  const liga = (t, l) => l.length ? `<h2 class="sdh">${t}</h2><div class="lig">${l.map(x => `<button class="lg" ${at(x)}>${ic(x)}<span>${APPS[x].n}</span></button>`).join('')}</div>` : '';
  return `<div class="fic"><div class="fit">${ic(id)}<div><h1 class="h1">${APPS[id].n}</h1><p class="est${off ? ' off' : ''}"><i aria-hidden="true"></i>${off ? 'Sem contato' : 'Funcionando'}</p></div></div><p class="lead">${faz}</p><div class="acts"><button class="btn acc" data-open="${id}">Abrir</button><button class="lnk" data-act="soon">Reiniciar</button></div><div class="row"><span>Roda em</span><button class="lnk val" ${mob() ? `data-go="fn:em-${onde}"` : `data-act="fn" data-v="em-${onde}"`}>${onde}</button></div>${liga('Precisa de', usa)}${liga('Quem usa', q)}</div>`;
}
/* ---------- conteúdo dos apps: uma coisa principal por tela ---------- */
const phrase = (tx, extra = '') => `<div class="phrase"><p class="h1">${tx}</p>${extra}</div>`;
const SECS = { aparencia: ['Aparência', '#a996ff', '#6a4de0', G.theme], avisos: ['Avisos', '#ff9a76', '#e5503c', G.bell], maquinas: ['Máquinas', '#8894a0', '#48525c', G.server], pessoas: ['Pessoas', '#6cb6ff', '#2a6fe0', G.person], sobre: ['Sobre', '#4fd0c4', '#0b8079', G.mark] };
const secIcon = k => `<span class="si" style="--g1:${SECS[k][1]};--g2:${SECS[k][2]}">${SECS[k][3]}</span>`;
function pane(sec) {
  if (sec === 'aparencia') return paneAparencia();
  if (sec === 'avisos') return `
    <div class="fld"><span id="l-dnd">Não perturbe</span><button class="sw" role="switch" aria-labelledby="l-dnd" aria-checked="${S.dnd}" data-act="dnd"></button></div>
    <div class="fld"><span>Silêncio à noite</span><div class="tfs"><input class="tf" data-k="q1" aria-label="Começa às, em 24 horas" inputmode="numeric" maxlength="5" value="${S.q1}"><span>às</span><input class="tf" data-k="q2" aria-label="Termina às, em 24 horas" inputmode="numeric" maxlength="5" value="${S.q2}"></div></div>`;
  if (sec === 'maquinas') return MACH.map(m => `<div class="row"><span>${m}</span><span class="val">${S.state === 'off' ? 'Sem contato' : 'Em ordem'}</span></div>`).join('') + '<button class="lnk" data-act="soon">Adicionar máquina ou disco</button>';
  if (sec === 'pessoas') return '<div class="row"><span>Você</span><span class="val">Operador</span></div><div class="acts"><button class="lnk" data-act="soon">Trocar de pessoa</button><button class="lnk" data-act="soon">Sair</button></div>';
  return `<div class="about">${ic('paapeos')}<p class="h1" style="margin:0">paapeOS</p><p style="color:var(--ink2)">Shell v2, protótipo navegável.</p></div>`;
}
function embed(a) {
  return `<div class="emb${a.dk ? ' dk' : ''}" style="--c:${a.c}" role="img" aria-label="Interface do ${a.n} (exemplo)"><i style="left:-2%;top:-2%;bottom:-2%;width:19%;border-radius:0"></i><i class="c" style="left:22%;top:7%;width:26%;height:5%"></i><i style="left:22%;top:19%;width:36%;height:32%"></i><i class="c" style="left:61%;top:19%;width:35%;height:32%;opacity:.75"></i><i style="left:22%;top:56%;width:22%;height:36%"></i><i style="left:47%;top:56%;width:23%;height:36%"></i><i style="left:73%;top:56%;width:23%;height:36%"></i></div>`;
}
const VIEWS = {
  tocando: {
    main: () => `<h1 class="h1">Continuar assistindo</h1><div class="covers">${MEDIA.map((m, i) => `<button class="cv" data-go="play:${i}"><span class="art" style="${cover(m.h)}"></span><span class="cn">${m.n}</span></button>`).join('')}</div><button class="btn acc" data-open="seerr">Pedir um título</button>`,
    play: (w, i) => `<div class="np"><span class="art" style="${cover(MEDIA[i].h)}"></span><h1 class="h1">${MEDIA[i].n}</h1><div class="prog" role="img" aria-label="Andamento"><i></i></div><button class="pp" data-act="pp" aria-label="${w.paused ? 'Tocar' : 'Pausar'}">${w.paused ? G.play : G.pause}</button></div>`,
  },
  armazenamento: {
    main: () => `${S.state === 'warn' ? `<button class="warnrow" data-go="disco"><i class="wd" aria-hidden="true">!</i><span>Um disco dá sinais de desgaste</span>${G.chev}</button>` : ''}<p class="heroN">15 TB<small>livres</small></p><div class="meter" role="img" aria-label="Mais da metade do espaço está em uso"><i style="width:62%"></i></div><button class="lnk" data-go="usa">Ver o que ocupa espaço${G.chev}</button>`,
    usa: () => `<h1 class="h1">O que ocupa espaço</h1><div class="meter" aria-hidden="true">${USE.map(u => `<i style="flex:${u.v};background:${u.c}"></i>`).join('')}<i style="flex:15;background:none"></i></div>${USE.map(u => `<div class="row"><i class="sd" style="background:${u.c}"></i><span>${u.n}</span><span class="val">${u.v} TB</span></div>`).join('')}`,
    disco: w => `<h1 class="h1">Disco 3</h1><p class="lead">Funciona, mas dá sinais de desgaste. Troque nas próximas semanas.</p><div class="acts"><button class="btn acc" data-act="troca">Preparar a troca</button><button class="lnk" data-act="mais" aria-expanded="${!!w.mais}">${w.mais ? 'Menos' : 'Mais'}</button></div>${w.mais ? '<dl class="facts"><dt>Onde fica</dt><dd>nas, baia 3</dd><dt>Temperatura</dt><dd>Normal</dd><dt>Ligado há</dt><dd>4 anos</dd><dt>Erros recentes</dt><dd>Alguns, e aumentando</dd></dl><button class="lnk" data-act="copiar">Copiar relatório</button>' : ''}`,
  },
  ajustes: {
    main: w => {
      if (mob()) return `<h1 class="h1">Ajustes</h1>${Object.keys(SECS).map(k => `<button class="sb" data-go="sec:${k}">${secIcon(k)}<span>${SECS[k][0]}</span>${G.chev.replace('<svg ', '<svg class="chev" ')}</button>`).join('')}`;
      const s = w.sec || 'aparencia';
      return `<div class="set"><nav class="side" aria-label="Seções">${Object.keys(SECS).map(k => `<button class="sb" data-act="sec" data-v="${k}" aria-current="${k === s}">${secIcon(k)}<span>${SECS[k][0]}</span></button>`).join('')}</nav><div class="pane"><h1 class="h1">${SECS[s][0]}</h1>${pane(s)}</div></div>`;
    },
    sec: (w, k) => `<h1 class="h1">${SECS[k][0]}</h1>${pane(k)}`,
    temas: () => viewTemas(),
    tema: w => proprio(curId()) ? viewTema(w) : viewTemas(),
  },
  servicos: {
    main: w => mob() ? `<h1 class="h1">Serviços</h1>${svcFiltros('', 'data-go')}`
      : `<div class="set svc"><nav class="side" aria-label="Funções e máquinas">${svcFiltros(w.fn || 'tudo', 'data-v')}</nav><div class="pane">${svcLista(w, w.fn || 'tudo')}</div>${w.svc ? `<aside class="sfi" aria-label="Ficha do serviço">${svcFicha(w.svc)}</aside>` : ''}</div>`,
    fn: (w, f) => svcLista(w, f),
    ficha: (w, id) => svcFicha(id),
  },
  pastas: { main: () => `<ul class="files">${['Fotos', 'Documentos', 'Filmes e séries', 'Músicas'].map(n => `<li>${ic('pastas')}<span>${n}</span></li>`).join('')}</ul>` },
  maquinas: { main: () => `<h1 class="h1">${S.state === 'off' ? 'Sem contato' : 'Tudo em ordem'}</h1>${MACH.map(m => `<div class="row"><span>${m}</span><span class="val">${S.state === 'off' ? 'Sem contato' : 'Em ordem'}</span></div>`).join('')}` },
  terminal: { main: () => '<pre class="term" aria-label="Terminal"><b>operador@lab</b> ~ $ <i></i></pre>' },
  rede: { main: () => phrase(S.state === 'off' ? 'Sem contato com o lab.' : 'Internet funcionando.') },
  tarefas: { main: () => phrase('Tudo rodou esta noite.') },
  hangar: { main: () => phrase('Nenhum modelo em uso agora.') },
  alertas: { main: () => S.state === 'warn' ? phrase('Um disco pede atenção.', `<button class="lnk" data-open="armazenamento">Ver${G.chev}</button>`) : phrase('Nada fora do normal.') },
};
const ACT = {
  pp: w => { w.paused = !w.paused; },
  mais: w => { w.mais = !w.mais; },
  troca: () => toast('Troca preparada.'),
  copiar: () => toast('Relatório copiado.'),
  fn: (w, b) => { w.fn = b.dataset.v; w.svc = null; },
  svc: (w, b) => { const id = b.dataset.v; w.svc = w.svc === id && !b.closest('.sfi') ? null : id; },
  modo: (w, b) => { w.modo = b.dataset.v; },
  soon: () => toast('Sem ação neste protótipo.'),
  theme: (w, b) => usar(b.dataset.v),
  accent: (w, b) => rapido(t => poeDestaque(t, DESTAQUES.find(x => x[0] === b.dataset.v)[2])),
  vidro: (w, b) => rapido(t => { t.transparencia = +b.dataset.v; }),
  wall: (w, b) => rapido(t => { t.papel = { tipo: 'embutido', nome: b.dataset.v, veu: 0 }; }),
  ...actTema(),
  sec: (w, b) => { w.sec = b.dataset.v; },
  dnd: () => { S.dnd = !S.dnd; },
  padrao: () => { const ok = change(() => { const f = factory(); L.d = f.d; L.m = f.m; }); if (ok) refresh(); toast(ok ? 'Organização padrão restaurada.' : 'A organização já é a padrão.', ok); },
};
function render(w) {
  const [v, arg] = w.views.at(-1).split(':'), def = VIEWS[w.id], chave = w.views.join('/') + (w.sec || ''), mesma = w.chave === chave, pn = $('.pane', w.body), y0 = w.body.scrollTop, y1 = pn ? pn.scrollTop : 0, xt = $('.tms', w.body), x0 = xt ? xt.scrollLeft : 0, foco = w.body.contains(document.activeElement) ? document.activeElement.id : '';
  const h = def ? (def[v] || def.main)(w, arg) : embed(APPS[w.id]);
  w.body.innerHTML = h;
  w.body.classList.toggle('flush', /^<\w+ class="(set|emb|term)/.test(h));
  w.chave = chave;
  w.body.scrollTop = mesma ? y0 : 0;
  const pn2 = $('.pane', w.body), xt2 = $('.tms', w.body); if (pn2 && mesma) pn2.scrollTop = y1; if (xt2) { if (mesma) xt2.scrollLeft = x0; verTema(xt2); }
  if (w.id === 'ajustes') temaVivo(w);
  const fe = mesma && foco && document.getElementById(foco); if (fe) fe.focus({ preventScroll: true });
  const b = $('[data-w=back]', w.el);
  if (w !== M) b.hidden = w.views.length < 2;
  syncHist();
}

/* ---------- eventos ---------- */
function tap(e) {
  if (ED) { const r = nearRm(e); if (r) return removeItem(r); }
  const b = e.target.closest('[data-app],[data-stack],[data-sys]'); if (!b) return;
  if (ED && !b.dataset.sys) return edTap(b, e);
  if (b.dataset.app) openApp(b.dataset.app, b);
  else if (b.dataset.stack) openStack(b.dataset.stack, b);
  else if (b.dataset.sys === 'launcher') openLauncher(b);
  else openSearch(b);
}
dock.addEventListener('click', tap); pages.addEventListener('click', tap); layers.addEventListener('click', tap);
$('#b-brand').addEventListener('click', e => openMenu(e.currentTarget));
$('#b-search').addEventListener('click', e => openSearch(e.currentTarget));
$('#b-health').addEventListener('click', e => openHealth(e.currentTarget));
$('#b-bell').addEventListener('click', e => openShade(e.currentTarget));
pages.addEventListener('scroll', markDot, { passive: true });
$('#dots').addEventListener('click', e => { const b = e.target.closest('button'); if (b) pages.scrollTo({ left: $$('#dots button').indexOf(b) * pages.clientWidth, behavior: rm() ? 'auto' : 'smooth' }); });
const goBack = () => { if (LY) closeLayers(); else if (ED) exitEdit(); else if (M) back(M); };
addEventListener('popstate', () => {
  if (ignorePop) { ignorePop = false; return; }
  guard = false;
  if (mob() && depth() > 0) goBack();
  syncHist();
});
addEventListener('keydown', e => {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') { e.preventDefault(); openSearch($('#b-search')); }
  else if (e.key === 'Escape') goBack();
});
/* gestos do celular: borda esquerda volta; na tela inicial, puxar para cima abre a gaveta e para baixo abre a busca */
let gs = null;
os.addEventListener('pointerdown', e => { if (!mob()) return; const o = os.getBoundingClientRect(); gs = { x: e.clientX, y: e.clientY, edge: e.clientX - o.left < 22, top: e.clientY - o.top < 48, right: e.clientX - o.left > o.width / 2, home: !ED && !LY && !M && !!e.target.closest('#pages') }; }, true);
os.addEventListener('pointerup', e => {
  if (!gs) return;
  const dx = e.clientX - gs.x, dy = e.clientY - gs.y, g = gs; gs = null;
  if (g.edge && dx > 60 && Math.abs(dy) < 60) goBack();
  else if (g.top && dy > 60 && !isOpen('sh')) openShade($('#b-bell'), g.right ? 'controles' : 'avisos');
  else if (g.home && Math.abs(dx) < 40) { if (dy < -70) openLauncher(); else if (dy > 70) openSearch(); }
}, true);

/* ---------- arrumação: quem move é a pessoa, e fica guardado ---------- */
/* Cada formato (desktop, celular) tem a sua arrumação. Itens: id do app, ou "@chave" de um grupo. */
const LKEY = 'paapeos.arranjo';
const clone = o => JSON.parse(JSON.stringify(o));
const esc = s => String(s).replace(/[&<>"]/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
const factory = () => ({
  v: 1, n: 0,
  d: { dock: [...DOCK_D], rail: Object.keys(STACKS).map(k => '@' + k), stacks: clone(STACKS) },
  m: { dock: [...DOCK_M], pages: clone(PAGES_M), stacks: clone(STACKS) },
});
function sane(x) {
  if (!x || x.v !== 1 || !x.d || !x.m) return null;
  const okApp = id => typeof id === 'string' && Object.prototype.hasOwnProperty.call(APPS, id), uniq = a => [...new Set(a)];
  for (const f of [x.d, x.m]) {
    if (!f.stacks || typeof f.stacks !== 'object' || !Array.isArray(f.dock)) return null;
    for (const k of Object.keys(f.stacks)) {
      const s = f.stacks[k];
      if (!/^[a-z0-9]+$/.test(k) || !s || !Array.isArray(s.items)) { delete f.stacks[k]; continue; }
      s.items = uniq(s.items.filter(okApp)); s.n = String(s.n || 'Grupo').slice(0, 20);
    }
    f.dock = uniq(f.dock.filter(okApp));
  }
  const okIt = f => it => typeof it === 'string' && (it[0] === '@' ? !!f.stacks[it.slice(1)] : okApp(it));
  if (!Array.isArray(x.d.rail) || !Array.isArray(x.m.pages)) return null;
  x.d.rail = uniq(x.d.rail.filter(it => typeof it === 'string' && it[0] === '@' && x.d.stacks[it.slice(1)]));
  x.m.pages = x.m.pages.filter(Array.isArray).map(p => p.filter(okIt(x.m)));
  const seen = new Set(); x.m.pages = x.m.pages.map(p => p.filter(it => !seen.has(it) && seen.add(it)));
  x.n = +x.n || 0;
  return x;
}
function loadL() { try { const x = sane(JSON.parse(localStorage.getItem(LKEY))); if (x) return x; } catch (e) { } return factory(); }
let L = loadL(), UNDO = [];
function save() { try { localStorage.setItem(LKEY, JSON.stringify(L)); } catch (e) { } }
const F = () => L[mob() ? 'm' : 'd'];
const stk = k => F().stacks[k];
const shownApps = () => mob() ? [...F().dock, ...F().pages.flat().filter(x => x[0] !== '@')] : [...F().dock];
const nameOf = it => it[0] === '@' ? stk(it.slice(1)).n : APPS[it].n;
/* lugares: 'dock', 'rail' (grupos do dock, desktop), 'page:N' (celular), 'stack:chave' */
const CAP = { dock: () => mob() ? 3 : 8, rail: () => 8, page: () => 20, stack: () => 8 };
const FULL = { dock: 'O dock está cheio.', rail: 'Não cabe outro grupo no dock.', page: 'Esta página está cheia.', stack: 'Este grupo está cheio.' };
function arr(c, make) {
  const f = F(), i = c.indexOf(':'), t = i < 0 ? c : c.slice(0, i), a = i < 0 ? '' : c.slice(i + 1);
  if (t === 'dock') return f.dock;
  if (t === 'rail') return f.rail;
  if (t === 'page') { if (!f.pages[+a] && make) f.pages[+a] = []; return f.pages[+a]; }
  return f.stacks[a] ? f.stacks[a].items : null;
}
const kind = c => c.split(':')[0];
const room = (c, it) => { const a = arr(c); return !a ? kind(c) === 'page' : a.includes(it) || a.length < CAP[kind(c)](); };
function take(c, it) { const a = arr(c); if (!a) return; const i = a.indexOf(it); if (i >= 0) a.splice(i, 1); }
function put(c, it, i) {
  if (kind(c) === 'page') F().pages.forEach(p => { const j = p.indexOf(it); if (j >= 0) p.splice(j, 1); });
  const a = arr(c, true), j = a.indexOf(it);
  if (j >= 0) a.splice(j, 1);
  a.splice(Math.max(0, Math.min(a.length, i == null ? a.length : i)), 0, it);
}
function move(c0, c1, it, i) { if (c0 && c0 !== c1) take(c0, it); put(c1, it, i); }
/* grupo vazio some; grupo sem lugar na tela some; página vazia some */
function prune() {
  for (const f of [L.d, L.m]) {
    const refs = new Set(f.rail || f.pages.flat());
    for (const k of Object.keys(f.stacks)) if (!f.stacks[k].items.length || !refs.has('@' + k)) delete f.stacks[k];
    const live = it => it[0] !== '@' || !!f.stacks[it.slice(1)];
    if (f.rail) f.rail = f.rail.filter(live);
    else { f.pages = f.pages.map(p => p.filter(live)).filter(p => p.length); if (!f.pages.length) f.pages = [[]]; }
  }
}
function change(fn) {
  const snap = JSON.stringify(L);
  fn(); prune();
  if (JSON.stringify(L) === snap) return false;
  UNDO.push(snap); if (UNDO.length > 40) UNDO.shift();
  save();
  return true;
}
function undo() {
  const s = UNDO.pop(); if (!s) return;
  if (HOLD) HOLD = null;
  L = JSON.parse(s); save(); refresh(); say('Desfeito.');
}
function newStack(items) { const k = 'g' + (++L.n); F().stacks[k] = { n: 'Novo grupo', items }; return k; }
/* soltar um app sobre outro: os dois viram um grupo, no lugar do que estava parado */
function joinNew(c0, c, a, b) {
  const k = newStack([a, b]);
  if (c0) take(c0, b);
  const A = arr(c), i = A.indexOf(a);
  if (mob()) A.splice(i, 1, '@' + k); else { A.splice(i, 1); F().rail.push('@' + k); }
  return k;
}
prune();

/* ---------- modo de edição ---------- */
let ED = false, HOLD = null, DR = null, P = null, swallowT = 0, spaceAt = 0, sayN = 0;
const hold = $('#hold');
const edAttr = () => ED ? ' aria-describedby="ed-help"' : '';
function say(tx) { $('#say').textContent = tx + (sayN++ % 2 ? ' ' : ''); }
const scale = () => (os.getBoundingClientRect().width / os.offsetWidth) || 1;
const itemOf = el => el.dataset.app || '@' + el.dataset.stack;
function contOf(el) {
  const pg = el.closest('.pg'); if (pg) return 'page:' + $$('.pg', pages).indexOf(pg);
  const ly = el.closest('.ly'); if (ly) return ly.dataset.k ? 'stack:' + ly.dataset.k : null;
  if (el.closest('#dock')) return el.dataset.stack ? 'rail' : 'dock';
  return null;
}
const stackEl = k => $(`#dock [data-stack="${k}"], #pages [data-stack="${k}"]`);
function findEl(c, it) {
  const sel = '.mv' + (it[0] === '@' ? `[data-stack="${it.slice(1)}"]` : `[data-app="${it}"]`), t = c ? kind(c) : '';
  if (t === 'stack') return LY && LY.dataset.k === c.slice(6) ? $('.pop ' + sel, LY) : null;
  return $(sel, t === 'page' ? pages : dock);
}
function where(c, it) {
  const a = arr(c) || [], t = kind(c);
  const nm = t === 'dock' ? 'Dock' : t === 'rail' ? 'Grupos do dock' : t === 'page' ? 'Página ' + (+c.slice(5) + 1) : 'Grupo ' + stk(c.slice(6)).n;
  return `${nm}, posição ${a.indexOf(it) + 1} de ${a.length}`;
}

/* troca de lugar com movimento: mede antes, muda, anima a diferença */
const flipSet = () => $$('#dock > *, #pages .pg > *, #layers .pop .gi');
const fkey = e => (e.closest('#dock') ? 'd' : e.closest('#pages') ? 'p' : 's') + (e.dataset.app || (e.dataset.stack ? '@' + e.dataset.stack : e.dataset.sys ? '$' + e.dataset.sys : '|'));
function flip(fn) {
  if (rm() || !os.animate) return fn();
  const a = new Map(), sc = scale();
  flipSet().forEach(e => { if (!e.classList.contains('ph')) a.set(fkey(e), e.getBoundingClientRect()); });
  fn();
  flipSet().forEach(e => {
    if (e.classList.contains('ph')) return;
    const r0 = a.get(fkey(e)), r1 = e.getBoundingClientRect();
    if (!r0) { if (a.size) e.animate([{ transform: 'scale(.5)', opacity: 0 }, { transform: 'none', opacity: 1 }], { duration: 220, easing: spr() }); return; }
    const dx = (r0.left - r1.left) / sc, dy = (r0.top - r1.top) / sc;
    if ((Math.abs(dx) > .5 || Math.abs(dy) > .5) && Math.hypot(dx, dy) < 420) e.animate([{ transform: `translate(${dx}px,${dy}px)` }, { transform: 'none' }], { duration: 240, easing: 'cubic-bezier(.2,.8,.2,1)' });
  });
}
function refresh() { flip(() => { renderDock(); renderPages(true); refreshStack(); }); }

function drawDots() {
  $('#dots').innerHTML = $$('.pg', pages).map((_, i) => `<button aria-label="Página ${i + 1}"><i></i></button>`).join('');
  markDot();
}
function markDot() {
  const i = pageIdx();
  $$('#dots button').forEach((d, j) => { d.classList.toggle('on', i === j); if (i === j) d.setAttribute('aria-current', 'true'); else d.removeAttribute('aria-current'); });
}

function enterEdit(press, focusEl) {
  if (ED) return;
  ED = true; gs = null;
  os.classList.add('edit'); $('#b-done').hidden = false;
  $$('#dock .mv, #pages .mv, #layers .pop .mv').forEach(e => e.setAttribute('aria-describedby', 'ed-help'));
  if (mob()) { const f = F(); if (f.pages.length < 3 && f.pages.at(-1).length) { pages.insertAdjacentHTML('beforeend', '<section class="pg"></section>'); drawDots(); } }
  const h = LY && LY.dataset.k && $('.pop h2', LY); if (h) h.outerHTML = nameField(LY.dataset.k);
  syncHist();
  say('Modo de edição. Espaço segura um item, as setas movem, Delete tira da tela, Esc conclui.');
  if (!press) { const f = focusEl && document.contains(focusEl) ? focusEl : $('#dock .mv, #pages .mv'); if (f) f.focus({ preventScroll: true }); }
}
function exitEdit() {
  if (!ED) return;
  if (DR) endDrag(true);
  if (HOLD) dropHold();
  const had = os.contains(document.activeElement) && document.activeElement !== $('#b-done');
  ED = false; os.classList.remove('edit'); $('#b-done').hidden = true;
  if (LY && (LY.dataset.k || LY.classList.contains('lp') || LY.classList.contains('cm'))) closeLayers(false);
  renderDock(); renderPages(true); syncHist();
  if ($('#toast').classList.contains('act')) hideToast();
  say('Edição concluída.');
  if (!had) { const f = $('#dock button'); if (f) f.focus({ preventScroll: true }); }
}
$('#b-done').addEventListener('click', exitEdit);

function removeAt(c, it, nextRef) {
  const n = nameOf(it), st = it[0] === '@';
  if (!change(() => take(c, it))) return;
  refresh();
  toast(`${n} saiu da tela.`, true);
  say(`${n} saiu da tela. ${st ? 'Os apps continuam' : 'Continua'} em Todos os apps.`);
  const f = nextRef && findEl(nextRef[0], nextRef[1]);
  (f || $('#b-done')).focus({ preventScroll: true });
}
function removeItem(el) {
  const c = contOf(el); if (!c) return;
  const nx = [el.nextElementSibling, el.previousElementSibling].find(e => e && e.classList.contains('mv'));
  removeAt(c, itemOf(el), nx ? [contOf(nx), itemOf(nx)] : null);
}
function fromLauncher(id, kb) {
  const m = mob(), n = APPS[id].n, c = m ? 'page:' + pageIdx() : 'dock', lugar = m ? 'na tela inicial' : 'no dock';
  if (m ? F().pages.flat().includes(id) : F().dock.includes(id)) { closeLayers(false); return toast(`${n} já está ${lugar}.`); }
  if (!room(c, id)) return toast(FULL[kind(c)]);
  change(() => put(c, id));
  closeLayers(false); refresh();
  const el = findEl(c, id);
  if (kb && el) { el.focus({ preventScroll: true }); pick(el); } else { toast(`${n} está ${lugar}.`, true); say(`${n} está ${lugar}.`); }
}
function pin(id) {
  const n = APPS[id].n, has = F().dock.includes(id);
  if (!has && !room('dock', id)) return toast(FULL.dock);
  change(() => has ? take('dock', id) : put('dock', id));
  refresh(); toast(has ? `${n} saiu do dock.` : `${n} fixado no dock.`, true);
}
/* o "−" é só desenho: o toque é reconhecido pela distância até ele (44 px no celular) */
function nearRm(e) {
  if (e.detail === 0) return null;
  const R = (mob() ? 22 : 13) * scale(); let best = null, bd = R;
  $$('#dock .mv > .rm, #pages .mv > .rm, #layers .pop .mv > .rm').forEach(m => {
    const r = m.getBoundingClientRect(); if (!r.width) return;
    const d = Math.hypot(r.left + r.width / 2 - e.clientX, r.top + r.height / 2 - e.clientY);
    if (d <= bd) { bd = d; best = m.parentElement; }
  });
  return best && !best.classList.contains('ph') ? best : null;
}
function edTap(b, e) {
  const kb = e.detail === 0;
  if (kb && performance.now() - spaceAt < 400) return;
  if (b.closest('.lp')) return fromLauncher(b.dataset.app, kb);
  if (!b.classList.contains('mv')) return;
  if (b.dataset.stack) return openStack(b.dataset.stack, b);
  if (kb) pick(b);
}

/* teclado: Espaço segura, as setas movem, Espaço solta */
function pick(el) {
  const it = itemOf(el), c = contOf(el); if (!c) return;
  HOLD = { item: it, c, c0: c, snap: JSON.stringify(L) };
  el.classList.add('held');
  say(`Segurando ${nameOf(it)}. Esquerda e direita mudam a posição; cima e baixo mudam de lugar; Home volta ao primeiro lugar. Espaço solta, Esc cancela.`);
}
function conts(h) {
  const f = F(), st = h.item[0] === '@', a = arr(h.c) || [];
  const novo = kind(h.c) === 'stack' && a.length === 1 ? [] : ['new'];
  if (!mob()) return st ? ['rail'] : ['dock', ...f.rail.map(x => 'stack:' + x.slice(1)), ...novo];
  const pg = f.pages.map((_, i) => 'page:' + i), last = f.pages.at(-1);
  if (f.pages.length < 3 && last.length && !(last.length === 1 && last[0] === h.item)) pg.push('page:' + f.pages.length);
  return st ? pg : [...pg, 'dock', ...f.pages.flat().filter(x => x[0] === '@').map(x => 'stack:' + x.slice(1)), ...novo];
}
function holdMove(key) {
  const h = HOLD, a = arr(h.c), i = a.indexOf(h.item);
  if (key === 'ArrowLeft' || key === 'ArrowRight') {
    const j = i + (key === 'ArrowRight' ? 1 : -1);
    if (j < 0 || j >= a.length) return say(j < 0 ? 'Já é a primeira posição.' : 'Já é a última posição.');
    a.splice(i, 1); a.splice(j, 0, h.item);
  } else {
    const cs = conts(h), step = key === 'ArrowUp' ? -1 : 1, ok = c => c === 'new' ? (mob() || F().rail.length < CAP.rail()) : room(c, h.item);
    let n = key === 'Home' ? 0 : cs.indexOf(h.c) + step;
    while (n >= 0 && n < cs.length && !ok(cs[n])) n += step;
    if (n < 0 || n >= cs.length || cs[n] === h.c) return say(key === 'Home' ? 'Já está no primeiro lugar.' : 'Não há outro lugar nessa direção.');
    if (cs[n] === 'new') {
      const pi = kind(h.c) === 'page' ? +h.c.slice(5) : pageIdx();
      take(h.c, h.item);
      const k = newStack([h.item]);
      if (mob()) { const f = F(), tgt = f.pages[pi] && f.pages[pi].length < CAP.page() ? f.pages[pi] : f.pages.at(-1); tgt.push('@' + k); } else F().rail.push('@' + k);
      h.c = 'stack:' + k;
    } else { take(h.c, h.item); put(cs[n], h.item); h.c = cs[n]; }
    prune();
    if (kind(h.c) === 'page') h.c = 'page:' + F().pages.findIndex(p => p.includes(h.item));
  }
  save(); showHold();
}
function showHold() {
  const h = HOLD, t = kind(h.c);
  flip(() => { renderDock(); renderPages(true); });
  if (t === 'stack') { const k = h.c.slice(6), from = stackEl(k); pageOf(from); openStack(k, stackEl(k), { keep: true, quiet: true }); }
  else if (LY) closeLayers(false);
  if (t === 'page') pages.scrollTo({ left: +h.c.slice(5) * pages.clientWidth, behavior: 'instant' });
  const el = findEl(h.c, h.item);
  if (el) { el.classList.add('held'); el.focus({ preventScroll: true }); }
  say(where(h.c, h.item) + '.');
}
function pageOf(el) { const pg = el && el.closest('.pg'); if (pg) pages.scrollTo({ left: $$('.pg', pages).indexOf(pg) * pages.clientWidth, behavior: 'instant' }); }
function dropHold() {
  const h = HOLD; if (!h) return;
  HOLD = null;
  if (JSON.stringify(L) !== h.snap) { UNDO.push(h.snap); save(); }
  const el = findEl(h.c, h.item); if (el) el.classList.remove('held');
  say(`${nameOf(h.item)} solto. ${where(h.c, h.item)}.`);
}
function cancelHold() {
  const h = HOLD; if (!h) return;
  HOLD = null; L = JSON.parse(h.snap); save();
  if (LY && !(kind(h.c0) === 'stack' && LY.dataset.k === h.c0.slice(6))) closeLayers(false);
  refresh();
  if (kind(h.c0) === 'stack') { const k = h.c0.slice(6); pageOf(stackEl(k)); openStack(k, stackEl(k), { keep: true, quiet: true }); }
  else if (kind(h.c0) === 'page') pages.scrollTo({ left: +h.c0.slice(5) * pages.clientWidth, behavior: 'instant' });
  const el = findEl(h.c0, h.item); if (el) el.focus({ preventScroll: true });
  say(`Cancelado. ${nameOf(h.item)} voltou ao lugar.`);
}
addEventListener('keydown', e => {
  if (!ED) return;
  const t = e.target, k = e.key, stop = () => { e.preventDefault(); e.stopImmediatePropagation(); };
  if (DR && k === 'Escape') { stop(); return endDrag(true); }
  if (t.matches && t.matches('input,textarea')) return;
  if (HOLD) {
    if (k.startsWith('Arrow') || k === 'Home') holdMove(k);
    else if (k === ' ' || k === 'Enter') { spaceAt = performance.now(); dropHold(); }
    else if (k === 'Escape') cancelHold();
    else if (k === 'Delete' || k === 'Backspace') { const el = findEl(HOLD.c, HOLD.item); dropHold(); if (el) removeItem(el); }
    else if (k === 'Tab') return dropHold();
    else return;
    return stop();
  }
  const mv = t.classList && t.classList.contains('mv') && !t.closest('.lp') ? t : null;
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && k.toLowerCase() === 'z') { stop(); undo(); }
  else if (mv && k === ' ') { stop(); spaceAt = performance.now(); pick(mv); }
  else if (mv && (k === 'Delete' || k === 'Backspace')) { stop(); removeItem(mv); }
}, true);
addEventListener('keyup', e => { if (ED && e.key === ' ' && e.target.classList && e.target.classList.contains('mv')) e.preventDefault(); }, true);

/* ponteiro: toque longo entra na edição; em edição, arrastar move */
const isWall = t => t === os || t === pages || t.id === 'wall' || t.classList.contains('pg');
const inR = (r, x, y, m = 0) => x >= r.left - m && x <= r.right + m && y >= r.top - m && y <= r.bottom + m;
const ctr = e => { const r = ($('.ic, .pile', e) || e).getBoundingClientRect(); return [(r.left + r.right) / 2, (r.top + r.bottom) / 2]; };
const sibs = (parent, sel) => $$(sel, parent).filter(e => !e.classList.contains('ph'));
const buzz = () => { try { if (navigator.vibrate) navigator.vibrate(12); } catch (e) { } };
os.addEventListener('click', e => { if (performance.now() < swallowT) { swallowT = 0; e.stopPropagation(); e.preventDefault(); } }, true);
document.addEventListener('touchmove', e => { if (DR) e.preventDefault(); }, { passive: false });
os.addEventListener('pointerdown', e => {
  if (e.button || DR || HOLD || P) return;
  const it = e.target.closest('.mv, .lp .gi');
  if (it ? it.classList.contains('ph') : (LY || M || !isWall(e.target))) return;
  const touch = e.pointerType === 'touch';
  if (!ED) {
    if (!mob() && !touch) return;
    P = { it, x: e.clientX, y: e.clientY, id: e.pointerId, touch };
    P.t = setTimeout(() => {
      const p = P; if (!p) return;
      swallowT = Infinity; buzz(); enterEdit(true);
      if (p.it && document.contains(p.it)) startDrag(p.it, p.lx == null ? p.x : p.lx, p.ly == null ? p.y : p.ly, p.id); else p.long = true;
    }, 450);
  } else if (it) {
    P = { it, x: e.clientX, y: e.clientY, id: e.pointerId, touch };
    if (touch) P.t = setTimeout(() => { const p = P; if (p && document.contains(p.it)) startDrag(p.it, p.x, p.y, p.id); }, 140);
  }
});
addEventListener('pointermove', e => {
  if (DR) { if (e.pointerId === DR.pid) dragMove(e.clientX, e.clientY); return; }
  const p = P; if (!p || e.pointerId !== p.id || p.long) return;
  const d = Math.hypot(e.clientX - p.x, e.clientY - p.y);
  p.lx = e.clientX; p.ly = e.clientY;
  if (ED && !p.touch) { if (d > 5) startDrag(p.it, e.clientX, e.clientY, p.id); }
  else if (d > 10) { clearTimeout(p.t); P = null; }
});
const pEnd = cancel => e => {
  if (DR && e.pointerId === DR.pid) return endDrag(cancel);
  if (P && e.pointerId === P.id) { clearTimeout(P.t); if (P.long) swallowT = performance.now() + 350; P = null; }
};
addEventListener('pointerup', pEnd(false)); addEventListener('pointercancel', pEnd(true));

function startDrag(it, x, y, pid) {
  if (P) clearTimeout(P.t);
  P = null; gs = null;
  const item = itemOf(it), lp = !!it.closest('.lp'), c0 = lp ? null : contOf(it);
  const icn = $('.ic, .pile', it), r = it.getBoundingClientRect(), sz = icn.offsetWidth * scale();
  const cx = r.left + r.width / 2, cy = r.top + (icn.offsetTop + icn.offsetHeight / 2) * scale();
  const g = document.createElement('div');
  g.className = 'ghost'; g.style.setProperty('--gs', sz + 'px');
  g.innerHTML = item[0] === '@' ? pile(item.slice(1), shownApps()) : ic(item);
  document.body.append(g);
  DR = { pid, item, c0, it, g, sz, ox: x - cx, oy: y - cy, x, y, tgt: null, hi: null, cand: null, lock: 0, edge: 0 };
  it.classList.remove('held'); it.classList.add('ph');
  if (lp) { hold.append(it); closeLayers(false); }
  os.classList.add('dragging');
  dragMove(x, y);
  requestAnimationFrame(() => g.classList.add('on'));
  say(`Arrastando ${nameOf(item)}.`);
}
const into = (el, wait) => { const k = el.dataset.stack, c = 'stack:' + k; return c === DR.c0 ? null : room(c, DR.item) ? { k: 'into', el, key: k, wait } : { k: 'full', c }; };
function insRow(c, list, x, endRef, parent) { let i = 0; while (i < list.length && ctr(list[i])[0] < x) i++; return { k: 'ins', c, parent, ref: i < list.length ? list[i] : endRef }; }
function insGrid(c, list, x, y, parent) {
  if (!list.length) return { k: 'ins', c, parent, ref: null };
  let b = 0, bd = 1e9;
  list.forEach((e, j) => { const [cx, cy] = ctr(e), d = Math.hypot(cx - x, (cy - y) * 1.6); if (d < bd) { bd = d; b = j; } });
  return { k: 'ins', c, parent, ref: list[x < ctr(list[b])[0] ? b : b + 1] || null };
}
/* plain: sem criar grupo (soltar sobre um app que não chegou a se inclinar vale como reordenar) */
function targetAt(x, y, plain) {
  const d = DR, st = d.item[0] === '@', sc = scale();
  const near = (list, rad) => list.find(e => { const [cx, cy] = ctr(e); return Math.hypot(cx - x, cy - y) < rad * sc; });
  if (LY && LY.dataset.k) {
    const pop = $('.pop', LY), g = $('.grid', pop);
    if (!st && d.c0 === 'stack:' + LY.dataset.k && inR(pop.getBoundingClientRect(), x, y, 10 * sc)) return insGrid(d.c0, sibs(g, '.gi'), x, y, g);
    return { k: 'out' };
  }
  if (LY) return null;
  if (inR(dock.getBoundingClientRect(), x, y, (mob() ? 8 : 30) * sc)) {
    const apps = sibs(dock, '.mv[data-app]'), rail = sibs(dock, '.mv[data-stack]');
    if (mob()) { if (st) return null; return room('dock', d.item) ? insRow('dock', apps, x, $('[data-sys=launcher]', dock), dock) : { k: 'full', c: 'dock' }; }
    if (st) return insRow('rail', rail, x, null, dock);
    const sep = $('.dsep', dock);
    if (sep && x > ctr(sep)[0]) {
      let b = null, bd = 1e9; rail.forEach(e => { const dd = Math.abs(ctr(e)[0] - x); if (dd < bd) { bd = dd; b = e; } });
      return b ? into(b) : null;
    }
    const j = plain ? null : near(apps.filter(e => e.dataset.app !== d.item), 17);
    if (j) return F().rail.length < CAP.rail() ? { k: 'join', el: j, c: 'dock', id: j.dataset.app, wait: 260 } : { k: 'full', c: 'rail' };
    if (!room('dock', d.item)) return { k: 'full', c: 'dock' };
    return insRow('dock', apps, x, [...dock.children].find(e => !e.classList.contains('ph') && !e.dataset.sys && !(e.dataset.app && e.classList.contains('mv'))) || null, dock);
  }
  if (mob() && inR(pages.getBoundingClientRect(), x, y)) {
    const i = pageIdx(), pg = $$('.pg', pages)[i]; if (!pg) return null;
    const c = 'page:' + i, list = sibs(pg, '.mv'), j = st ? null : near(list.filter(e => itemOf(e) !== d.item), 21);
    if (j && j.dataset.stack) return into(j, 200);
    if (j && !plain) return { k: 'join', el: j, c, id: j.dataset.app, wait: 260 };
    return room(c, d.item) ? insGrid(c, list, x, y, pg) : { k: 'full', c };
  }
  return null;
}
function movePh(t) {
  const d = DR, ph = d.it;
  if (t ? (ph.parentNode === t.parent && ph.nextElementSibling === t.ref) : ph.parentNode === hold) return;
  flip(() => {
    if (!t) return void hold.append(ph);
    ph.className = (t.c === 'dock' || t.c === 'rail' ? 'di' : t.c[0] === 'p' ? 'hi' : 'gi') + ' mv ph';
    t.parent.insertBefore(ph, t.ref);
  });
  d.lock = performance.now() + 170;
}
function setTarget(t) {
  const d = DR, joins = !!t && (t.k === 'into' || t.k === 'join');
  if (d.hi && (!joins || d.hi !== t.el)) { d.hi.classList.remove('into', 'join'); d.hi = null; }
  d.g.classList.toggle('merge', joins); d.g.classList.toggle('entra', !!t && t.k === 'into');
  d.tgt = t && t.k !== 'ins' && t.k !== 'out' ? t : null;
  if (!t) return;
  if (t.k === 'out') { movePh(null); closeLayers(false); return; }
  if (joins) { t.el.classList.add(t.k); d.hi = t.el; return; }
  if (t.k === 'ins') movePh(t);
}
function flipPage(dir) {
  const d = DR; if (!d) return;
  d.edge = 0;
  const n = $$('.pg', pages).length, i = pageIdx() + dir;
  if (i < 0 || i >= n) return;
  movePh(null); setTarget(null);
  pages.scrollTo({ left: i * pages.clientWidth, behavior: rm() ? 'instant' : 'smooth' });
  d.lock = performance.now() + 520;
  clearTimeout(d.lockT); d.lockT = setTimeout(() => DR === d && dragMove(d.x, d.y), 540);
}
const REST = 130;
function dragMove(x, y) {
  const d = DR; if (!d) return;
  d.x = x; d.y = y;
  d.g.style.transform = `translate(${x - d.ox - d.sz / 2}px,${y - d.oy - d.sz / 2}px)`;
  const now = performance.now(), gx = x - d.ox, gy = y - d.oy;
  if (!d.still || Math.hypot(x - d.still.x, y - d.still.y) > 9 * scale()) d.still = { x, y, at: now };
  if (mob() && !LY) {
    const o = os.getBoundingClientRect(), pr = pages.getBoundingClientRect(), m = 30 * scale();
    const edge = y > pr.top && y < pr.bottom ? (x < o.left + m ? -1 : x > o.right - m ? 1 : 0) : 0;
    if (edge !== d.edge) { clearTimeout(d.edgeT); d.edge = edge; if (edge) d.edgeT = setTimeout(() => DR === d && flipPage(edge), 520); }
  }
  if (now < d.lock) { clearTimeout(d.lockT); d.lockT = setTimeout(() => DR === d && dragMove(d.x, d.y), d.lock - now + 6); return; }
  const t = targetAt(gx, gy);
  /* na grade, abrir espaço pede uma pausa: quem está de passagem não empurra os vizinhos (e o alvo não foge) */
  if (t && t.k === 'ins' && t.parent !== dock && now - d.still.at < REST) {
    d.cand = null; clearTimeout(d.candT); d.candT = setTimeout(() => DR === d && dragMove(d.x, d.y), REST - (now - d.still.at) + 8);
    return setTarget(null);
  }
  if (t && t.wait) {
    const key = t.el || t.ref || t.parent;
    if (!d.cand || d.cand.key !== key || d.cand.k !== t.k) { d.cand = { key, k: t.k, at: now }; clearTimeout(d.candT); d.candT = setTimeout(() => DR === d && dragMove(d.x, d.y), t.wait + 12); }
    if (now - d.cand.at < t.wait) return;
  } else { d.cand = null; clearTimeout(d.candT); }
  setTarget(t);
}
function land(g, dest, sz, hide, done) {
  const fin = () => { g.remove(); if (dest) dest.classList.remove('landing'); if (done) done(); };
  if (!dest || rm() || !g.animate) return fin();
  const icn = $('.ic, .pile', dest) || dest, r = icn.getBoundingClientRect(), m = new DOMMatrix(getComputedStyle(g).transform);
  if (hide) dest.classList.add('landing');
  g.classList.add('land');
  g.animate([{ transform: `translate(${m.e}px,${m.f}px)`, opacity: 1 }, { transform: `translate(${r.left + (r.width - sz) / 2}px,${r.top + (r.height - sz) / 2}px)`, opacity: hide ? 1 : .2 }], { duration: 210, easing: 'cubic-bezier(.2,.8,.2,1)', fill: 'forwards' }).finished.then(fin, fin);
}
function endDrag(cancel) {
  const d = DR; if (!d) return;
  [d.edgeT, d.lockT, d.candT].forEach(clearTimeout);
  if (!cancel) {
    /* vale o ponto onde soltou, mesmo sem ter feito a pausa */
    const gx = d.x - d.ox, gy = d.y - d.oy;
    let f = targetAt(gx, gy);
    if (f && f.k === 'out') { movePh(null); closeLayers(false); f = targetAt(gx, gy); }
    if (f && f.k === 'join' && !(d.tgt && d.tgt.k === 'join' && d.tgt.el === f.el)) f = targetAt(gx, gy, true);
    if (f && f.k === 'ins') { movePh(f); d.tgt = null; } else d.tgt = f && f.k !== 'out' ? f : null;
  }
  DR = null;
  os.classList.remove('dragging');
  if (d.hi) d.hi.classList.remove('into', 'join');
  swallowT = performance.now() + 350;
  const t = d.tgt, ph = d.it, c1 = ph.parentNode === hold ? null : contOf(ph), nm = nameOf(d.item);
  let dest = null, hide = true, after = null, msg = `${nm} voltou ao lugar.`;
  if (!cancel) {
    if (t && t.k === 'full') toast(FULL[kind(t.c)]);
    else if (t && t.k === 'into') {
      if (change(() => move(d.c0, 'stack:' + t.key, d.item))) { dest = () => stackEl(t.key); hide = false; msg = `${nm} entrou no grupo ${stk(t.key).n}.`; }
    } else if (t && t.k === 'join') {
      let key;
      if (change(() => { key = joinNew(d.c0, t.c, t.id, d.item); })) {
        dest = () => stackEl(key); hide = false; msg = `Grupo novo com ${APPS[t.id].n} e ${nm}.`;
        after = () => { const el = stackEl(key); if (!el) return; openStack(key, el, { keep: true, nofocus: mob() }); const i = !mob() && LY && $('.stn', LY); if (i) { i.focus({ preventScroll: true }); i.select(); } };
      }
    } else if (c1) {
      let i = 0, e = ph; const st = d.item[0] === '@', inDock = kind(c1) === 'dock' || kind(c1) === 'rail';
      while ((e = e.previousElementSibling)) if (e.classList.contains('mv') && (!inDock || !!e.dataset.stack === st)) i++;
      if (change(() => move(d.c0, c1, d.item, i))) { const c = c1; dest = () => findEl(c, d.item); msg = `${nm} solto. ${where(kind(c) === 'page' ? 'page:' + F().pages.findIndex(p => p.includes(d.item)) : c, d.item)}.`; }
    }
  }
  ph.classList.remove('ph'); if (ph.parentNode === hold) ph.remove();
  refresh();
  let el = dest ? dest() : null;
  if (!el && d.c0) { el = findEl(d.c0, d.item) || (kind(d.c0) === 'stack' ? stackEl(d.c0.slice(6)) : null); if (el && !el.dataset.app && d.item[0] !== '@') hide = false; }
  land(d.g, el, d.sz, hide, after);
  say(msg);
}

/* menu do ícone (desktop): clique direito, tecla de menu ou Shift F10 */
function ctxMenu(it, e) {
  const app = it && it.dataset.app, st = it && it.dataset.stack, c = it && contOf(it), item = it && itemOf(it), mv = !!it && it.classList.contains('mv');
  const nx = mv && [it.nextElementSibling, it.previousElementSibling].find(x => x && x.classList.contains('mv')), nxr = nx ? [contOf(nx), itemOf(nx)] : null;
  const rows = [];
  if (ED) { if (mv && st) rows.push(['ren', 'Renomear']); if (mv) rows.push(['rm', 'Tirar da tela']); rows.push(['done', 'Concluído']); }
  else { if (it) rows.push(['open', 'Abrir']); if (app) rows.push(['pin', F().dock.includes(app) ? 'Tirar do dock' : 'Fixar no dock']); rows.push(['edit', 'Editar']); }
  /* o menu de um ícone nasce junto dele, sem cobrir o dock; o do papel de parede, onde o ponteiro está */
  let x = e.clientX, y = e.clientY, y2 = y;
  if (it) { const r = it.getBoundingClientRect(), dk = it.closest('#dock') ? dock.getBoundingClientRect() : r; x = r.left + r.width / 2; y = Math.min(r.top, dk.top); y2 = r.bottom; }
  const keep = it && it.closest('#dock') ? it : null;
  const l = layer('mn cm', `<div class="menu glass" role="menu" aria-label="${it ? esc(nameOf(item)) : 'Tela inicial'}">${rows.map(([k, n]) => `<button role="menuitem" data-c="${k}">${n}</button>`).join('')}</div>`, keep);
  const m = $('.menu', l), o = os.getBoundingClientRect(), sc = scale(), w = m.offsetWidth, h = m.offsetHeight, lx = (x - o.left) / sc, ly = (y - o.top) / sc, ly2 = (y2 - o.top) / sc;
  m.style.left = Math.max(8, Math.min(os.offsetWidth - w - 8, lx - (it ? w / 2 : 6))) + 'px';
  m.style.top = Math.max(8, ly > os.offsetHeight / 2 ? ly - h - 8 : ly2 + 8) + 'px';
  l.addEventListener('click', ev => {
    const b = ev.target.closest('[data-c]'); if (!b) return;
    const k = b.dataset.c, live = it && document.contains(it) ? it : null;
    closeLayers(k === 'pin' || k === 'done');
    if (k === 'open') { if (app) openApp(app, live); else openStack(st, stackEl(st)); }
    else if (k === 'pin') pin(app);
    else if (k === 'edit') enterEdit(false, live);
    else if (k === 'done') exitEdit();
    else if (k === 'ren') { openStack(st, stackEl(st), { keep: true, nofocus: true }); const i = LY && $('.stn', LY); if (i) { i.focus({ preventScroll: true }); i.select(); } }
    else if (k === 'rm' && c) removeAt(c, item, nxr);
  });
  $('button', l).focus({ preventScroll: true });
}
os.addEventListener('contextmenu', e => {
  if (e.target.closest('input, .wb, .menu')) return;
  const it = e.target.closest('#dock [data-app], #dock [data-stack], #pages .mv, .pop [data-app], .lp [data-app]');
  if (!it && !isWall(e.target)) return;
  e.preventDefault();
  if (DR || HOLD) return;
  if (mob()) { if (!ED && !P) enterEdit(true); return; }
  ctxMenu(it, e);
});
layers.addEventListener('change', e => { if (e.target.classList.contains('stn')) rename(e.target); });
layers.addEventListener('keydown', e => {
  const t = e.target, m = t.closest && t.closest('.menu');
  if (t.classList.contains('stn')) {
    if (e.key !== 'Enter' && e.key !== 'Escape') return;
    e.preventDefault(); e.stopPropagation();
    if (e.key === 'Escape') { const s = stk(LY.dataset.k); if (s) t.value = s.n; }
    t.blur();
    const g = LY && $('.pop .gi', LY); if (g) g.focus({ preventScroll: true });
  } else if (m && (e.key === 'ArrowDown' || e.key === 'ArrowUp')) {
    e.preventDefault();
    const bs = $$('button', m), i = bs.indexOf(document.activeElement);
    bs[(i + (e.key === 'ArrowDown' ? 1 : bs.length - 1)) % bs.length].focus();
  }
});
function rename(inp) {
  const k = LY && LY.dataset.k, s = k && stk(k); if (!s) return;
  const v = inp.value.replace(/\s+/g, ' ').trim().slice(0, 20);
  if (!v || v === s.n) { inp.value = s.n; return; }
  change(() => { s.n = v; });
  inp.value = v;
  renderDock(); renderPages(true);
  lyOpener = stackEl(k); if (lyOpener) lyOpener.setAttribute('aria-expanded', 'true');
  $('.pop', LY).setAttribute('aria-label', v);
  say(`Grupo renomeado para ${v}.`);
}
$('#toast').addEventListener('click', e => { if (e.target.closest('[data-undo]')) { toastU(); hideToast(); } });

/* ---------- temas: guardar, usar e editar ----------
   A = { tema: 'auto' ou id, auto: {clara, escura}, ult: último usado de cada base, temas: [{id, doc}] }.
   Os embutidos nunca mudam: editar um deles cria uma cópia. */
const AKEY = 'paapeos.aparencia', IKEY = 'paapeos.imagem.', MAX_TEMAS = 30;
const fabricaA = () => ({ v: 1, tema: 'auto', auto: { clara: 'claro', escura: 'escuro' }, ult: { clara: 'claro', escura: 'escuro' }, n: 0, temas: [] });
function loadA() {
  const r = fabricaA();
  try {
    const x = JSON.parse(localStorage.getItem(AKEY));
    if (!ehObj(x) || x.v !== 1) return r;
    const vistos = new Set();
    for (const q of Array.isArray(x.temas) ? x.temas.slice(0, MAX_TEMAS) : []) {
      if (!ehObj(q) || typeof q.id !== 'string' || !/^t\d{1,6}$/.test(q.id) || vistos.has(q.id)) continue;
      const l = lerTema(q.doc); if (!l.tema) continue;
      vistos.add(q.id); r.temas.push({ id: q.id, doc: l.tema }); r.n = Math.max(r.n, +q.id.slice(1));
    }
    const ha = id => typeof id === 'string' && (tem(EMBUTIDOS, id) || vistos.has(id));
    if (x.tema === 'auto' || ha(x.tema)) r.tema = x.tema;
    for (const g of ['auto', 'ult']) for (const b of ['clara', 'escura']) if (ehObj(x[g]) && ha(x[g][b])) r[g][b] = x[g][b];
  } catch (e) { }
  return r;
}
let A = loadA(), AUNDO = [], aKey = '', aAt = 0;
{ const q = { light: 'claro', dark: 'escuro' }[Q.get('theme')] || Q.get('theme'); if (q === 'auto' || (q && temaDe(q))) A.tema = q; }
function saveA() { try { localStorage.setItem(AKEY, JSON.stringify(A)); } catch (e) { } }
function temaDe(id) { if (tem(EMBUTIDOS, id)) return EMBUTIDOS[id]; const x = A.temas.find(q => q.id === id); return x && x.doc; }
const proprio = id => !tem(EMBUTIDOS, id) && !!temaDe(id);
const curId = () => { const id = A.tema === 'auto' ? A.auto[mqDark.matches ? 'escura' : 'clara'] : A.tema; return temaDe(id) ? id : 'claro'; };
function T() { return temaDe(curId()); }
const todosTemas = () => [...Object.keys(EMBUTIDOS), ...A.temas.map(x => x.id)];

/* imagens ficam só neste aparelho, sempre redesenhadas em JPEG (nada do arquivo original sobra) */
const IMGS = new Map();
function imagem(ref) {
  if (!IMGS.has(ref)) { let d = null; try { d = localStorage.getItem(IKEY + ref); } catch (e) { } IMGS.set(ref, d && /^data:image\/jpeg;base64,[A-Za-z0-9+/=]+$/.test(d) ? d : null); }
  return IMGS.get(ref);
}
try { const uso = new Set(A.temas.map(x => x.doc.papel.ref).filter(Boolean)); Object.keys(localStorage).filter(k => k.startsWith(IKEY) && !uso.has(k.slice(IKEY.length))).forEach(k => localStorage.removeItem(k)); } catch (e) { }

let papelNaTela = '';
const veuCss = t => t.papel.veu ? `linear-gradient(${rgba(t.base === 'escura' ? '#000000' : '#ffffff', t.papel.veu / 100)},${rgba(t.base === 'escura' ? '#000000' : '#ffffff', t.papel.veu / 100)}),` : '';
function applyTheme() {
  const t = T(), v = variaveis(t);
  os.dataset.theme = dark() ? 'dark' : 'light'; os.dataset.mov = t.movimento;
  for (const k in v) os.style.setProperty(k, v[k]);
  document.body.style.setProperty('--r', v['--r']); /* o ícone arrastado mora fora do shell */
  const p = JSON.stringify(t.papel) + t.base;
  if (p !== papelNaTela) { papelNaTela = p; $('#wall').style.backgroundImage = veuCss(t) + papelCss(t.papel, dark(), imagem); $('#wall').classList.toggle('meio', ['horizonte', 'circuito', 'orbita'].includes(t.papel.nome)); }
}
/* toda mudança de aparência passa por aqui: aplica, grava e pode ser desfeita. Arrastar um controle conta como uma mudança só */
function mudaA(fn, chave) {
  const antes = JSON.stringify(A), now = performance.now();
  fn();
  if (JSON.stringify(A) === antes) return false;
  if (!(chave && chave === aKey && now - aAt < 900)) { AUNDO.push(antes); if (AUNDO.length > 60) AUNDO.shift(); }
  aKey = chave || ''; aAt = now;
  saveA(); applyTheme();
  return true;
}
function desfazA() {
  const s = AUNDO.pop(); if (!s) return false;
  aKey = ''; A = JSON.parse(s); saveA(); applyTheme(); renderAll(); say('Desfeito.');
  return true;
}
function usar(id) {
  if (id !== 'auto' && !temaDe(id)) return;
  const antes = curId(), gl = T().movimento === 'glitch';
  mudaA(() => { A.tema = id; if (id !== 'auto') A.ult[temaDe(id).base] = id; });
  if (curId() !== antes && (gl || T().movimento === 'glitch')) glitchTela();
}
const usarEscuro = on => { if (on === dark()) return; const b = on ? 'escura' : 'clara', id = A.ult[b]; usar(temaDe(id) && temaDe(id).base === b ? id : on ? 'escuro' : 'claro'); };

function nomeLivre(n) {
  const ha = new Set(todosTemas().map(id => temaDe(id).nome)); let r = n.slice(0, MAX_NOME).trim(), i = 2;
  while (ha.has(r)) { const s = ' ' + i++; r = n.slice(0, MAX_NOME - s.length).trim() + s; }
  return r;
}
const cabe = () => A.temas.length < MAX_TEMAS || (toast('Já são muitos temas. Exclua um antes.'), false);
function novoTema(doc, nome) { const id = 't' + (++A.n); A.temas.push({ id, doc: Object.assign(clone(doc), { nome: nomeLivre(nome) }) }); return id; }
/* garante um tema editável no lugar do que está em uso (no automático, a cópia entra na vaga de dia ou de noite) */
function editavel(id) {
  if (proprio(id)) return id;
  const d = temaDe(id), n = novoTema(d, 'Meu ' + d.nome);
  if (A.tema === 'auto') A.auto[d.base] = n; else A.tema = n;
  A.ult[d.base] = n;
  return n;
}
/* os controles da Aparência: no automático valem para o dia e para a noite, como sempre foi */
function rapido(fn, chave) {
  const ids = A.tema === 'auto' ? [A.auto.clara, A.auto.escura] : [A.tema], novos = ids.filter(id => !proprio(id));
  if (A.temas.length + novos.length > MAX_TEMAS) { cabe(); return; }
  let feitos = [];
  mudaA(() => { feitos = ids.map(id => editavel(id)); feitos.forEach(id => fn(temaDe(id))); }, chave);
  if (novos.length) toast(`Salvo em ${feitos.map(id => temaDe(id).nome).join(' e ')}.`, desfazA);
}
function excluir(id) {
  const d = temaDe(id); if (!proprio(id)) return;
  mudaA(() => {
    A.temas = A.temas.filter(x => x.id !== id);
    const f = { clara: 'claro', escura: 'escuro' };
    for (const g of ['auto', 'ult']) for (const b in f) if (A[g][b] === id) A[g][b] = f[b];
    if (A.tema === id) A.tema = f[d.base];
  });
  toast(`Tema ${d.nome} excluído.`, desfazA);
}
/* um campo do tema em uso. Só estes caminhos existem */
function pega(t, c) { const [a, b, i] = c.split('.'); return i != null ? t[a][b][+i] : b ? t[a][b] : t[a]; }
function poe(c, v, chave) {
  if (!proprio(curId())) return;
  const id = curId();
  mudaA(() => {
    const t = temaDe(id), [a, b, i] = c.split('.');
    if (c === 'cores.destaque') poeDestaque(t, v);
    else if (c === 'base') { poeBase(t, v); if (A.tema === 'auto') { for (const q of ['clara', 'escura']) if (A.auto[q] === id) A.auto[q] = q === 'clara' ? 'claro' : 'escuro'; } A.tema = id; A.ult[v] = id; }
    else if (i != null) t[a][b][+i] = v; else if (b) t[a][b] = v; else t[a] = v;
    const l = lerTema(t); if (l.tema) A.temas.find(x => x.id === id).doc = l.tema;
  }, chave);
}

/* ---------- glitch: um tranco curto e único ao abrir, fechar e trocar de tema ---------- */
function glitch(el, rev) {
  if (rm() || !el.animate) return Promise.resolve();
  const c = rgba(T().brilho.cor, .9), d = rgba(T().brilho.cor2, .9), f = n => `drop-shadow(${n}px 0 0 ${c}) drop-shadow(${-n}px 0 0 ${d})`;
  const k = [
    { clipPath: 'inset(46% -20px 44% -20px)', translate: '-16px 0', filter: f(7) },
    { clipPath: 'inset(8% -20px 58% -20px)', translate: '11px 0', filter: f(5) },
    { clipPath: 'inset(52% -20px 6% -20px)', translate: '-6px 0', filter: f(3) },
    { clipPath: 'inset(-60px)', translate: '2px 0', filter: f(1.5) },
    { clipPath: 'inset(-60px)', translate: '0 0', filter: 'none' },
  ].map(q => Object.assign(q, { easing: 'steps(1,end)' }));
  if (rev) { k.reverse(); k.push({ clipPath: 'inset(50% 0 50% 0)', translate: '0 0', filter: 'none' }); }
  return el.animate(k, { duration: rev ? 190 : 250 }).finished.catch(() => { });
}
function glitchTela() {
  if (rm() || !os.animate) return;
  const g = document.createElement('div'); g.className = 'gx'; g.setAttribute('aria-hidden', 'true');
  const b = T().brilho, cs = [b.cor, b.cor2];
  g.innerHTML = [8, 21, 37, 52, 68, 83].map((y, i) => `<i style="top:${y}%;height:${[1.6, 4, 1, 5.5, 1.4, 3][i]}%;background:${rgba(cs[i % 2], [.75, .3, .85, .24, .7, .34][i])}"></i>`).join('');
  os.append(g);
  $$('i', g).forEach((e, i) => e.animate([{ transform: `translateX(${i % 2 ? -70 : 60}%)`, opacity: 0 }, { transform: `translateX(${i % 2 ? 12 : -18}%)`, opacity: 1, offset: .3 }, { transform: `translateX(${i % 2 ? -4 : 8}%)`, opacity: .8, offset: .55 }, { transform: `translateX(${i % 2 ? 90 : -90}%)`, opacity: 0 }], { duration: 300, delay: i * 14, easing: 'steps(6,end)', fill: 'both' }));
  $('#wall').animate([{ translate: '-14px 0', filter: 'saturate(1.8)' }, { translate: '9px 0' }, { translate: '-3px 0' }, { translate: '0 0', filter: 'none' }], { duration: 260, easing: 'steps(4,end)' });
  setTimeout(() => g.remove(), 420);
}

/* ---------- miniaturas ---------- */
const folha = document.head.appendChild(document.createElement('style')), classesP = new Map();
/* papéis grandes entram uma vez só na folha de estilo; a miniatura leva a classe */
function classeP(p, dk) {
  const k = JSON.stringify([p.tipo, p.nome, p.ref, p.cores, p.angulo, dk]);
  if (!classesP.has(k)) { const c = 'pw' + classesP.size; classesP.set(k, c); folha.sheet.insertRule(`.${c}{background-image:${papelCss(p, dk, imagem)}}`, folha.sheet.cssRules.length); }
  return classesP.get(k);
}
const estilo = v => Object.entries(v).map(([k, x]) => `${k}:${x}`).join(';');
function mini(t) {
  const v = variaveis(t), dk = t.base === 'escura', s = {};
  for (const k of ['--acc', '--surf', '--ink', '--ink2b', '--ga', '--gd', '--r', '--neon-on']) s[k] = v[k];
  return `<span class="mini" style="${estilo(s)}"><i class="mw ${classeP(t.papel, dk)}"></i>${t.papel.veu ? `<i class="mw" style="background:${rgba(dk ? '#000000' : '#ffffff', t.papel.veu / 100)}"></i>` : ''}<i class="mg"><b></b><b></b><em></em></i><i class="md"><b></b><b></b><b></b></i></span>`;
}
const botaoTema = (id, on) => `<button class="tm" data-act="theme" data-v="${id}" aria-pressed="${on}"><span class="mq"${id === 'auto' ? '' : ` style="--r:${temaDe(id).cantos / 100}"`}>${id === 'auto' ? mini(temaDe(A.auto.clara) || EMBUTIDOS.claro) + mini(temaDe(A.auto.escura) || EMBUTIDOS.escuro) : mini(temaDe(id))}</span><span class="tn">${id === 'auto' ? 'Automático' : esc(temaDe(id).nome)}</span></button>`;
const filaTemas = () => `<div class="tms" role="group" aria-label="Tema">${['auto', ...todosTemas()].map(id => botaoTema(id, A.tema === id)).join('')}</div>`;
const tiraTemas = w => { const x = $('.tms', w.body); if (x && !x.classList.contains('big')) { const l = x.scrollLeft; x.outerHTML = filaTemas(); const y = $('.tms', w.body); y.scrollLeft = l; verTema(y); } };
const faixa = (id, n, c, v, a, b, u = '') => `<div class="fld"><label for="${id}">${n}</label><input id="${id}" type="range" data-f="${c}" min="${a}" max="${b}" value="${v}" aria-valuetext="${v}${u}" style="--p:${(v - a) / (b - a) * 100}%"></div>`;
function cores6(t) {
  const c = t.cores.destaque, d = DESTAQUES.find(x => x[2] === c);
  return DESTAQUES.map(x => `<button class="swt" data-act="accent" data-v="${x[0]}" aria-label="${x[1]}" aria-pressed="${x === d}" style="--c:${x[2]}"><i></i></button>`).join('');
}
const papeis = t => WALLS.map(([v, n]) => `<button class="wl ${classeP({ tipo: 'embutido', nome: v }, dark())}" data-act="wall" data-v="${v}" aria-label="${n}" aria-pressed="${t.papel.tipo === 'embutido' && t.papel.nome === v}"></button>`).join('');

/* o tema em uso fica sempre à vista na fileira */
function verTema(x, jaFoi) { if (!jaFoi) requestAnimationFrame(() => x.isConnected && verTema(x, 1)); const b = $('[aria-pressed=true]', x); if (!b) return; const l = b.offsetLeft - x.offsetLeft, m = 18; if (l - m < x.scrollLeft) x.scrollLeft = l - m; else if (l + b.offsetWidth + m > x.scrollLeft + x.clientWidth) x.scrollLeft = l + b.offsetWidth + m - x.clientWidth; }
/* ---------- telas ---------- */
function paneAparencia() {
  const t = T();
  return `
    <div class="fld col"><span>Tema</span>${filaTemas()}</div>
    <div class="fld"><span>Cor</span><div class="sws">${cores6(t)}</div></div>
    <div class="fld"><span>Papel de parede</span><div class="wls">${papeis(t)}</div></div>
    <div class="fld"><span>Transparência</span>${opcoes('vidro', VIDROS, String(t.transparencia))}</div>
    <div class="fld"><label for="rg-t">Ajuste fino</label><input id="rg-t" type="range" min="0" max="100" value="${t.transparencia}" style="--p:${t.transparencia}%"></div>
    <div class="acts lks"><button class="lnk" data-go="temas">Editar temas${G.chev}</button><button class="lnk" data-act="padrao">Restaurar organização padrão</button></div>`;
}
function viewTemas() {
  const id = curId(), n = esc(temaDe(id).nome);
  return `<h1 class="h1">Temas</h1><div class="tms big" role="group" aria-label="Temas">${todosTemas().map(x => botaoTema(x, x === id)).join('')}</div>
    <div class="acts lks" role="group" aria-label="Ações para ${n}"><button class="btn acc" data-act="editar">${proprio(id) ? 'Editar' : 'Editar uma cópia'}</button><button class="lnk" data-act="duplicar">Duplicar</button><button class="lnk" data-act="exportar">Exportar</button>${proprio(id) ? '<button class="lnk" data-act="excluir">Excluir</button>' : ''}<button class="lnk" data-act="importar">Importar</button></div>`;
}
const LINHAS = [['texto', 'Texto'], ['textoSecundario', 'Texto secundário'], ['textoNoPapel', 'Nomes no papel de parede'], ['destaqueTexto', 'Links'], ['sobreDestaque', 'Texto dos botões'], ['superficie', 'Vidro e janelas'], ['fundo', 'Fundo dos apps'], ['destaqueBrilho', 'Realce'], ['atencao', 'Atenção'], ['foco', 'Foco']];
function seletor(w, c) {
  if (w.cor !== c) return '';
  const v = pega(T(), c), h = w.hsl && w.hsl.c === c && deHsl(...w.hsl.v) === v ? w.hsl.v : hslDe(v);
  w.hsl = { c, v: h };
  return `<div class="pk" data-c="${c}">${[['Matiz', 360], ['Saturação', 100], ['Luz', 100]].map(([n, m], i) => `<input type="range" data-h="${i}" min="0" max="${m}" value="${Math.round(h[i])}" aria-label="${n}" style="--trk:${trilho(h, i)}">`).join('')}<label class="hx"><span>Código</span><input class="tf" data-hex type="text" maxlength="7" autocomplete="off" spellcheck="false" aria-label="Código da cor" value="${v}"></label></div>`;
}
function trilho([h, s, l], i) {
  const g = i === 0 ? [0, 60, 120, 180, 240, 300, 360].map(x => deHsl(x, 90, 55)) : i === 1 ? [deHsl(h, 0, l), deHsl(h, 100, l)] : ['#000000', deHsl(h, s, 50), '#ffffff'];
  return `linear-gradient(90deg,${g.join(',')})`;
}
const ponto = (w, c, n) => `<button class="swt" data-act="cor" data-v="${c}" aria-label="${n}" aria-expanded="${w.cor === c}"><i data-dot="${c}" style="--c:${pega(T(), c)}"></i></button>`;
const linhaCor = (w, c, n) => `<div class="fld cr"><span>${n}</span><span class="rz" data-rz="${c.replace('cores.', '')}"></span>${ponto(w, c, n)}</div>${seletor(w, c)}`;
const VIDROS = [['0', 'Opaco'], ['35', 'Fosco'], ['65', 'Vidro'], ['95', 'Cristal']];
const opcoes = (act, l, v) => `<div class="seg">${l.map(([k, n]) => `<button data-act="${act}" data-v="${k}" aria-pressed="${v === k}">${n}</button>`).join('')}</div>`;
function viewTema(w) {
  const t = T(), p = t.papel, dk = dark(), proprioD = !DESTAQUES.some(x => x[2] === t.cores.destaque);
  return `${mob() ? `<div class="pv" aria-hidden="true">${mini(t)}</div>` : ''}
    <input class="h1 edn" type="text" data-nome value="${esc(t.nome)}" maxlength="${MAX_NOME}" aria-label="Nome do tema" autocomplete="off" spellcheck="false">
    <div class="ctw" role="status"></div>
    <div class="fld"><span>Cor de destaque</span><div class="sws">${cores6(t)}<button class="swt outra" data-act="cor" data-v="cores.destaque" aria-label="Outra cor" aria-pressed="${proprioD}" aria-expanded="${w.cor === 'cores.destaque'}"${proprioD ? ` style="--c:${t.cores.destaque}"` : ''}><i${proprioD ? ' data-dot="cores.destaque"' : ''}></i></button></div></div>${seletor(w, 'cores.destaque')}
    <div class="fld"><span>Papel de parede</span><div class="wls">${papeis(t)}<button class="wl" data-act="degrade" aria-label="Degradê" aria-pressed="${p.tipo === 'degrade'}" style="background-image:${p.tipo === 'degrade' ? papelCss(p) : `linear-gradient(160deg,${t.cores.destaqueBrilho},${t.cores.destaque},${t.cores.superficie})`}"></button><button class="wl foto${p.tipo === 'imagem' ? ' ' + classeP(p, dk) : ''}" data-act="foto" aria-label="Imagem deste aparelho" aria-pressed="${p.tipo === 'imagem'}">${p.tipo === 'imagem' ? '' : G.foto}</button></div></div>
    ${p.tipo === 'degrade' ? `<div class="fld"><span>Cores do degradê</span><div class="sws">${p.cores.map((_, i) => ponto(w, 'papel.cores.' + i, 'Cor ' + (i + 1) + ' do degradê')).join('')}</div></div>${p.cores.map((_, i) => seletor(w, 'papel.cores.' + i)).join('')}${faixa('rg-an', 'Direção', 'papel.angulo', p.angulo, 0, 360, ' graus')}` : ''}
    ${p.tipo === 'imagem' ? faixa('rg-ve', 'Suavizar a imagem', 'papel.veu', p.veu, 0, 80, '%') : ''}
    ${faixa('rg-t', 'Transparência', 'transparencia', t.transparencia, 0, 100, '%')}
    ${faixa('rg-ca', 'Cantos', 'cantos', t.cantos, 0, 150, '%')}
    <div class="fld"><span>Movimento</span>${opcoes('mov', [['mola', 'Mola'], ['suave', 'Suave'], ['glitch', 'Glitch'], ['nenhum', 'Nenhum']], t.movimento)}</div>
    <button class="lnk" data-act="maisCores" aria-expanded="${!!w.mc}">${w.mc ? 'Menos cores' : 'Mais cores'}</button>
    ${w.mc ? `<div class="fld"><span>Base</span>${opcoes('base', [['clara', 'Clara'], ['escura', 'Escura']], t.base)}</div>
      ${LINHAS.map(([k, n]) => linhaCor(w, 'cores.' + k, n)).join('')}
      ${faixa('rg-br', 'Brilho da borda', 'brilho.forca', t.brilho.forca, 0, 100, '%')}
      ${t.brilho.forca ? linhaCor(w, 'brilho.cor', 'Brilho, cor 1') + linhaCor(w, 'brilho.cor2', 'Brilho, cor 2') : ''}
      ${p.tipo !== 'imagem' ? faixa('rg-ve', 'Véu no papel de parede', 'papel.veu', p.veu, 0, 80, '%') : ''}` : ''}
    <div class="acts lks"><button class="lnk" data-act="desfaz" ${AUNDO.length ? '' : 'disabled'}>Desfazer</button><button class="lnk" data-act="exportar">Exportar</button><button class="lnk" data-act="excluir">Excluir</button></div>`;
}

/* ---------- contraste ao vivo ---------- */
const AMOSTRAS = new Map();
function amostra(t, pronto) {
  const dk = t.base === 'escura', d = amostraDireta(t.papel, dk); if (d) return d;
  const k = t.papel.ref || t.papel.nome + dk;
  if (AMOSTRAS.has(k)) return AMOSTRAS.get(k);
  AMOSTRAS.set(k, null);
  const im = new Image(), src = papelCss(t.papel, dk, imagem).match(/^url\("(.+)"\)$/);
  if (!src) return { tudo: t.papel.cores.map(rgbDe), texto: t.papel.cores.map(rgbDe) };
  im.onload = () => {
    const c = document.createElement('canvas'); c.width = 60; c.height = 38;
    const x = c.getContext('2d'), e = Math.max(60 / im.width, 38 / im.height); x.drawImage(im, (60 - im.width * e) / 2, (38 - im.height * e) / 2, im.width * e, im.height * e);
    const px = x.getImageData(0, 0, 60, 38).data, r = { tudo: [], texto: [] };
    for (let y = 0; y < 38; y++) for (let q = 0; q < 60; q++) { const i = (y * 60 + q) * 4, v = [px[i], px[i + 1], px[i + 2]]; if ((q + y) % 3 === 0) r.tudo.push(v); if (y < 2 || (y > 24 && y < 33)) r.texto.push(v); }
    AMOSTRAS.set(k, r); if (pronto) pronto();
  };
  im.src = src[1];
  return null;
}
const emTema = w => w.views.at(-1) === 'tema' && proprio(curId());
function temaVivo(w) {
  if (!emTema(w) || !document.contains(w.el)) return;
  const t = T(), am = amostra(t, () => { const q = mob() ? M : W.get('ajustes'); if (q) temaVivo(q); });
  $$('[data-dot]', w.body).forEach(e => e.style.setProperty('--c', pega(t, e.dataset.dot)));
  const pv = $('.pv', w.body); if (pv) pv.innerHTML = mini(t);
  const dz = $('[data-act=desfaz]', w.body); if (dz) dz.disabled = !AUNDO.length;
  if (!am) return;
  const f = falhas(t, am), box = $('.ctw', w.body), tx = f.length ? `<i class="wd" aria-hidden="true">!</i><span>Difícil de ler: ${f.map(q => NOMES_TX[q.k]).join(', ')}.</span><button class="lnk" data-act="corrigir">Corrigir</button>` : '';
  if (box && box.dataset.tx !== tx) { box.dataset.tx = tx; box.innerHTML = tx; }
  $$('[data-rz]', w.body).forEach(e => { const q = f.find(z => z.k === e.dataset.rz); const h = q ? `<span>${(Math.floor(q.r * 10) / 10).toFixed(1).replace('.', ',')} de 4,5</span><button class="lnk" data-act="corrigir">Corrigir</button>` : ''; if (e.dataset.tx !== h) { e.dataset.tx = h; e.innerHTML = h; } });
}
function temaInput(w, e) {
  if (e.id === 'rg-t' && !emTema(w)) { const v = +e.value; e.style.setProperty('--p', v + '%'); return rapido(t => { t.transparencia = v; }, 'rg-t'); }
  if (e.dataset.f) {
    const v = +e.value, a = +e.min, b = +e.max;
    e.style.setProperty('--p', (v - a) / (b - a) * 100 + '%'); e.setAttribute('aria-valuetext', v + '');
    poe(e.dataset.f, v, e.dataset.f); return temaVivo(w);
  }
  if (e.dataset.h) {
    const pk = e.closest('.pk'), h = $$('[data-h]', pk).map(x => +x.value), c = deHsl(...h);
    w.hsl = { c: pk.dataset.c, v: h };
    $$('[data-h]', pk).forEach((x, i) => x.style.setProperty('--trk', trilho(h, i))); $('[data-hex]', pk).value = c;
    poe(pk.dataset.c, c, pk.dataset.c); temaVivo(w);
  }
}
function temaChange(w, e) {
  if (e.id === 'rg-t' && !emTema(w)) return tiraTemas(w);
  if (e.dataset.f === 'brilho.forca') { const on = !!$('[data-dot="brilho.cor"]', w.body); if (on !== !!+e.value) { render(w); const r = $('#rg-br', w.body); if (r) r.focus({ preventScroll: true }); } return; }
  if ('nome' in e.dataset) {
    const n = limpaNome(e.value).slice(0, MAX_NOME);
    if (!n || n === T().nome) { e.value = T().nome; return; }
    const id = curId(); mudaA(() => { const t = temaDe(id); t.nome = ''; t.nome = nomeLivre(n); }); e.value = T().nome; say(`Tema renomeado para ${T().nome}.`); temaVivo(w);
  }
}
/* o campo do código aceita só #rrggbb; qualquer outra coisa volta ao que era */
function temaKey(w, e) {
  const t = e.target;
  if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key.toLowerCase() === 'z' && emTema(w) && !t.matches('input[type=text]')) { e.preventDefault(); return void desfazA(); }
  if (e.key === 'Enter' && t.matches('input[data-nome],input[data-hex]')) { e.preventDefault(); t.blur(); }
  else if (e.key === 'Escape' && t.matches('input[data-nome]')) { e.preventDefault(); e.stopPropagation(); t.value = T().nome; t.blur(); }
}
function hexChange(w, e) {
  const pk = e.closest('.pk'), c = pk.dataset.c; let v = e.value.trim().toLowerCase(); if (/^[0-9a-f]{6}$/.test(v)) v = '#' + v;
  if (!/^#[0-9a-f]{6}$/.test(v)) { e.value = pega(T(), c); return toast('Use um código como #27e3ff.'); }
  w.hsl = null; poe(c, v); render(w);
}

/* ---------- arquivos ---------- */
function pedeArquivo(aceita, fn) {
  const i = document.createElement('input'); i.type = 'file'; i.accept = aceita; i.hidden = true; document.body.append(i);
  i.addEventListener('change', () => { const f = i.files[0]; i.remove(); if (f) fn(f); }); i.addEventListener('cancel', () => i.remove());
  i.click();
}
const vivoAj = () => mob() ? M && M.id === 'ajustes' && M : W.get('ajustes');
const redesenha = () => { const w = vivoAj(); if (w) render(w); };
async function importar(f) {
  if (f.size > MAX_TEXTO * 2) return toast('O arquivo é grande demais para ser um tema.');
  const r = lerTexto(await f.text());
  if (r.erro) return toast(r.erro);
  if (!cabe()) return;
  let id; mudaA(() => { id = novoTema(r.tema, r.tema.nome); A.tema = id; A.ult[r.tema.base] = id; });
  if (r.tema.movimento === 'glitch') glitchTela();
  redesenha(); toast(`Tema ${temaDe(id).nome} importado.`, desfazA);
}
function exportar(id) {
  const t = temaDe(id), u = URL.createObjectURL(new Blob([textoDoTema(t)], { type: 'application/json' })), a = document.createElement('a');
  a.href = u; a.download = 'tema-' + (norm(t.nome).replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '') || 'paapeos') + '.json'; a.hidden = true;
  document.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(u), 4000);
  toast(t.papel.tipo === 'imagem' ? 'Tema exportado. A imagem fica neste aparelho.' : 'Tema exportado.');
}
async function foto(f) {
  if (!/^image\/(png|jpeg|webp|avif)$/.test(f.type) || f.size > 30e6) return toast('Escolha uma imagem PNG, JPEG, WebP ou AVIF.');
  try {
    const b = await createImageBitmap(f), c = document.createElement('canvas'), x = c.getContext('2d'); let d = '', l = 1920, q = .82;
    do { const e = Math.min(1, l / Math.max(b.width, b.height)); c.width = Math.max(1, Math.round(b.width * e)); c.height = Math.max(1, Math.round(b.height * e)); x.fillStyle = '#808080'; x.fillRect(0, 0, c.width, c.height); x.drawImage(b, 0, 0, c.width, c.height); d = c.toDataURL('image/jpeg', q); l *= .8; q -= .06; } while (d.length > 1.3e6 && l > 700);
    const m = document.createElement('canvas'); m.width = 1; m.height = 3; const y = m.getContext('2d'); y.imageSmoothingQuality = 'high'; y.drawImage(c, 0, 0, 1, 3);
    const px = y.getImageData(0, 0, 1, 3).data, cores = [0, 4, 8].map(i => hexDe([px[i], px[i + 1], px[i + 2]])), ref = 'i' + Date.now().toString(36);
    localStorage.setItem(IKEY + ref, d); IMGS.set(ref, d);
    poe('papel', { tipo: 'imagem', ref, cores, veu: 0 }); redesenha();
  } catch (e) { toast(e && e.name === 'QuotaExceededError' ? 'Não há espaço para esta imagem neste aparelho.' : 'Não deu para abrir esta imagem.'); }
}
function actTema() {
  const abre = w => { if (w.views.at(-1) !== 'tema') w.views.push('tema'); w.cor = null; w.mc = false; };
  return {
    editar: w => { if (!proprio(curId())) { if (!cabe()) return; mudaA(() => editavel(curId())); } abre(w); },
    duplicar: () => { if (!cabe()) return; let n; mudaA(() => { const d = temaDe(curId()); A.tema = n = novoTema(d, 'Cópia de ' + d.nome); A.ult[d.base] = n; }); toast(`${temaDe(n).nome} criado.`, desfazA); },
    excluir: w => { excluir(curId()); if (w.views.at(-1) === 'tema') w.views.pop(); },
    exportar: () => exportar(curId()),
    importar: () => pedeArquivo('.json,application/json', importar),
    foto: () => pedeArquivo('image/png,image/jpeg,image/webp,image/avif', foto),
    degrade: () => { const t = T(), C = t.cores; if (t.papel.tipo !== 'degrade') poe('papel', { tipo: 'degrade', angulo: 160, cores: t.base === 'escura' ? [deHsl(hslDe(C.destaque)[0], 45, 20), deHsl(hslDe(C.destaque)[0], 40, 12), C.fundo] : [C.fundo, deHsl(hslDe(C.destaque)[0], 50, 84), deHsl(hslDe(C.destaque)[0], 45, 72)], veu: 0 }); },
    mov: (w, b) => { poe('movimento', b.dataset.v); if (b.dataset.v === 'glitch') glitchTela(); },
    base: (w, b) => poe('base', b.dataset.v),
    cor: (w, b) => { w.cor = w.cor === b.dataset.v ? null : b.dataset.v; w.hsl = null; },
    maisCores: w => { w.mc = !w.mc; w.cor = null; },
    desfaz: () => { desfazA(); },
    corrigir: () => { const am = amostra(T()); if (!am) return; const id = curId(), t = corrigir(T(), am); mudaA(() => { A.temas.find(x => x.id === id).doc = t; }); say('Contraste corrigido.'); },
  };
}


/* ---------- controle de revisão (fora do produto) ---------- */
const REV = [['Formato', 'mode', [['d', 'Desktop'], ['m', 'Celular']]], ['Tema', 'theme', [['auto', 'Auto'], ['claro', 'Claro'], ['escuro', 'Escuro'], ['cyberpunk', 'Cyberpunk']]], ['Estado', 'state', [['ok', 'Em ordem'], ['warn', 'Atenção'], ['off', 'Sem contato']]]];
function drawRev() { $('#rev-panel').innerHTML = REV.map(([n, k, o]) => `<div><span>${n}</span>${o.map(([v, l]) => `<button data-k="${k}" data-v="${v}" aria-pressed="${(k === 'theme' ? A.tema : S[k]) === v}">${l}</button>`).join('')}</div>`).join(''); }
function setMode(m) {
  if (ED) exitEdit();
  W.forEach(w => w.el.remove()); W.clear(); if (M) { M.el.remove(); M = null; }
  closeLayers(false); focusWin(null);
  S.mode = m; syncHist(); os.className = mob() ? 'mobile' : 'desktop';
  frame();
  renderAll();
}
function frame() {
  const f = mob() && innerWidth > 520;
  stage.classList.toggle('framed', f);
  os.style.transform = f && innerHeight < 876 ? `scale(${Math.max(.5, (innerHeight - 24) / 852).toFixed(3)})` : '';
  $('#rev').classList.toggle('top', mob() && !f);
}
$('#rev-tab').addEventListener('click', e => { const p = $('#rev-panel'); p.hidden = !p.hidden; e.currentTarget.setAttribute('aria-expanded', !p.hidden); });
$('#rev-panel').addEventListener('click', e => {
  const b = e.target.closest('button'); if (!b) return;
  const { k, v } = b.dataset;
  if (k === 'mode') setMode(v); else if (k === 'theme') { closeLayers(false); usar(v); renderAll(); } else { S[k] = v; closeLayers(false); os.dataset.state = S.state; renderAll(); }
  drawRev();
});
addEventListener('resize', frame);
mqDark.addEventListener('change', () => { applyTheme(); renderAll(); });

/* ---------- partida ---------- */
document.head.append(Object.assign(document.createElement('style'), { textContent: Object.entries(ICON).map(([k, v]) => `.i-${k} b{background-image:url("${v}")}`).join('') }));
if (Q.get('rev') === '0') $('#rev').hidden = true;
os.dataset.state = S.state;
applyTheme(); drawRev(); setMode(S.mode); tick(); setInterval(tick, 20000);
/* primeira execução: nenhuma frase; a primeira pilha dá um pulo, uma vez */
let seen = false; try { seen = !!localStorage.getItem('paapeos.visto'); localStorage.setItem('paapeos.visto', '1'); } catch (e) { }
if (Q.get('first') === '1' || (Q.get('first') !== '0' && !seen)) { const p = $('#dock [data-stack], #pages [data-stack]'); if (p) p.classList.add('hop'); }
