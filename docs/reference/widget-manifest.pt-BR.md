> **Esta página está desatualizada.** O rascunho virou o contrato real no
> paapeOS 0.10: veja [App manifest and app protocol](app-manifest.md) (em
> inglês) e o [ADR 13](../adr/0013-app-manifest.md). O esquema JSON agora é
> [`schema/app-manifest.schema.json`](../../schema/app-manifest.schema.json).

# Manifesto de widget e protocolo de app (rascunho)

> Tradução da referência em inglês, [widget-manifest.md](widget-manifest.md).
> Em caso de diferença, vale a versão em inglês.

> **Estado: rascunho. Alvo: paapeOS 0.10. Não implementado.**
>
> O paapeOS 0.9 não lê manifestos, não instala apps e não fala este
> protocolo. Tudo nesta página pode mudar antes da 0.10. Para construir um
> widget hoje, siga
> [Como construir um widget nativo](../how-to/build-a-native-widget.pt-BR.md).
>
> O que **não** é rascunho nesta página: o JSON de `Screen`, `Block` e `Cell`
> nos exemplos do protocolo. Esses são os tipos da 0.9, documentados na
> [referência de blocos](blocks.md).

Esta página especifica duas coisas:

1. **O manifesto**: um arquivo TOML, `paapeos-app.toml`, que descreve um app
   (um widget): quem ele é, onde aparece, o que pode fazer.
2. **O protocolo de app do paapeOS** (`paapeos-app/1`): as rotas HTTP que um
   app serve quando roda como programa próprio.

A forma legível por máquina do manifesto é o JSON Schema
[`schema/app-manifest.schema.json`](../../schema/app-manifest.schema.json)
(JSON Schema 2020-12). Três manifestos completos estão em
[`examples/widgets/`](../../examples/widgets/).

## Termos

| Termo | Significado |
|---|---|
| App | Uma integração, descrita por um manifesto. |
| Widget | Uma coisa que um app mostra: um card na visão geral, blocos numa seção ou uma tela. Um app tem zero ou mais. |
| Seção | Um grupo na navegação. As seções embutidas são os módulos da 0.9. |
| Núcleo (core) | O próprio paapeOS: o `paaped` e seus crates. |
| Dono | A pessoa que administra a instalação do paapeOS. |
| Entrada (entry) | Como o núcleo chega ao app: `native`, `http` ou `link`. |

## Um manifesto num relance

```toml
manifest_version = 1

[app]
id = "rss-reader"
version = "0.1.0"
name = "RSS reader"
names = { es = "Lector RSS", pt = "Leitor de RSS" }
summary = "Unread entries per feed of an RSS reader with the Miniflux API."
section = "media"
icon = "icon.svg"
levels = ["shortcut", "health", "overview", "screen"]
paapeos = ">=0.10.0"

[entry]
kind = "native"
adapter = "rss-reader"

[permissions]
provides = ["feeds"]
secrets = ["api_token"]

[health]
path = "/healthcheck"

[[widgets]]
id = "unread"
placement = "section"
title = "Feeds"
capability = "feeds"
blocks = ["table", "notice"]

[[widgets]]
id = "unread_total"
placement = "overview"
title = "Unread"
capability = "feeds"
blocks = ["cards"]
```

