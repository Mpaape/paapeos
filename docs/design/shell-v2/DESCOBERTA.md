# Modelo de descoberta do paapeOS (shell v2)

Documento normativo: o redesenho e os críticos obedecem a ele. Todo "máximo" é teto duro. Atende a três pedidos do dono: "Muita informação na tela só deixa o usuário perdido", "camadas por design para então revelar os ícones específicos" e "também quero uma busca".

Termos. **Grupo**: o que o dono chama de seção; é uma stack no desktop e uma pasta no celular. **Pasta**: um grupo dentro de um grupo (um nível só). **Ficha**: a tela de um único objeto (um app, um disco, uma máquina). **Operador** e **família**: os dois perfis.

## Princípios

1. A tela inicial mostra grupos, não todos os apps. O ícone específico aparece quando o grupo é aberto.
2. Há sempre dois caminhos: os grupos, para quem está descobrindo, e a busca, para quem já sabe o que quer.
3. Em ordem é silêncio. Só o que saiu do normal ganha marca.
4. Número só depois de abrir um app. Jargão só na última camada.
5. Nada muda de lugar sozinho. Quem move é a pessoa, no modo de edição.

## 1. Camadas

### 1.1 As cinco camadas e o orçamento

| Camada | Responde | Elementos (máx.) | Palavras (máx.) | Números (máx.) |
|---|---|---|---|---|
| **C0 Repouso** (tela inicial) | "Onde estou? Está tudo bem?" | Barra: 5 itens no desktop (marca, lupa, indicador de saúde, sino, hora) e 3 no celular (hora, indicador, sino). De fábrica: 8 alvos somando grupos e dock. Teto do editor: 6 por página e 4 apps no dock | Só nomes de grupo (até 2 palavras cada) e, no celular, "Buscar". Nenhuma frase. De fábrica: 8 no total | 0 além da hora |
| **C1 Espiar** (camada temporária sobre a inicial) | "O que tem aqui? O que houve?" | Uma superfície por vez; tetos em 1.2 | 14 por linha | 1 por linha |
| **C2 App** (primeira tela de um app nativo) | A pergunta do app | 1 frase-título + 1 elemento principal (lista de até 8 linhas e 2 colunas, ou uma barra) + 1 ação | Título: 10. Linha: 6 | 1 no título e 1 por linha, sem decimais |
| **C3 Ficha** (um objeto) | "O que é, desde quando, o que posso fazer?" | 1 frase de estado + 6 fatos + 3 ações + o link "Detalhes técnicos" | 60 | 8 |
| **C4 Técnico** (só operador) | O dado cru | 1 objeto por tela; tabela e log permitidos | livre | livre |

Valem para todas: cada informação só aparece a partir da camada dela (seção 2); C1 nunca muda o estado do lab; C2 não tem ação que pare ou apague algo, nem botão por linha; voltar sobe exatamente um nível; fechar devolve o foco ao ícone de origem.

### 1.2 Superfícies de C1

| Superfície | Teto |
|---|---|
| Grupo aberto | 8 ícones com nome. Com mais: 7 + "Ver todos os N". Uma pasta dentro, no máximo |
| Frase de saúde | Até 3 frases de 12 palavras; cada uma leva à ficha. Em ordem: "Tudo funcionando." |
| Avisos | 5 avisos de uma frase + hora, depois "Mostrar mais". O aviso inteiro é o alvo: nenhum botão dentro |
| Busca | Vazia: 3 recentes + 3 sugestões. Digitando: 8 linhas, 3 por tipo |
| Menu do ícone | 1 linha de estado (só se anormal) + 4 ações: Abrir, Informações, Fixar no dock, Editar tela inicial |
| Menu do sistema | 6 itens: Tema, Não perturbe, Editar tela inicial, Ajustes, Trocar de pessoa, Sair |
| Todos os apps | Campo de busca + todos os apps separados por função (Mídia, Downloads, Arquivos, Ferramentas, Monitoramento, Lab), com a opção A a Z. Única superfície sem teto de ícones |
| Serviços | Explorador: filtra por função ou por máquina; a ficha só aparece quando se escolhe um serviço (para que serve, onde roda, do que precisa, quem usa) |

### 1.3 Como se passa de uma camada à outra

