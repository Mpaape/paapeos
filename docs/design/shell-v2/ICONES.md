# Ícones do shell v2

Todos os ícones estão embutidos no `index.html` (SVG em data URI ou SVG inline). A página não carrega nada de fora.

## Logotipos reais (17)

Fonte única: projeto **dashboard-icons** (homarr-labs), baixados de
`https://cdn.jsdelivr.net/gh/homarr-labs/dashboard-icons/svg/<arquivo>.svg`.

Licença da coleção: **Apache License 2.0** (arquivo `LICENSE` do repositório). Os logotipos são marcas dos respectivos projetos; aqui servem só para identificar cada app.

| App no paapeOS | Arquivo na coleção | Fundo do ladrilho | Alteração |
|---|---|---|---|
| Plex | `plex.svg` | escuro `#1f2326` | removido o retângulo de fundo do SVG; o ladrilho faz esse papel |
| Seerr | `seerr.svg` | escuro `#131928` | nenhuma |
| Kavita | `kavita.svg` | verde `#4ac694`, de ponta a ponta | nenhuma |
| Sonarr | `sonarr.svg` | branco | nenhuma |
| Radarr | `radarr.svg` | branco | nenhuma |
| Prowlarr | `prowlarr.svg` | branco | nenhuma |
| Bazarr | `bazarr.svg` | branco | nenhuma |
| qBittorrent | `qbittorrent.svg` | branco | nenhuma |
| Vaultwarden | `vaultwarden.svg` | branco | nenhuma |
| Forgejo | `forgejo.svg` | branco | nenhuma |
| Hermes | `hermes.svg` | branco | `currentColor` trocado por `#14181c`; atributos de tamanho em `em` removidos |
| Longhorn | `longhorn.svg` | vinho `#5f224a` | nenhuma |
| Traefik | `traefik-proxy.svg` | branco | nenhuma |
| Grafana | `grafana.svg` | escuro `#181b1f` | nenhuma |
| Prometheus | `prometheus.svg` | branco | nenhuma |
| Alertmanager | `alertmanager.svg` | escuro `#1c1f24` | acrescentado `viewBox` (o arquivo só tinha largura e altura) |
| Gatus | `gatus.svg` | branco | nenhuma |

Em todos: a declaração XML, os comentários e os espaços entre as marcas foram retirados antes de embutir. O desenho não foi redesenhado nem recolorido, fora o que a tabela diz. O ladrilho arredondado, o brilho e a sombra em volta do logotipo são do paapeOS.

Onde aparecem: no dock, dentro dos grupos, em "Todos os apps", nos resultados da busca e, no caso do Plex e do Kavita, ao lado dos avisos que vieram deles.

Segunda conferência, feita nesta revisão em 2026-12-16: os 17 arquivos foram baixados de novo do mesmo endereço e comparados byte a byte com os que geram o `index.html`: 17 iguais, 0 diferentes. A licença foi relida em `raw.githubusercontent.com/homarr-labs/dashboard-icons/main/LICENSE`: Apache License 2.0. O teste automático conta 17 data URI de SVG no arquivo final.

Observações:
- **Hermes**: a coleção tem `hermes` (o agente que roda no lab). Usei o verdadeiro.
- **Alertmanager**: o logotipo oficial é a mesma chama do Prometheus. O ladrilho escuro distingue os dois.
- Os ladrilhos brancos valem nos dois temas: Vaultwarden, Hermes e Radarr são escuros e sumiriam num fundo escuro.
- Simple Icons não foi usado: a coleção acima cobriu tudo, em cores.

## Desenhados para o paapeOS (não são logotipos de ninguém)

| Item | Por quê | Como é |
|---|---|---|
| Hangar | hub de modelos do próprio lab; `hangar.svg` não existe na coleção (404) | arco de hangar âmbar em duas camadas, ladrilho azul-noite |
| Marca do paapeOS | produto próprio; `paapeos.svg` não existe (404) | monograma "p" |
| Tocando agora | app nativo | triângulo de tocar sobre disco, ladrilho coral |
| Pastas | app nativo | pasta em duas camadas, ladrilho azul |
| Armazenamento | app nativo | cilindro em duas camadas, ladrilho verde-água |
| Máquinas | app nativo | duas unidades empilhadas, ladrilho cinza |
| Rede | app nativo | três nós ligados, ladrilho violeta |
| Tarefas | app nativo | cartão com marca de feito, ladrilho âmbar |
| Alertas | app nativo | triângulo de atenção, ladrilho rosa |
| Terminal | app nativo | sinal de comando e cursor, ladrilho grafite |
| Serviços | app nativo | quatro blocos com lupa, ladrilho azul-claro |
| Grupos | Mídia, Downloads, Arquivos, Ferramentas, Monitoramento, Lab | um símbolo branco por grupo, uma cor para cada; grupo criado pela pessoa usa quatro blocos |
| Ajustes | app nativo | dois controles deslizantes, ladrilho prata |
| "Todos os apps" | controle do sistema, no dock | nove pontos coloridos sobre ladrilho claro |
| "Buscar" | controle do sistema, no dock do celular | lupa sobre ladrilho claro |
| Ícones das seções de Ajustes | Aparência, Avisos, Máquinas, Pessoas, Sobre | glifo branco sobre quadrado colorido, uma cor por seção |
| Glifos da interface | lupa, sino, voltar, seta, fechar, minimizar, marca de feito, tocar, pausar, lua, não perturbe, baixar, folha, pessoa, tema, servidor | traço arredondado |
| Indicador de saúde | um só, na barra | três formas: anel com marca (em ordem), disco âmbar com "!" (atenção), anel cinza vazio (sem contato) |
| Capas de exemplo em Tocando agora | não há imagem de ninguém | horizonte em gradiente, feito em CSS |
| Papéis de parede | Maré, Duna e Bruma | SVG e gradientes gerados dentro do arquivo |

Cada app nativo tem a sua cor e um glifo em duas camadas (fundo translúcido e frente cheia), com brilho e sombra. São do projeto paapeOS. Nenhum foi copiado de conjunto de ícones da Apple, do Google ou de terceiros.

O Terminal é app do próprio paapeOS, por isso tem ícone próprio. A coleção tem um `terminal.svg` genérico (existe, conferido hoje); não é logotipo de produto e não foi usado.

## Nomes que não existem na coleção

Conferidos hoje (resposta 404): `hangar.svg`, `paapeos.svg`.
Conferidos em 2026-12-15, na etapa anterior, e não repetidos hoje (404 na ocasião): `hermes-agent.svg`, `nous-research.svg`, `radarr-light.svg`, `bazarr-light.svg`.