O nível `overview` precisa do widget `unread_total` e o nível `screen` precisa
do `unread` (veja [níveis](#níveis)). O arquivo completo, com as traduções, é
[`examples/widgets/rss-reader/paapeos-app.toml`](../../examples/widgets/rss-reader/paapeos-app.toml).

## Campos

O TOML exige as chaves de nível superior antes da primeira tabela, então
`manifest_version` vem primeiro. Toda tabela e chave abaixo é fechada: uma
chave desconhecida é erro.

### Nível superior

| Chave | Tipo | Obrigatória | Significado |
|---|---|---|---|
| `manifest_version` | inteiro | sim | O formato do manifesto. Só existe `1`. |
| `[app]` | tabela | sim | Identidade e posição. |
| `[entry]` | tabela | sim | Como o núcleo chega ao app. |
| `[permissions]` | tabela | não | O que o app pede. Ausente significa nada. |
| `[health]` | tabela | quando `levels` tem `health` | Como o núcleo confere se o app responde. |
| `[[widgets]]` | array de tabelas | não | O que o app mostra. No máximo 16. |
| `[[actions]]` | array de tabelas | não | O que uma pessoa pode pedir ao app. No máximo 32. |
| `[[events]]` | array de tabelas | não | O que o app informa. No máximo 32. |
| `[search]` | tabela | não | O que o app responde na busca. |

### `[app]`

| Chave | Tipo | Obrigatória | Regra |
|---|---|---|---|
| `id` | string | sim | `^[a-z][a-z0-9-]{1,31}$`. Único numa instalação. Nunca reutilizado para outro app. |
| `version` | string | sim | Semantic Versioning 2.0, como `1.2.0`. |
| `name` | string | sim | Em inglês, de 1 a 120 caracteres. |
| `names` | tabela | não | Outros idiomas: `{ es = "...", pt = "..." }`. As chaves são `xx` ou `xx-YY`. |
| `summary` | string | não | Uma frase, em inglês, no máximo 200 caracteres. |
| `summaries` | tabela | não | `summary` em outros idiomas. |
| `section` | string | sim | Uma seção embutida (`apps`, `media`, `code`, `agents`, `infra`, `storage`, `network`, `monitoring`, `ml`, `vault`) ou um id novo com a mesma regra de `id`. Nunca `overview`, `services`, `settings`, `admin`, `api`, `assets`, `login` ou `logout`. |
| `icon` | string | sim | Um caminho relativo para um arquivo `.svg`, sem `..` e sem começar com `/`. Veja [as regras do ícone](#ícone). |
| `levels` | array | sim | O que o app oferece; veja [níveis](#níveis). |
| `paapeos` | string | não | As versões do núcleo com que ele funciona, como requisito do Cargo: `">=0.10.0, <0.11"`. |
| `homepage` | string | não | URL `http` ou `https`. |
| `license` | string | não | Uma expressão SPDX. |
| `authors` | array | não | Nomes, no máximo 16. |

O nome e o resumo que uma pessoa lê seguem o idioma dela: `names.<lang>`
quando existe, `name` caso contrário. É o mesmo recurso de reserva que as
traduções do núcleo usam.

### `[entry]`

Exatamente uma de três formas:

| `kind` | Outras chaves | Significado |
|---|---|---|
| `"native"` | `adapter` (obrigatória) | Um adaptador compilado no paapeOS, listado em `ADAPTERS` em `crates/paapeos-providers/src/registry.rs`. |
| `"http"` | `protocol = "paapeos-app/1"` (obrigatória) | Um programa que serve [o protocolo de app](#o-protocolo-de-app-do-paapeos-paapeos-app1). O dono informa o endereço dele ao instalá-lo, nunca o manifesto. |
| `"link"` | `url` (obrigatória, `http` ou `https`) | Um bloco que abre um endereço. Nada mais. |

```toml
[entry]
kind = "http"
protocol = "paapeos-app/1"
```

### Níveis

| Nível | O que oferece | Precisa de |
|---|---|---|
| `shortcut` | Um bloco com o ícone e o nome na seção. | Nada. |
| `health` | No ar ou fora do ar no bloco e no mapa de Serviços, com uma sparkline. | `[health]`. |
| `overview` | Um bloco de cards na visão geral. | Um widget com `placement = "overview"`. |
| `screen` | Blocos na tela da seção, ou uma tela própria. | Um widget com `placement = "section"` ou `"screen"`. |
| `actions` | Botões que mudam algo, confirmados e auditados. | `[[actions]]`. |
| `notifications` | Eventos que uma pessoa pode assinar. | `[[events]]`. |
| `search` | Resultados na busca global. | `[search]`. |

Uma entrada `link` oferece só `shortcut` e `health`.

### `[permissions]`

| Chave | Tipo | Padrão | Significado |
|---|---|---|---|
| `provides` | array de capacidades | `[]` | Capacidades que o app preenche. Para uma entrada `native`, exatamente as capacidades que o adaptador declara. |
| `reads` | array de capacidades | `[]` | Capacidades do núcleo que um app `http` pode ler de volta por `/api/v1/`, com um token restrito a elas. |
| `secrets` | array de ids | `[]` | Segredos que o dono fornece na instalação, cada um como caminho de arquivo. No máximo 8. |
| `notify` | booleano | `false` | Se os eventos podem virar notificações. |

Uma capacidade é um slug como `paapeos_core::service::Capability::slug` o
escreve: `machines`, `alerts`, `checks`, `cluster`, `volumes`, `models`,
`vault`, `code`, `media`, `downloads`, `wanted`, `requests` e qualquer
capacidade que uma versão posterior acrescente. O núcleo recusa um slug que
não conhece.

A concessão é explícita. Na instalação, o núcleo mostra ao dono todas as
permissões e não instala nada que o dono não tenha aceitado. Uma atualização
que pede mais permissões espera de novo pelo dono.

### `[health]`

| Chave | Tipo | Padrão | Regra |
|---|---|---|---|
| `path` | string | o próprio endereço | Começa com `/`. |
| `expect_status` | array de inteiros | qualquer `2xx` | Cada um de 100 a 599. |
| `interval_seconds` | inteiro | 60 | De 15 a 3600. |
| `timeout_seconds` | inteiro | 5 | De 1 a 30. |

O resultado alimenta o mesmo histórico de saúde (porta `HealthHistory`) e a
mesma sparkline que uma entrada `[[services]]` alimenta na 0.9.

### `[[widgets]]`

| Chave | Tipo | Obrigatória | Regra |
|---|---|---|---|
| `id` | string | sim | `^[a-z][a-z0-9_]{0,31}$`, único no manifesto. |
| `placement` | string | sim | `overview`, `section` ou `screen`. |
| `title` | string | sim | Em inglês. |
| `titles` | tabela | não | Outros idiomas. |
| `blocks` | array | sim | Todo `type` de bloco que o widget pode devolver: `hero`, `table`, `cards`, `notice`. O núcleo descarta qualquer outro. |
| `capability` | string | só `native` | A capacidade cujos dados o núcleo transforma em blocos. |
| `screen` | string | só `http` | O id em `GET /paapeos/v1/screens/{id}`. |
| `refresh_seconds` | inteiro | não | Por quanto tempo o núcleo reaproveita uma resposta. De 10 a 86400, padrão 30. |

| Posição | Onde aparece | Limite de blocos |
|---|---|---|
| `overview` | Na visão geral, depois de "precisa de atenção". | Um bloco, `cards` ou `notice`. |
| `section` | Na tela da seção, depois dos blocos embutidos. | Qualquer bloco declarado. |
| `screen` | Numa tela própria, listada sob a seção. | Qualquer bloco declarado. |

### `[[actions]]`

| Chave | Tipo | Obrigatória | Regra |
|---|---|---|---|
| `id` | string | sim | Id local. A rota é `POST /paapeos/v1/actions/{id}`. |
| `label` | string | sim | O texto do botão, em inglês. |
| `labels` | tabela | não | Outros idiomas. |
| `role` | string | sim | `"operator"`. Nenhum outro papel pode agir (como `Role::may_act` na 0.9). |
| `confirm` | string | sim | A pergunta que a pessoa responde antes. Aceita marcadores `{param}`. |
| `confirms` | tabela | não | `confirm` em outros idiomas. |
| `audit` | tabela | sim | `verb` (obrigatória): um verbo com pontos, como `bill.mark_paid`. `target` (opcional): sobre o que a ação age, com marcadores `{param}`. |
| `danger` | booleano | não | Desenhado como botão destrutivo. Padrão `false`. |
| `params` | array de tabelas | não | No máximo 8. Veja abaixo. |

O núcleo registra toda ação como um `AuditEvent` (tipo da 0.9) com
`action = "app.<app id>.<verb>"`, `actor` com o nome da pessoa ou do token e
`target` preenchido a partir de `audit.target`.

`[[actions.params]]`:

| Chave | Tipo | Obrigatória | Regra |
|---|---|---|---|
| `name` | string | sim | Id local. |
| `type` | string | sim | `string`, `integer`, `boolean` ou `choice`. |
| `label`, `labels` | string, tabela | não | O que o formulário mostra. |
| `required` | booleano | não | Padrão `true`. |
| `max_length` | inteiro | não | Para `string`. De 1 a 1024, padrão 256. |
| `minimum`, `maximum` | inteiro | não | Para `integer`. |
| `choices` | array de ids | para `choice` | Os valores permitidos. |
| `audited` | booleano | não | Se o valor entra no log de auditoria. Padrão `true`. Use `false` para um valor que não pode ser guardado. |

### `[[events]]`

| Chave | Tipo | Obrigatória | Regra |
|---|---|---|---|
| `id` | string | sim | Id local. |
| `title`, `titles` | string, tabela | sim, não | O que é o evento. |
| `severity` | string | sim | `info` (mostrado como `up`), `warning` (`degraded`) ou `critical` (`down`). |
| `notify` | string | não | `off` (padrão): só registrado. `opt_in`: uma pessoa pode assinar. `opt_in` exige `permissions.notify = true`. |
| `attention` | booleano | não | Um evento não resolvido aparece em "precisa de atenção" na visão geral. Padrão `false`. |

Não existe `notify = "on"`: ninguém recebe uma notificação que não pediu.

### `[search]`

| Chave | Tipo | Obrigatória | Regra |
|---|---|---|---|
| `kinds` | array de ids | sim | Os tipos de resultado, como `bill`. |
| `min_query` | inteiro | não | A menor busca enviada ao app. De 1 a 16, padrão 2. |
| `max_results` | inteiro | não | De 1 a 50, padrão 10. |

## Versionamento

- `manifest_version` é o formato, não o app. Ele só muda quando um manifesto
  que era válido deixa de significar a mesma coisa.
- Dentro de um mesmo `manifest_version`, uma versão do paapeOS pode
  acrescentar chaves opcionais. Nunca acrescenta uma chave obrigatória, nunca
  muda um padrão e nunca remove uma chave.
- Um núcleo recusa um `manifest_version` que não conhece, citando o arquivo e
  as versões que lê.
- `app.version` é a versão do próprio app. Uma atualização só instala uma
  versão maior que a instalada, pela ordem do Semantic Versioning.
- `app.paapeos` permite a um app recusar um núcleo para o qual não foi feito.
  O núcleo confere isso na instalação e a cada início.
- O protocolo tem versão própria, em `entry.protocol` (`paapeos-app/1`) e no
  prefixo das rotas (`/paapeos/v1/`).

## Regras de validação

O JSON Schema garante a forma. O núcleo também confere, na instalação e a
cada início:

1. `app.id` não é usado por outro app instalado, e `app.section` não colide
   com uma rota reservada.
2. Uma entrada `native` cita um adaptador que este build traz, e
   `permissions.provides` é igual às `capabilities` desse adaptador.
3. Toda capacidade em `provides` e `reads` existe neste build.
4. Toda entrada de `secrets` tem um arquivo configurado pelo dono, e o
   arquivo pode ser lido. O conteúdo nunca vai para o log.
5. O ícone passa pelas [regras do ícone](#ícone).
6. Todo nível tem o que precisa (a tabela em [níveis](#níveis)).
7. Ids de widgets, ações e eventos são únicos dentro do manifesto.
8. Os marcadores `{param}` em `confirm` e `audit.target` citam params
   declarados.
9. Todo texto é UTF-8 válido, sem caracteres de controle.

Um manifesto que falha numa regra não é instalado, e o erro cita o arquivo, a
chave e a regra. Como com `[[services]]` na 0.9, o paapeOS nunca sobe
funcionando pela metade.

### Ícone

- Um arquivo SVG de no máximo 32 KiB, com `viewBox`.
- Sem `<script>`, `<foreignObject>`, `<iframe>`, `<image>`, `<use>` que
  aponte para fora do arquivo, atributos `on*`, `style` com `url(...)` ou
  qualquer `href` que não seja um `#fragment`.
- O núcleo limpa o ícone, guarda-o e o serve da sua própria origem. Ele nunca
  aponta para o app para buscar um ícone.
- Desenhe com `currentColor`, para que o ícone acompanhe os temas claro e
  escuro.

## Segurança: o que o paapeOS nunca permite

Estas regras valem para todo tipo de entrada. Elas ampliam o modelo de
segurança da 0.9 (somente leitura por padrão, tokens em arquivos, toda ação
auditada).

| Nunca | Por quê |
|---|---|
| Um app enviar HTML, CSS ou script a um front end. | Um app devolve blocos. Cada front end os desenha com o próprio código e escapa toda string. |
| Um link num bloco que não seja `http` ou `https`. | O núcleo transforma qualquer outra célula `link`, `url` de card ou `action.url` em texto simples. |
| Uma ação sem confirmação, verificação de papel e registro de auditoria. | O núcleo confere o papel, grava `requested` no log de auditoria, chama o app e então grava o resultado. Uma ação que não pode ser auditada não é executada, como na 0.9. |
| Um app agir como uma pessoa. | O núcleo chama o app; o app nunca recebe a sessão nem o token da pessoa. Recebe o nome e o papel de quem agiu, só para os próprios registros. |
| Um app ler segredos. | Segredos são arquivos que o núcleo lê. O app recebe só os próprios `secrets`, e a capacidade do cofre nunca carrega segredos. |
| Um app chamar outro app ou as rotas de escrita do núcleo. | O token de um app, quando `reads` não está vazio, é restrito a `GET` nessas capacidades. |
| Um widget esconder uma falha. | Um widget que falha ou estoura o tempo aparece como aviso `failed` com o motivo, como faz um `Section::Failed` na 0.9. |
| Uma notificação que ninguém pediu. | Só `opt_in`, por pessoa. |
| Expor qualquer coisa para a internet. | Instalar um app não abre porta e não cria rota fora de `/apps/<id>/` no núcleo. |
| Um comando para outro app, ou um comando do núcleo. | Um app só pode pôr as próprias ações declaradas em células `command`. O núcleo descarta `restart_workload` e as ações de qualquer outro app das telas de um app. |
| Respostas sem limite. | Cada resposta é cortada em 256 KiB, 200 linhas por tabela, 64 cards por bloco e 2 KiB por string. Cada chamada tem o limite de tempo de `[http]`. Redirecionamentos só são seguidos para o mesmo host e nunca de `https` para `http`, como faz o cliente HTTP da 0.9. |

## O protocolo de app do paapeOS (`paapeos-app/1`)

O protocolo é o que uma entrada `http` serve. Toda rota é relativa ao
endereço que o dono informou ao instalar o app, como `http://10.0.0.40:8080`.

### Requisições que o núcleo envia

Toda requisição leva:

| Cabeçalho | Valor |
|---|---|
| `Authorization` | `Bearer <secret>`, o conteúdo do primeiro arquivo de segredo do app. O app precisa recusar qualquer requisição sem ele. |
| `Accept-Language` | `en`, `es` ou `pt`: o idioma de quem lê. |
| `X-Paapeos-Version` | A versão do núcleo, como `0.10.0`. |
| `X-Paapeos-Request` | Um id único da requisição, para os logs. |

Requisições feitas em nome de uma pessoa levam também `X-Paapeos-Actor` (o
nome que o log de auditoria registra) e `X-Paapeos-Role` (`viewer` ou
`operator`). O app os usa para os próprios registros. Não pode usá-los para
decidir o que é permitido; o núcleo já decidiu.

### Rotas

| Método e caminho | Nível | Resposta |
|---|---|---|
| `GET /.well-known/paapeos/manifest` | sempre | O manifesto em JSON. |
| `GET <health.path>` | `health` | Qualquer status de `expect_status`. |
| `GET /paapeos/v1/screens/{id}` | `overview`, `screen` | Um `Screen`. |
| `POST /paapeos/v1/actions/{id}` | `actions` | O resultado da ação. |
| `GET /paapeos/v1/events?after={cursor}` | `notifications` | Os eventos desde o cursor. |
| `GET /paapeos/v1/search?q={query}&limit={n}` | `search` | Resultados. |

Um app responde `404` para um id que não declarou, `401` sem um token válido
e `application/json` em toda resposta JSON. O núcleo trata qualquer outro
status como falha só daquele widget.

### `GET /.well-known/paapeos/manifest`

O arquivo do manifesto, lido do TOML e servido como JSON: as mesmas chaves, o
mesmo schema, nada omitido. Para
[`examples/widgets/personal-finance/paapeos-app.toml`](../../examples/widgets/personal-finance/paapeos-app.toml)
a resposta é:

```json
{
  "manifest_version": 1,
  "app": {
    "id": "personal-finance",
    "version": "1.2.0",
    "name": "Personal finance",
    "names": {"es": "Finanzas personales", "pt": "Finanças pessoais"},
    "summary": "Bills due, account balances and the month's budget.",
    "summaries": {
      "es": "Facturas por pagar, saldos y el presupuesto del mes.",
      "pt": "Contas a pagar, saldos e o orçamento do mês."
    },
    "section": "finance",
    "icon": "static/icon.svg",
    "levels": ["shortcut", "health", "overview", "screen", "actions", "notifications", "search"],
    "paapeos": ">=0.10.0, <0.11",
    "homepage": "https://finance.example.com",
    "license": "MIT"
  },
  "entry": {"kind": "http", "protocol": "paapeos-app/1"},
  "permissions": {
    "provides": [],
    "reads": [],
    "secrets": ["app_token"],
    "notify": true
  },
  "health": {
    "path": "/paapeos/v1/health",
    "expect_status": [200],
    "interval_seconds": 60,
    "timeout_seconds": 3
  },
  "widgets": [
    {
      "id": "bills",
      "placement": "screen",
      "title": "Bills",
      "titles": {"es": "Facturas", "pt": "Contas"},
      "screen": "bills",
      "blocks": ["hero", "table", "notice"],
      "refresh_seconds": 60
    },
    {
      "id": "budget",
      "placement": "section",
      "title": "Budget",
      "titles": {"es": "Presupuesto", "pt": "Orçamento"},
      "screen": "budget",
      "blocks": ["cards", "notice"],
      "refresh_seconds": 300
    },
    {
      "id": "due_soon",
      "placement": "overview",
      "title": "Bills due soon",
      "titles": {"es": "Facturas por vencer", "pt": "Contas a vencer"},
      "screen": "due_soon",
      "blocks": ["cards"],
      "refresh_seconds": 300
    }
  ],
  "actions": [
    {
      "id": "mark_paid",
      "label": "Mark as paid",
      "labels": {"es": "Marcar como pagada", "pt": "Marcar como paga"},
      "role": "operator",
      "confirm": "Mark {bill} as paid?",
      "confirms": {
        "es": "¿Marcar {bill} como pagada?",
        "pt": "Marcar {bill} como paga?"
      },
      "audit": {"verb": "bill.mark_paid", "target": "bill {bill}"},
      "params": [
        {
          "name": "bill",
          "type": "string",
          "label": "Bill",
          "max_length": 64
        }
      ]
    }
  ],
  "events": [
    {
      "id": "bill_due",
      "title": "A bill is due in three days",
      "titles": {
        "es": "Una factura vence en tres días",
        "pt": "Uma conta vence em três dias"
      },
      "severity": "warning",
      "notify": "opt_in",
      "attention": true
    },
    {
      "id": "budget_exceeded",
      "title": "A budget category is over its limit",
      "titles": {
        "es": "Una categoría superó su límite",
        "pt": "Uma categoria passou do limite"
      },
      "severity": "info",
      "notify": "opt_in"
    }
  ],
  "search": {"kinds": ["bill", "account"], "min_query": 2, "max_results": 10}
}
```

O núcleo lê isso na instalação e a cada atualização. Se o manifesto servido e
o instalado forem diferentes, o núcleo fica com o instalado e mostra uma
atualização ao dono.

### `GET /paapeos/v1/screens/{id}`

Devolve um `ui::Screen`, o tipo da 0.9, exatamente como
`GET /api/v1/ui/{module}` o serve. Todo texto já vem no idioma de
`Accept-Language`.

```http
GET /paapeos/v1/screens/bills HTTP/1.1
Host: 10.0.0.40:8080
Authorization: Bearer <secret>
Accept-Language: en
X-Paapeos-Version: 0.10.0
X-Paapeos-Role: viewer
```

```json
{
  "module": "apps",
  "title": "Bills",
  "blocks": [
    {
      "type": "hero",
      "eyebrow": "December 2026",
      "headline": "Two bills are due this week",
      "health": "degraded",
      "facts": [
        { "value": "2", "label": "due this week" },
        { "value": "5", "label": "paid this month" }
      ]
    },
    {
      "type": "table",
      "title": "Due",
      "note": "Sorted by due date",
      "columns": [
        { "label": "Bill", "numeric": false },
        { "label": "Due", "numeric": false },
        { "label": "Amount", "numeric": true },
        { "label": "State", "numeric": false },
        { "label": "Last 12 months", "numeric": false }
      ],
      "rows": [
        [
          { "type": "link", "text": "Electricity", "url": "https://finance.example.com/bills/electricity" },
          { "type": "text", "text": "2026-12-18" },
          { "type": "text", "text": "84.20" },
          { "type": "status", "health": "degraded", "label": "Due in 3 days" },
          { "type": "trend", "points": [0.6, 0.55, 0.5, 0.48, 0.5, 0.62, 0.8, 0.9, 0.75, 0.6, 0.58, 0.7], "label": "Between 60 and 95 a month" }
        ],
        [
          { "type": "link", "text": "Internet", "url": "https://finance.example.com/bills/internet" },
          { "type": "text", "text": "2026-12-20" },
          { "type": "text", "text": "45.00" },
          { "type": "status", "health": "up", "label": "Scheduled" },
          { "type": "empty" }
        ]
      ]
    },
    {
      "type": "notice",
      "title": "Overdue",
      "tone": "good",
      "text": "Nothing is overdue.",
      "detail": null,
      "code": null
    }
  ]
}
```

Regras para a tela:

- `module`: na 0.9 o campo é uma lista fechada. O app envia o módulo embutido
  da sua seção, ou `"apps"` para uma seção nova. O núcleo sobrescreve o valor
  antes de servir a tela, então ele nunca é confiável.
- Só os tipos de bloco que o widget declara são mantidos.
- Células `command` só podem levar as ações do próprio app (abaixo).
- Os limites em [segurança](#segurança-o-que-o-paapeos-nunca-permite) valem.

Um widget `overview` devolve um `Screen` com um bloco, `cards` ou `notice`:

```json
{
  "module": "apps",
  "title": "Bills due soon",
  "blocks": [
    {
      "type": "cards",
      "title": "Bills due soon",
      "style": "alert",
      "cards": [
        {
          "title": "Electricity",
          "eyebrow": "Bill",
          "subtitle": "Due 2026-12-18 · 84.20",
          "lines": [],
          "status": { "health": "degraded", "label": "Due in 3 days" },
          "meters": [],
          "footer": null,
          "url": "https://finance.example.com/bills/electricity",
          "module": null,
          "action": null
        }
      ]
    }
  ]
}
```

### Botões de ação numa tela

**Não existe na 0.9.** A 0.9 tem um único `Command`, `restart_workload`. O
rascunho acrescenta uma segunda variante, `app_action`:

```json
{
  "type": "command",
  "label": "Mark as paid",
  "command": {
    "action": "app_action",
    "app": "personal-finance",
    "id": "mark_paid",
    "params": { "bill": "electricity-2026-12" }
  }
}
```

O núcleo só mantém uma célula dessas quando `app` é o app que serviu a tela,
`id` é uma ação declarada, todo param bate com a sua declaração e o papel de
quem lê permite executá-la. Caso contrário, o núcleo troca a célula por
`{"type": "empty"}`.

Um cliente compilado a partir da 0.9 que lê telas de um núcleo 0.10 nunca pode
receber `app_action`. `#[non_exhaustive]` em `Command` só afeta `match` no
código Rust; não faz nada pelo JSON. A linha de comando e a TUI da 0.9 leem as
telas por `paapeos-client`, que as desserializa nos tipos de `paapeos-core`, e
esses enums não têm reserva `#[serde(other)]`. Uma `action` desconhecida é um
erro do `serde` (`unknown variant`), e a tela inteira deixa de carregar, não só
a célula. O front end web da 0.9 não é afetado só porque desenha um `Screen`
montado no próprio processo e nunca lê este JSON. Como a 0.10 evita isso é a
[questão em aberto 6](#questões-em-aberto).

### `POST /paapeos/v1/actions/{id}`

O núcleo só envia isto depois de conferir o papel, pedir a confirmação da
pessoa e gravar `requested` no log de auditoria.

```http
POST /paapeos/v1/actions/mark_paid HTTP/1.1
Host: 10.0.0.40:8080
Authorization: Bearer <secret>
Content-Type: application/json
Accept-Language: en
X-Paapeos-Actor: phone
X-Paapeos-Role: operator
X-Paapeos-Request: 01JF8Q4Z6Y7W3V2T1S0R9P8N7M
```

```json
{
  "request_id": "01JF8Q4Z6Y7W3V2T1S0R9P8N7M",
  "params": { "bill": "electricity-2026-12" }
}
```

O app responde `200` com o resultado, no idioma de quem lê:

```json
{ "outcome": "succeeded", "message": "Electricity marked as paid." }
```

```json
{ "outcome": "failed", "message": "That bill is already paid." }
```

| `outcome` | Registro de auditoria | Mostrado à pessoa |
|---|---|---|
| `succeeded` | `AuditOutcome::Succeeded` | `message` |
| `failed` | `AuditOutcome::Failed(message)` | `message` |
| sem resposta, tempo estourado, outro status | `AuditOutcome::Failed` com o erro de transporte | Um aviso de falha |

`request_id` é o mesmo numa nova tentativa. O app precisa executar cada id de
requisição no máximo uma vez.

O registro de auditoria que o núcleo grava para esta chamada, como o
`AuditEvent` da 0.9 o serializa:

```json
{
  "at": "2026-12-15T18:42:07Z",
  "actor": "phone",
  "action": "app.personal-finance.bill.mark_paid",
  "target": "bill electricity-2026-12",
  "outcome": { "result": "succeeded" }
}
```

### `GET /paapeos/v1/events?after={cursor}`

O núcleo pergunta; o app nunca chama o núcleo. `after` vem vazio na primeira
chamada.

```json
{
  "events": [
    {
      "id": "bill_due",
      "key": "electricity-2026-12",
      "at": "2026-12-15T09:00:00Z",
      "text": "Electricity is due on 2026-12-18.",
      "url": "https://finance.example.com/bills/electricity",
      "resolved": false
    }
  ],
  "next": "c-000183"
}
```

| Campo | Significado |
|---|---|
| `id` | Um id de evento declarado. Ids desconhecidos são descartados. |
| `key` | Sobre o que é o evento. Um evento posterior com o mesmo `id`, a mesma `key` e `resolved: true` o tira de "precisa de atenção". |
| `at` | RFC 3339, UTC. |
| `text` | Uma frase no idioma de quem lê. |
| `url` | Opcional, `http` ou `https`. |
| `resolved` | Se a condição acabou. |
| `next` | O cursor para a próxima chamada. |

O núcleo pergunta no máximo uma vez por minuto e guarda no máximo 100 eventos
por chamada.

### `GET /paapeos/v1/search?q={query}&limit={n}`

```json
{
  "results": [
    {
      "kind": "bill",
      "title": "Electricity",
      "subtitle": "Due 2026-12-18 · 84.20",
      "url": "https://finance.example.com/bills/electricity"
    },
    {
      "kind": "account",
      "title": "Checking",
      "subtitle": "Balance 1,204.50",
      "screen": "bills"
    }
  ]
}
```

Cada resultado tem `kind` (declarado em `[search]`), `title` e ou `url`
(`http` ou `https`) ou `screen` (um dos ids de tela do app).

## Instalar um app

**Rascunho.** O formato de configuração dos apps instalados é uma questão em
aberto. Uma candidata, uma tabela nova que não reaproveita a lista `[[apps]]`
de atalhos da 0.9:

```toml
[[installed_apps]]
manifest = "/etc/paapeos/apps/personal-finance/paapeos-app.toml"
url = "http://10.0.0.40:8080"
secrets = { app_token = "/run/secrets/finance-app-token" }
granted = ["notify"]
```

Instalar, atualizar e remover ficam registrados no log de auditoria como
`app.install`, `app.update` e `app.remove`.

## Questões em aberto

1. `Screen.module` é um enum fechado na 0.9. A 0.10 precisa de uma string
   aberta ou de um campo `section` ao lado dele.
2. Se um app `http` também pode *fornecer* uma capacidade do núcleo (por
   exemplo `checks`) por uma rota tipada, para que os dados dele apareçam nas
   telas embutidas.
3. Entrega de eventos por push, para apps que não conseguem manter um cursor.
4. Como apps nativos declaram ações, eventos e busca: traits novos em
   `paapeos-core::ports`, ou um único trait `App`.
5. Assinatura de manifestos e ícones para apps instalados a partir de uma URL.
6. Variantes desconhecidas no JSON das telas. Um cliente 0.9 que lê telas por
   `paapeos-client` (a CLI e a TUI) recusa a tela inteira quando uma tag de
   `Block`, `Cell`, `Command`, `CardStyle` ou `Tone` é desconhecida, como
   `"action": "app_action"`. Candidatas: o núcleo envia células `app_action`
   (e qualquer variante nova depois dela) só para clientes que anunciam
   suporte, por exemplo por um cabeçalho da requisição ou por uma versão no
   caminho da API, e as troca por `{"type": "empty"}` para os outros; ou a
   0.10 acrescenta a cada enum uma variante unitária de reserva com
   `#[serde(other)]`, o que só ajuda clientes compilados a partir da 0.10.

## Veja também

- [Widgets and apps](../explanation/widgets-and-apps.md): as camadas e os
  níveis, hoje e na 0.10.
- [Blocks reference](blocks.md): todo tipo de que uma tela é feita.
- [Como construir um widget nativo](../how-to/build-a-native-widget.pt-BR.md):
  o que funciona hoje.
- [ADR 4](../adr/0004-actions-with-tokens-and-audit.md): ações, tokens e
  auditoria.