| Caminho | Desktop | Celular |
|---|---|---|
| Abrir um grupo | Clique no grupo: os apps abrem em grade, sem leque | Toque na pasta, que cresce a partir do ícone |
| Trocar de página | Deslizar com dois dedos, setas, pontos de página | Deslizar para o lado |
| Busca | Ctrl/Cmd+K, tecla "/", lupa | Campo "Buscar" junto ao dock, ou puxar o papel de parede para baixo |
| Frase de saúde | Clique no indicador | Toque no indicador |
| Avisos | Clique no sino | Puxar a barra para baixo |
| Menu do sistema | Clique na marca | Segundo puxão da cortina |
| Todos os apps | Último item do dock | Deslizar para cima a partir da alça |
| Menu do ícone | Clique direito | Toque longo |
| C1 para C2 | Clique ou Enter: a janela cresce do ícone | Toque: tela cheia |
| C2 para C3 | Clique na linha: painel lateral | Toque na linha: folha inferior |
| C3 para C4 | "Detalhes técnicos" | Igual |
| Voltar | Esc, clique fora, fechar | Gesto de voltar, arrastar a folha para baixo |

### 1.4 Tela inicial de fábrica

| Página | Grupo | Revela | Pasta dentro |
|---|---|---|---|
| 1 (uso) | Mídia | Plex, Seerr, Kavita, Tocando agora | Downloads: Sonarr, Radarr, Prowlarr, Bazarr, qBittorrent |
| 1 (uso) | Arquivos | Pastas, Armazenamento, Vaultwarden | |
| 1 (uso) | Ferramentas | Forgejo, Hangar, Hermes, Terminal | |
| 2 (cuidado do lab) | Lab | Máquinas, Rede, Tarefas, Longhorn, Traefik | |
| 2 (cuidado do lab) | Monitoramento | Alertas, Grafana, Prometheus, Alertmanager, Gatus | |

- As páginas não têm título e existem nos dois formatos. No desktop os grupos são stacks com nome sobre o papel de parede; o dock só tem apps.
- Dock de fábrica: Plex, Forgejo, Grafana, Hermes (operador); Plex, Seerr, Kavita (família). No desktop ele termina em "Todos os apps". Os ícones do dock não têm nome em repouso: o nome aparece ao passar o mouse, no foco e no toque longo.
- Contagem de fábrica na página 1 do operador: 3 grupos + 4 apps no dock + "Todos os apps" (desktop) ou "Buscar" (celular) = 8 alvos.
- Fixar no dock cria um atalho: o app continua no grupo.
- Ajustes não fica na inicial nem no dock. Chega-se a ele pelo menu do sistema, por Todos os apps ou pela busca.
- Apps nativos, com ícone desenhado na mesma família: Tocando agora, Pastas, Armazenamento, Máquinas, Rede, Tarefas, Alertas, Terminal, Ajustes. "Tocando agora" é o app nativo de mídia; tem esse nome para não repetir o do grupo. "Pastas" (pastas compartilhadas) é novo: não existe no produto hoje.
- App de terceiros abre a interface dele. O orçamento de C2 vale para os apps nativos. Os dois exemplos do protótipo: Armazenamento e Tocando agora.

### 1.5 Busca

- Acha apps, grupos, ações, ajustes, filmes, séries, livros, arquivos e máquinas. Resultados agrupados por tipo, com o melhor já selecionado.
- Teclado: setas movem, Enter abre ou executa, Esc fecha. À direita de cada resultado, o atalho ou gesto equivalente, quando existe.
- Entende palavra de gente: "filme" acha Plex, "livro" acha Kavita, "senha" acha Vaultwarden, "disco" acha Armazenamento.
- Ações pessoais ("tema escuro") aplicam na hora. Ações que mexem no lab ("reiniciar Plex", "inscrever máquina") só aparecem quando o verbo é digitado e pedem confirmação com a consequência escrita.
- Vazia: recentes e sugestões, nada mais. Sem resultado: "Nada com 'x'." + "Ver todos os apps".
- Alcança de C0 a C3. C4 não entra no índice.

### 1.6 Modo de edição

Mora em C0 como estado chamado. Em repouso não há sinal dele.

- Entrar: menu do ícone ou do fundo > "Editar tela inicial"; menu do sistema; busca ("editar tela inicial"); Ajustes > Tela inicial e Dock. No celular, segurar e arrastar um ícone também entra.
- Na tela: cada ícone ganha a marca "−" (ocultar) e surgem 2 controles, "Novo grupo" e "Concluir". Nada além disso.
- Arrastar reordena, leva a outra página (borda da tela), põe e tira de grupo, pasta e dock. Soltar um ícone sobre outro cria um grupo. Todo arrasto tem alternativa sem arrastar, para teclado e leitor de tela: no modo de edição o menu do ícone passa a ser "Mover para…", "Editar app" e "Ocultar".
- Tocar no nome de um grupo renomeia no lugar. Apagar um grupo devolve os apps a Todos os apps.
- Tocar num ícone abre "Editar app" (C3): Nome exibido, Ícone, Grupo, Quem vê (todos ou só operador). O endereço que o app abre fica em "Avançado" (C4).
- Não existe "Salvar": cada mudança vale na hora e persiste. "Concluir" ou Esc saem. "Restaurar o padrão" fica em Ajustes.
- O editor impõe os tetos: 6 por página, 4 no dock, uma pasta de profundidade.

### 1.7 Ajustes

É um app comum: a lista de categorias é C2, a tela da categoria é C3 (até 6 opções, uma coisa por tela) e "Avançado" é C4. No desktop, lista e categoria ficam lado a lado. Toda opção aplica ao vivo.

| Categoria | Quem vê | C3 | C4 (Avançado) |
|---|---|---|---|
| Aparência | todos | Tema (claro, escuro, automático), cor de destaque, papel de parede, tamanho dos ícones, tamanho do texto | Reduzir transparência e movimento, contraste |
| Tela inicial e Dock | todos | Editar tela inicial, nomes no dock, apps ocultos, restaurar o padrão | Desligar dicas, layout por formato de tela |
| Notificações | todos | Quais avisos (parou, pede atenção, novidades), canal (no paapeOS, no celular), horário de silêncio | Regras por app, destinos, tempos da escalada, aviso de teste |
| Idioma e região | todos | Idioma (pt, en, es), formato de hora | Fuso, primeiro dia da semana |
| Pessoas e acesso | operador | Pessoas com o papel de cada uma, "Convidar pessoa", "Ver como família" | Sessões, tokens, diário de quem fez o quê |
| Apps e serviços | operador | Lista de apps (abre a ficha), "Registrar app" | Permissões por app, origem (declarado ou descoberto) |
| Máquinas | operador | Máquinas da pool com estado, "Inscrever máquina" | Rótulos, drenar, remover, token de inscrição |
| Sobre e atualização | todos | Versão, "Atualizar", "Exportar configuração" | Importar, atualização automática, versão do servidor, licenças |

## 2. Onde mora cada informação

| Informação | Camada mínima |
|---|---|
| Hora; saúde geral (indicador, sem texto); selo de problema no ícone ou no grupo; ponto de aviso não lido; nomes dos grupos | C0 |
| Apps de cada grupo; frase do problema; avisos e a contagem deles; data; pessoa e perfil; tema e Não perturbe; resultados da busca; estado anormal de um app em uma linha | C1 |
| A resposta de cada app nativo: "15 TB livres, dados seguros"; "Nada tocando" e bibliotecas ("Filmes 65"); máquinas com ponto de estado; alertas disparando; "Os DNS concordam"; tarefas ativas; categorias de Ajustes | C2 |
| Fila de downloads e pedidos; discos (modelo, saudável ou não); CPU, memória e disco de uma máquina; disponibilidade de 7 dias de um check; tentativas e saída de uma tarefa; histórico; ações (reiniciar, drenar, cancelar, repetir); editar app e quem vê; opções de cada categoria de Ajustes | C3 |
| Temperatura, setores, horas ligado e tabela SMART; réplicas, claims e ponto de montagem; namespace, tipo, versão e papéis; endereços, portas, rotas e TLS; labels e estado cru; logs; sessões e tokens; diário; endereço que um app abre; versão do servidor | C4 |
| "Atualizado às" | Oculto; vira o estado "sem dados" quando o dado envelhece |
| Catálogo de rotas, adaptadores, `context.md`, inventário, heartbeat, lease, encarnação, amostras cruas | Fora do shell (API e CLI) |

### Cortado

- Todos os widgets (nem como opção na v2) e a linha de resumo do celular.
- Na barra: pílula com texto, contadores, data, usuário e papel, menus "Lab", "Apps" e "Diário".
- Selo numérico em ícone; selo verde ("No ar", "Pronto"); herói com números; medidor em toda linha.
- Colunas namespace, tipo, versão e papéis; botão "Reiniciar" por linha; botões dentro de aviso.
- Os 12 módulos com glifo inventado. Visão geral vira indicador + frase; Apps vira Todos os apps; Código, Modelos, Cofre e Agentes viram Forgejo, Hangar, Vaultwarden e Hermes; Serviços vai para C4; Diário vai para Ajustes.
- Seções "Serviços" e "Diário" na busca; recentes ou sugeridos que mexem na tela inicial.
- Tour, carrossel de boas-vindas, modal de novidades, lista de tarefas de configuração.

## 3. Estado sem painel e escalada

| Estado | Marca (forma + cor, nunca só cor) |
|---|---|
| Em ordem | Nenhuma. O indicador da barra fica neutro, sem cor |
| Atenção (degradou, nada parou) | Selo âmbar com "!" |
| Parado | Selo vermelho com "×" |
| Sem dados (provedor mudo, dado velho, sem contato) | Anel cinza vazio. Nunca verde |

- Em C0 um problema aparece em dois lugares e só neles: no indicador único (que mostra o estado mais grave) e em um selo, no ícone do app se ele está à vista no dock, senão no grupo que o contém. Selo não tem número.
- O sino só tem o ponto de "não lido", sem cor de estado, e apaga ao abrir a cortina.
- App novo ganha um ponto na cor de destaque antes do nome, até a primeira abertura. Não é selo de estado.
- Escada do problema, sempre a mesma: selo (C0), frase (C1), ficha do objeto (C3). Quem vem pelos ícones encontra a exceção no topo do app (C2), em frase; o resto colapsa em "Mais 11 em ordem".

| Situação | Aviso | O que sobe sozinho |
|---|---|---|
| Atenção | 1 aviso silencioso na cortina | Só os selos |
| Parado há 5 min | Aviso + push para o operador (para a família, só se o app é dela) | Uma faixa de uma frase sob a barra, que some em 8 s ou ao toque |
| Risco de perder dados, ou parado há 30 min sem ninguém abrir | O push repete uma vez | A frase de saúde abre sozinha na próxima abertura do paapeOS; dispensável |
| Sem dados há 5 min | Avisa o operador como em "parado"; a marca continua cinza | Igual a "parado" |
| Resolvido | O aviso vira "Resolvido" e sai em 24 h | Os selos somem sozinhos |

Nada sobe como modal, painel ou widget. Dentro dos apps, um valor anormal sobe exatamente uma camada e vira frase: o fato de C3 aparece no título de C2 ("node-2 com memória quase cheia") e a exceção de C2 vira selo em C0. Os tempos são valores iniciais, ajustáveis em Ajustes > Notificações > Avançado.

## 4. Descobrir sem tutorial

1. **Forma que se explica.** O grupo mostra um ícone só, com o símbolo do assunto dele; a gaveta tem alça; as páginas têm pontos; a busca tem lupa ou campo.
2. **Movimento a partir da origem.** Grupo, janela e ficha crescem do ícone tocado e voltam para ele.
3. **Busca que ensina e executa.** O campo diz "Buscar apps, arquivos, ações". As sugestões da busca vazia são coisas que a pessoa ainda não usou ("tema escuro", "editar tela inicial", "inscrever máquina").
4. **Estado vazio que ensina.** Uma frase e uma ação: "Nada novo." (cortina); "Arraste apps para cá." (grupo vazio); "Nenhuma tarefa. Enviar a primeira" (Tarefas).
5. **Menu do ícone.** Mostra o que dá para fazer com aquilo, incluindo "Editar tela inicial".
6. **Dica por comportamento.** Uma linha de até 12 palavras, presa ao elemento, no máximo uma por sessão; dispensada, não volta. Três gatilhos: abrir o mesmo app 3 vezes pela busca ou por Todos os apps ("Fixar no dock?"); abrir a busca 3 vezes pela lupa (mostra "Ctrl K"); primeiro arrasto de um ícone sobre outro ("Solte para criar um grupo.").
7. **Rótulo que antecipa.** "Ver todos os 38", "Mais 11 em ordem"; nunca "Mais".

### Família e operador

| | Operador | Família |
|---|---|---|
| Páginas e grupos | 2 páginas, 5 grupos | 1 página: Mídia e Arquivos, sem a pasta Downloads e sem Armazenamento |
| Indicador e avisos | O lab inteiro | Só o que ela usa, em palavras de casa: "Filmes fora do ar. O responsável já foi avisado." |
| Ações no lab | Sim, com confirmação | Nenhuma |
| C4 | Sim | Não existe: o link "Detalhes técnicos" não aparece |
| Busca | Tudo, inclusive ações | Apps, grupos, filmes, livros, arquivos e ajustes pessoais |
| Modo de edição | Completo, com "Editar app" e "Quem vê" | Arruma a própria tela e o dock |
| Ajustes | 8 categorias | 5: Aparência, Tela inicial e Dock, Notificações, Idioma e região, Sobre e atualização |

Cada pessoa tem a sua arrumação. "Quem vê" é do operador, por app e por grupo.

## 5. Primeira execução

1. A tela inicial já nasce pronta: os apps encontrados entram nos grupos de fábrica pela categoria. Sem assistente e sem perguntas.
2. Uma vez, os ícones voam para dentro das stacks (até 1,5 s; parado se o sistema pede movimento reduzido). Mostra que grupo contém apps.
3. Uma linha acima do dock, única exceção ao orçamento de palavras de C0. Desktop: "Abra um grupo para ver os apps. Ctrl K acha qualquer coisa." Celular: "Toque num grupo para ver os apps. Puxe para baixo para buscar." Some na primeira interação e não volta.
4. Só para o operador, um aviso na cortina (o sino mostra o ponto): "Seus apps já estão em grupos. Toque para arrumar do seu jeito." Leva ao modo de edição e some como qualquer aviso lido.
5. O que falta configurar não vira lista: aparece como estado vazio no próprio lugar (Máquinas sem nenhuma inscrita) e como sugestão na busca vazia.

## 6. Testes de aceitação

O protótipo tem dois cenários, trocáveis sem editar código e ambos capturados. **A** (padrão): um disco do nas com sinais de desgaste, nada parou. **B**: tudo em ordem.

| # | Teste | Como medir | Passa se |
|---|---|---|---|
| T1 | 5 segundos | Mostrar a captura de C0 por 5 s | A pessoa diz que é um sistema com apps em grupos, cita 2 grupos, sabe se algo pede atenção e aponta onde buscar. Não consegue citar número além da hora |
| T2 | Orçamento | Contar em cada captura | Dentro de 1.1 e 1.2 |
| T3 | Dígitos em C0 | Contar fora do relógio | 0 |
| T4 | Caixas em C0 | Contar superfícies com contorno ou fundo próprio | Só o dock e, no celular, o campo "Buscar" |
| T5 | Repetição | Cenário A: marcas de estado do mesmo problema em C0 | No máximo 2 |
| T6 | Silêncio | Cenário B | Nenhuma cor de estado em C0; nenhum selo de "ok" em C2 |
| T7 | App | Capturas de C2 | 1 bloco principal; no máximo 1 ação; nenhuma que pare ou apague; nenhuma por linha |
| T8 | Avisos | Captura da cortina | Até 5 avisos; 0 botões dentro deles |
| T9 | Busca | Usar o protótipo | Vazia com até 6 linhas; resultados por tipo, até 8; "tema escuro" + Enter muda o tema; "reiniciar" pede confirmação; setas, Enter e Esc funcionam |
| T10 | Fechar | Em cada camada | Esc, clique fora ou voltar fecham, e o foco volta à origem |
| T11 | Edição | Usar o protótipo | Em repouso não há engrenagem, "Editar" nem "Concluir". Arrastar reordena e move para grupo e dock; renomear funciona; tudo persiste ao recarregar |
| T12 | Aparência | Ajustes > Aparência | Tema, cor, papel de parede e tamanhos aplicam ao vivo e persistem ao recarregar |
| T13 | Família | "Ver como família" | 1 página, sem Ferramentas nem Downloads, sem ações, sem "Detalhes técnicos", 5 categorias em Ajustes |
| T14 | Jargão | Ler o texto do protótipo fora de C4 | Nenhum destes termos: workload, namespace, pod, control-plane, etcd, SMART, heartbeat, réplica, endereço IP |
| T15 | Jornadas | Contar os passos no protótipo | Dentro da tabela abaixo |

Passo = um clique, toque, gesto ou atalho; digitar uma consulta conta 1. Qualquer app e qualquer número ficam a no máximo 3 passos da tela inicial.

| # | Jornada | Caminho | Passos (máx.) |
|---|---|---|---|
| 1 | Primeira vez | Entender a tela: só olhar. Ver os apps: abrir um grupo | 0 e 1 |
| 2 | "Está tudo bem?" | Olhar o indicador. Para a frase, tocar nele | 0 e 1 |
| 3 | Abrir app conhecido | Dock; ou grupo > app; ou grupo > pasta > app | 1, 2 ou 3 |
| 4 | Achar sem saber onde está | Busca (abrir, digitar, Enter); ou Todos os apps > app | 3 ou 2 |
| 5 | Aviso no celular | Tocar no push cai na ficha. Da inicial: puxar, tocar | 1 ou 2 |
| 6 | Investigar um problema | Indicador > frase > ficha > "Detalhes técnicos" | 2 até a ficha, 3 até C4 (pelos ícones: 3 e 4) |
| 7 | Reiniciar um app | Busca: abrir, "reiniciar plex", Enter, Confirmar. Ícone: menu, Informações, Reiniciar, Confirmar | 4, sempre com confirmação |
| 8 | Descobrir função nova | A função se apresenta: sugestão da busca vazia, menu do ícone ou dica única | 0 (aceitar a dica: 1) |
| 9 | Reorganizar a tela inicial | Menu do ícone > "Editar tela inicial" > arrastar > "Concluir" | 4 |
| 10 | Mudar um ajuste (tema escuro) | Menu do sistema > Tema; ou busca; ou Ajustes > Aparência > Escuro | 2 (3 no celular), 3 ou 4 |

## 7. Decisões onde os analistas discordaram

1. **Quantas camadas (3, 5 ou 6):** cinco. Cada uma é um lugar de navegação, o uso diário termina em C2, e o "Avançado" do inventário é a própria C4.
2. **Indicador quando tudo vai bem (invisível ou "✓"):** sempre presente e neutro, sem cor. A ausência se confundiria com "sem contato".
3. **Recentes no dock ou posição fixa:** fixa. Tela que muda sozinha não se aprende; os recentes ficam na busca vazia.
4. **Primeiro puxão da cortina (avisos + ajustes, ou só avisos):** só avisos. O puxão responde "o que houve?"; ajustes rápidos são outra pergunta.
5. **Botões no aviso (um ou nenhum):** nenhum. O aviso inteiro é o alvo, maior e sem escolha a fazer.
6. **Busca vazia (sugestões ou só recentes):** até 3 de cada. O dono pediu as duas e a sugestão é o canal de ensino.
7. **Resultados com ou sem categorias:** agrupados por tipo, a pedido do dono, com teto de 8 linhas.
8. **"Reiniciar" no menu do ícone ou só na ficha:** na ficha e na busca. Espiar não muda o lab.
9. **Ação em C2 (uma ou nenhuma):** uma, e só para criar ou acrescentar.
10. **Todos os apps com pasta "Sistema" ou grade plana:** era plana e alfabética. Mudou a pedido do dono em 2026-12-17: abre por função, e A a Z fica a um toque.
11. **Dicas (nenhuma no primeiro dia, ou uma por gesto):** uma linha na primeira execução, depois no máximo uma por sessão. O gesto de busca do celular é invisível e precisa ser dito uma vez.
12. **Ícones soltos na página 1 ou grupos:** grupos, pelo pedido mais recente do dono.
13. **Widgets como opção ou fora:** fora da v2, até o dono pedir.
14. **Lista de C2 com 7 ou 8 linhas:** 8, o mesmo teto do grupo aberto e das categorias de Ajustes.
