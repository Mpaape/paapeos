# Como construir um widget nativo

> Tradução do guia em inglês, [build-a-native-widget.md](build-a-native-widget.md).
> Em caso de diferença, vale a versão em inglês.

Este guia constrói um widget para o paapeOS **0.9**, o único tipo que funciona
hoje: um adaptador nativo em Rust. No fim, o widget aparece na página web, em
`paapeos media`, na TUI, na API JSON, na ferramenta MCP e no contexto para
agentes.

O exemplo é o `rss-reader`: um adaptador para qualquer leitor de RSS com a
[API do Miniflux](https://miniflux.app/docs/api.html). Ele lê quantos itens de
cada feed não foram lidos e os mostra na tela de Mídia.

O que é um widget, e o que a 0.10 vai acrescentar, está em
[Widgets and apps](../explanation/widgets-and-apps.md).

## Antes de começar

- Você consegue compilar o workspace: `cargo test --workspace` passa.
- Você leu [Your first adapter](../tutorials/first-adapter.md). Ele cobre o
  caso simples, em que já existe uma porta.
- Você tem um token da API do Miniflux (Settings, API Keys) para testar à mão.
  Os testes não precisam de rede.

## Decida: porta existente ou capacidade nova

Abra `crates/paapeos-core/src/ports.rs` e procure uma porta que sirva para os
seus dados.

| Seus dados são | Porta | Muda o núcleo? |
|---|---|---|
| Máquinas, sistemas de arquivos, pools, discos | `MachineProvider` | Não |
| Alertas disparados | `AlertProvider` | Não |
| Verificações de saúde | `CheckProvider` | Não |
| Nós do cluster, workloads, apps expostos | `ClusterProvider` | Não |
| Volumes replicados | `VolumeProvider` | Não |
| Modelos | `ModelProvider` | Não |
| Estado do cofre | `VaultProvider` | Não |
| Repositórios | `CodeProvider` | Não |
| Bibliotecas e reprodução | `MediaProvider` | Não |
| Downloads | `DownloadProvider` | Não |
| Mídia faltando | `WantedProvider` | Não |
| Pedidos de mídia | `RequestProvider` | Não |
| Qualquer outra coisa | nenhuma | **Sim: uma capacidade nova** |

Itens de feed não lidos não cabem em nenhuma delas. Então este widget precisa
de uma **capacidade** (capability) nova, e isso mexe no núcleo. A tabela lista
todos os arquivos:

| # | Arquivo | Mudança |
|---|---|---|
| 1 | `crates/paapeos-core/src/model.rs` | Tipos de domínio `Feed` e `Feeds`. |
| 2 | `crates/paapeos-core/src/service.rs` | `Capability::Feeds`, seu slug, seu módulo. |
| 3 | `crates/paapeos-core/src/ports.rs` | Porta `FeedProvider`; `Providers.feeds`. |
| 4 | `crates/paapeos-providers/src/rss_reader.rs` | **Novo.** O adaptador e seus parsers. |
| 5 | `crates/paapeos-providers/tests/fixtures/rss-reader/*.json` | **Novo.** Respostas reais da API. |
| 6 | `crates/paapeos-providers/src/lib.rs` | `pub mod rss_reader;` |
| 7 | `crates/paapeos-providers/src/registry.rs` | `Plug.feeds`, a entrada `Adapter`, a função de build, `plug_in`, um teste. |
| 8 | `crates/paapeos-app/src/lib.rs` | `Media.feeds`, carregado em `load_media`. |
| 9 | `crates/paapeos-app/src/screens.rs` | `feeds_block`, chamado de `media`; testes. |
| 10 | `crates/paapeos-web/src/context.rs` | Uma linha por leitor no contexto para agentes. |
| 11 | `crates/paapeos-web/src/mcp.rs`, `crates/paapeos-cli/src/args.rs` | As descrições da ferramenta e do comando `media`. |
| 12 | `locales/en.toml`, `es.toml`, `pt.toml` | Todo texto que uma pessoa lê. |
| 13 | `config.example.toml` | Um exemplo de `[[services]]` comentado. |
| 14 | `docs/reference/adapters.md`, `docs/reference/mcp.md`, `CHANGELOG.md` | A referência e o changelog. |

Nenhuma rota, página, renderizador, visão da TUI ou cliente muda. A tela de
Mídia é montada em blocos, então cada front end desenha a tabela nova sozinho.

Os feeds vão na tela de **Mídia** (Media). Um módulo próprio mudaria também
`Module` (um enum exaustivo), as rotas, as páginas, as ferramentas MCP, os
comandos da CLI e os ícones. Veja [Um módulo próprio](#um-módulo-próprio) no
fim.

Os arquivos novos deste guia são código que o `cargo test` compila e testa
na CI, então o guia não fica para trás do núcleo: o adaptador do passo 5 e
os fixtures do passo 6 estão em
[`examples/widgets/rss-reader`](../../examples/widgets/rss-reader), e os
tipos do passo 2 e a porta do passo 4 estão no seu
[`kernel`](../../examples/widgets/rss-reader/kernel/src/lib.rs), o núcleo
com esses acréscimos. Cada trecho marcado `<!-- compiled: ... -->` no fonte
desta página é conferido, palavra por palavra, com esses arquivos
(`examples/widgets/rss-reader/tests/how_to.rs`), e o adaptador é testado
contra um leitor que responde com os fixtures. As edições nas listas do
próprio núcleo (passos 3 e 7 a 12) só existem num build que traz a
capacidade nova: elas são um único patch sobre o branch `v0.9` (commit
`6a9a6be`),
[`examples/widgets/rss-reader/rss-reader.patch`](../../examples/widgets/rss-reader/rss-reader.patch),
que não é compilado. Com o patch aplicado nesse branch,
`cargo fmt --all -- --check`, `cargo clippy -D warnings` e
`cargo test --workspace` passam.

Os trechos mostram o código como o `rustfmt` o deixa, mas uma linha que você
acrescenta à mão dentro de uma lista que já existe (uma lista `use`, por
exemplo) pode não estar formatada. O passo 14 roda `cargo fmt --all` antes das
checagens.

## 1. Conheça a API do serviço

O Miniflux responde a duas chamadas, ambas com o cabeçalho
`X-Auth-Token: <token>`.

`GET /v1/feeds/counters`: itens lidos e não lidos, por id de feed.

```json
{
  "reads": { "1": 40, "2": 3, "3": 18 },
  "unreads": { "1": 3, "2": 12, "3": 0 }
}
```

`GET /v1/feeds`: todos os feeds, com título e categoria.

```json
[
  {
    "id": 2,
    "user_id": 1,
    "title": "Release notes",
    "site_url": "https://releases.example.com",
    "feed_url": "https://releases.example.com/atom.xml",
    "category": { "id": 2, "title": "Software", "user_id": 1 }
  }
]
```

Os contadores dão números por id; a lista de feeds dá nomes por id. O
adaptador junta os dois.

## 2. Acrescente os tipos de domínio

Em `crates/paapeos-core/src/model.rs`, depois de `Requests`:

<!-- compiled: examples/widgets/rss-reader/kernel/src/lib.rs -->
```rust
/// One feed of an RSS reader and how many of its entries are unread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feed {
    /// The feed's title, as the reader shows it.
    pub title: String,
    /// The category the feed is filed under, when it has one.
    pub category: Option<String>,
    /// The site the feed belongs to.
    pub site_url: Option<String>,
    /// Entries not read yet.
    pub unread: u64,
}

/// What an RSS reader has not read yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feeds {
    /// The feeds with unread entries, most unread first.
    pub items: Vec<Feed>,
    /// Unread entries in all feeds together.
    pub unread: u64,
}
```

Regras que o modelo segue: dados simples, `Serialize` e `Deserialize` (a API
os serve e o cliente os lê de volta), um comentário de documentação em todo
item público (o workspace nega `missing_docs`) e uma contagem de tudo
(`unread`) ao lado dos itens mostrados.

## 3. Acrescente a capacidade

Em `crates/paapeos-core/src/service.rs`, acrescente a variante, liste-a em
`ALL`, dê a ela um slug, ligue-a a um módulo e marque-a como lista de fontes:

```rust
    /// Requests for films and series waiting for approval.
    Requests,
    /// Unread entries of an RSS reader.
    Feeds,
}

impl Capability {
    /// Every capability, in the order the API lists them.
    pub const ALL: [Capability; 13] = [
        Capability::Machines,
        Capability::Alerts,
        Capability::Checks,
        Capability::Cluster,
        Capability::Volumes,
        Capability::Models,
        Capability::Vault,
        Capability::Code,
        Capability::Media,
        Capability::Downloads,
        Capability::Wanted,
        Capability::Requests,
        Capability::Feeds,
    ];
```

```rust
            Capability::Requests => "requests",
            Capability::Feeds => "feeds",
```

```rust
            Capability::Media
            | Capability::Downloads
            | Capability::Wanted
            | Capability::Requests
            | Capability::Feeds => &[Module::Media],
```

```rust
    pub fn many(self) -> bool {
        matches!(
            self,
            Capability::Models
                | Capability::Code
                | Capability::Media
                | Capability::Downloads
                | Capability::Wanted
                | Capability::Requests
                | Capability::Feeds
        )
    }
```

`many()` devolve `true` porque um homelab pode ter vários leitores. Uma
capacidade que descreve a instalação única (máquinas, alertas, o cofre)
devolve `false`, e o registro recusa um segundo provedor para ela.

## 4. Acrescente a porta

Em `crates/paapeos-core/src/ports.rs`, acrescente `Feeds` à lista
`use crate::model::{...}`, em ordem alfabética. Depois de `cargo fmt --all`, a
lista fica assim:

```rust
use crate::model::{
    Alert, App, AuditEvent, Check, ClusterNode, Disk, DnsOutcome, Downloads, Feeds, Filesystem,
    Health, HealthSample, IngressRoute, Jobs, Library, LoadBalancer, Machine, Model, Playback,
    Pool, Repository, Requests, VaultStatus, Volume, VolumeClaim, Wanted, Workload, WorkloadKind,
    WorkloadRef,
};
```

Depois acrescente o trait após `RequestProvider`:

<!-- compiled: examples/widgets/rss-reader/kernel/src/lib.rs -->
```rust
/// An RSS reader: how many entries of each feed are unread.
#[async_trait]
pub trait FeedProvider: Send + Sync {
    /// Human-readable name of the reader, shown as the heading.
    fn name(&self) -> String;

    /// The feeds with unread entries, most unread first, and the total.
    ///
    /// # Errors
    ///
    /// A [`ProviderError`] when the reader cannot be asked.
    async fn feeds(&self) -> ProviderResult<Feeds>;
}
```

E um campo no fim de `Providers`:

```rust
    /// Every request manager, in configuration order.
    pub requests: Vec<Arc<dyn RequestProvider>>,
    /// Every RSS reader, in configuration order.
    pub feeds: Vec<Arc<dyn FeedProvider>>,
}
```

Uma porta devolve `ProviderResult<T>`, nunca um valor padrão. O caso de uso
transforma o erro numa seção com falha, e a tela diz o que deu errado.

## 5. Escreva o adaptador

Crie `crates/paapeos-providers/src/rss_reader.rs`:

<!-- compiled: examples/widgets/rss-reader/src/rss_reader.rs -->
```rust
//! Unread entries of an RSS reader that speaks the Miniflux API v1, with an
//! API token sent as `X-Auth-Token`.
//!
//! Two calls per refresh: `GET /v1/feeds/counters` for the unread count of
//! each feed id, and `GET /v1/feeds` for the title and category of each id.

use crate::http::{base, json, secret, text};
use async_trait::async_trait;
use paapeos_core::model::{Feed, Feeds};
use paapeos_core::ports::{FeedProvider, ProviderError, ProviderResult};
use reqwest::Client;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// Most feeds listed on the screen; the total still counts every feed.
const SHOWN: usize = 20;

/// An RSS reader with the Miniflux API.
pub struct RssReader {
    client: Client,
    url: String,
    name: String,
    token_file: PathBuf,
}

impl RssReader {
    /// A reader at `url`, asked with the API token in `token_file`.
    pub fn new(client: Client, url: &str, name: Option<&str>, token_file: PathBuf) -> RssReader {
        RssReader {
            client,
            url: base(url),
            name: name.unwrap_or("Feeds").to_string(),
            token_file,
        }
    }

    async fn get(&self, token: &str, path: &str) -> ProviderResult<Value> {
        let request = self
            .client
            .get(format!("{}{path}", self.url))
            .header("X-Auth-Token", token);
        json(request, "rss-reader").await
    }
}

#[async_trait]
impl FeedProvider for RssReader {
    fn name(&self) -> String {
        self.name.clone()
    }

    async fn feeds(&self) -> ProviderResult<Feeds> {
        // Read on every call, so a rotated token is picked up.
        let token = secret(&self.token_file, "API token").await?;
        let (counters, feeds) = futures::try_join!(
            self.get(&token, "/v1/feeds/counters"),
            self.get(&token, "/v1/feeds"),
        )?;
        let unread = parse_unread(&counters)?;
        let feeds = parse_feeds(&feeds)?;
        Ok(join(&unread, &feeds))
    }
}

/// A feed as `GET /v1/feeds` lists it, before its count is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedFeed {
    /// The feed's id, the key of the counters.
    pub id: u64,
    /// The feed, with `unread` at zero.
    pub feed: Feed,
}

/// Reads `unreads` out of `GET /v1/feeds/counters`: feed id to unread count.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body has no `unreads` object.
pub fn parse_unread(body: &Value) -> ProviderResult<HashMap<u64, u64>> {
    let unreads = body
        .get("unreads")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            ProviderError::Invalid("rss-reader: unexpected response, no unreads".to_string())
        })?;
    Ok(unreads
        .iter()
        .filter_map(|(id, count)| Some((id.parse().ok()?, count.as_u64()?)))
        .collect())
}

/// Reads `GET /v1/feeds`.
///
/// # Errors
///
/// [`ProviderError::Invalid`] when the body is not a list.
pub fn parse_feeds(body: &Value) -> ProviderResult<Vec<ListedFeed>> {
    let items = body.as_array().ok_or_else(|| {
        ProviderError::Invalid("rss-reader: unexpected response, no feed list".to_string())
    })?;
    Ok(items
        .iter()
        .filter_map(|item| {
            Some(ListedFeed {
                id: item.get("id")?.as_u64()?,
                feed: Feed {
                    title: text(item, "/title")?,
                    category: text(item, "/category/title").filter(|c| !c.is_empty()),
                    site_url: text(item, "/site_url").filter(|u| !u.is_empty()),
                    unread: 0,
                },
            })
        })
        .collect())
}

/// The feeds with unread entries, most unread first (then by title), and
/// the total of every feed, listed or not.
#[must_use]
pub fn join(unread: &HashMap<u64, u64>, feeds: &[ListedFeed]) -> Feeds {
    let total = unread.values().sum();
    let mut items: Vec<Feed> = feeds
        .iter()
        .filter_map(|listed| {
            let count = *unread.get(&listed.id)?;
            (count > 0).then(|| Feed {
                unread: count,
                ..listed.feed.clone()
            })
        })
        .collect();
    items.sort_by(|a, b| b.unread.cmp(&a.unread).then_with(|| a.title.cmp(&b.title)));
    items.truncate(SHOWN);
    Feeds {
        items,
        unread: total,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let path = format!(
            "{}/tests/fixtures/rss-reader/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
    }

    #[test]
    fn unread_counts_are_joined_to_their_feeds() {
        let unread = parse_unread(&fixture("counters")).unwrap();
        let feeds = parse_feeds(&fixture("feeds")).unwrap();
        assert_eq!(feeds.len(), 3);
        let joined = join(&unread, &feeds);
        assert_eq!(joined.unread, 15);
        assert_eq!(
            joined.items.len(),
            2,
            "a feed with nothing unread is left out"
        );
        assert_eq!(joined.items[0].title, "Release notes");
        assert_eq!(joined.items[0].unread, 12);
        assert_eq!(joined.items[0].category.as_deref(), Some("Software"));
        assert_eq!(
            joined.items[1].site_url.as_deref(),
            Some("https://blog.example.com")
        );
    }

    #[test]
    fn an_unexpected_answer_is_an_error() {
        assert!(parse_unread(&serde_json::json!({"error_message": "x"})).is_err());
        assert!(parse_feeds(&serde_json::json!({"error_message": "x"})).is_err());
    }
}
```

O que cada parte faz, e a regra por trás dela:

| Parte | Regra |
|---|---|
| `crate::http::json` | Envia a requisição com o cliente compartilhado e converte os status HTTP em erros tipados (401 é `unauthorized`, 404 `not_found`, um estouro de tempo `timeout`). Todo erro diz o nome do adaptador. |
| `crate::http::secret` | Lê o arquivo do token a cada chamada. O token nunca aparece num erro nem num log. |
| `crate::http::base` | Tira a `/` do fim da URL. |
| `crate::http::text` | Lê uma string por JSON pointer; `None` quando falta. |
| `futures::try_join!` | As duas chamadas rodam ao mesmo tempo; o primeiro erro vence. |
| `parse_*` são `pub` e puras | Testadas sem rede. Recusam um corpo que não entendem com `ProviderError::Invalid`; nunca devolvem uma lista vazia no lugar. |
| `SHOWN` | Uma tela mostra uma lista limitada. O total continua contando tudo. |

Depois registre o módulo em `crates/paapeos-providers/src/lib.rs`, em ordem
alfabética:

```rust
pub mod registry;
pub mod rss_reader;
pub mod seerr;
```

## 6. Acrescente as fixtures de teste

Fixtures são respostas da API real, reduzidas e anonimizadas. Crie
`crates/paapeos-providers/tests/fixtures/rss-reader/counters.json`:

<!-- compiled: examples/widgets/rss-reader/tests/fixtures/rss-reader/counters.json -->
```json
{
  "reads": { "1": 40, "2": 3, "3": 18 },
  "unreads": { "1": 3, "2": 12, "3": 0 }
}
```

E `crates/paapeos-providers/tests/fixtures/rss-reader/feeds.json`:

<!-- compiled: examples/widgets/rss-reader/tests/fixtures/rss-reader/feeds.json -->
```json
[
  {
    "id": 1,
    "user_id": 1,
    "title": "Example blog",
    "site_url": "https://blog.example.com",
    "feed_url": "https://blog.example.com/feed.xml",
    "category": { "id": 1, "title": "All", "user_id": 1 }
  },
  {
    "id": 2,
    "user_id": 1,
    "title": "Release notes",
    "site_url": "https://releases.example.com",
    "feed_url": "https://releases.example.com/atom.xml",
    "category": { "id": 2, "title": "Software", "user_id": 1 }
  },
  {
    "id": 3,
    "user_id": 1,
    "title": "Quiet feed",
    "site_url": "",
    "feed_url": "https://quiet.example.com/rss",
    "category": { "id": 1, "title": "All", "user_id": 1 }
  }
]
```

Use nomes `example.com` e endereços `10.0.0.x`. Nunca faça commit de uma
resposta do seu próprio servidor do jeito que ela veio.

## 7. Registre o adaptador

Em `crates/paapeos-providers/src/registry.rs`, sete edições e um teste:

1. Importar o adaptador.
2. Importar a porta.
3. Um campo em `Plug`.
4. O campo em `Plug::capabilities`.
5. Uma entrada em `ADAPTERS`.
6. A função de build.
7. O campo em `plug_in`.

Importe o adaptador e a porta (edições 1 e 2):

```rust
use crate::rss_reader::RssReader;
use crate::seerr::Seerr;
```

```rust
use paapeos_core::ports::{
    AlertProvider, AppProber, CheckProvider, ClusterProvider, CodeProvider, DnsClient,
    DownloadProvider, FeedProvider, MachineProvider, MediaProvider, ModelProvider, Providers,
    RequestProvider, VaultProvider, VolumeProvider, WantedProvider, WorkloadControl,
};
```

Acrescente um campo em `Plug` e informe-o em `Plug::capabilities` (edições 3 e
4):

```rust
    /// Media requests waiting for approval.
    pub requests: Option<Arc<dyn RequestProvider>>,
    /// Unread entries of an RSS reader.
    pub feeds: Option<Arc<dyn FeedProvider>>,
}
```

```rust
            (Capability::Requests, self.requests.is_some()),
            (Capability::Feeds, self.feeds.is_some()),
        ];
```

Acrescente a entrada em `ADAPTERS`, antes de `web` (edição 5):

```rust
    Adapter {
        name: "rss-reader",
        summary: "Unread entries per feed of an RSS reader with the Miniflux API",
        capabilities: &[Capability::Feeds],
        needs_url: true,
        options: &[],
        token: TokenUse::Required,
        accounts: Accounts::Own,
        build: rss_reader,
    },
```

| Campo | Valor aqui | Por quê |
|---|---|---|
| `name` | `"rss-reader"` | O valor de `adapter` em `[[services]]`. Único; um teste confere. |
| `summary` | uma frase | Mostrado por `paaped --adapters`, `/api/v1/adapters` e a ferramenta MCP `adapters`. |
| `capabilities` | `&[Capability::Feeds]` | Tudo o que ele pode fornecer. Um teste falha se o adaptador entregar mais. |
| `needs_url` | `true` | `build` recusa um serviço sem `url`. |
| `options` | `&[]` | Chaves aceitas em `[services.options]`. Qualquer outra chave é erro. |
| `token` | `TokenUse::Required` | `build` recusa um serviço sem `token_file`. `None` recusa um serviço com ele; `Optional` aceita os dois. |
| `accounts` | `Accounts::Own` | Se o produto distingue as pessoas, segundo a documentação dele; `Unknown` quando não der para confirmar. A tabela de referência diz o mesmo; um teste compara as duas. |
| `build` | `rss_reader` | A função abaixo. |

Acrescente a função de build, ao lado de `seerr` (edição 6):

```rust
fn rss_reader(entry: &ServiceEntry, cx: &Build<'_>) -> Result<Plug, String> {
    Ok(Plug {
        feeds: Some(Arc::new(RssReader::new(
            cx.client.clone(),
            url(entry),
            entry.name.as_deref(),
            required_token(entry)?,
        ))),
        ..Plug::default()
    })
}
```

Ligue-o no fim de `plug_in` (edição 7). Uma capacidade com `many() == true` é
uma lista, então `extend`; uma única usaria `one(...)`:

```rust
    providers.requests.extend(plug.requests);
    providers.feeds.extend(plug.feeds);
    Ok(())
```

Acrescente um teste ao módulo `tests` de `registry.rs`:

```rust
    #[test]
    fn an_rss_reader_plugs_into_the_media_module() {
        let raw = "[[services]]\nid = \"news\"\nadapter = \"rss-reader\"\nurl = \"http://10.0.0.30:8080\"\ntoken_file = \"/run/secrets/miniflux\"\n";
        let (providers, services) = built(raw).expect("builds");
        assert_eq!(providers.feeds.len(), 1);
        assert_eq!(services[0].capabilities, vec![Capability::Feeds]);
        assert_eq!(
            services[0].modules,
            vec![paapeos_core::model::Module::Media]
        );
        let no_token =
            "[[services]]\nid = \"news\"\nadapter = \"rss-reader\"\nurl = \"http://r\"\n";
        assert!(built(no_token).err().unwrap().contains("token_file"));
    }
```

O teste que já existe, `every_adapter_delivers_only_what_it_declares`, agora
também monta o `rss-reader` com um arquivo de token e confere as capacidades
dele.

## 8. Carregue os dados no caso de uso

Em `crates/paapeos-app/src/lib.rs`, acrescente `Feeds` à lista
`use paapeos_core::model::{...}`, em ordem alfabética. Depois de
`cargo fmt --all`, a lista fica assim:

```rust
use paapeos_core::model::{
    time, Agent, Alert, App, AppSource, AuditEvent, AuditOutcome, Check, ClusterNode, Disk,
    DnsAnswer, DnsName, DnsOutcome, DnsResolver, Downloads, Feeds, Filesystem, Health,
    HealthSample, IngressRoute, Jobs, Library, LoadBalancer, Machine, Model, Module, Playback,
    Pool, Principal, Repository, Requests, VaultStatus, Volume, VolumeClaim, Wanted, Workload,
    WorkloadKind, WorkloadRef,
};
```

Depois acrescente um campo em `Media`:

```rust
    /// Requests waiting for approval.
    pub requests: Vec<MediaSource<Requests>>,
    /// Unread entries of RSS readers.
    #[serde(default)]
    pub feeds: Vec<MediaSource<Feeds>>,
}
```

`#[serde(default)]` permite que um cliente compilado com esta mudança ainda
leia o JSON de um servidor mais antigo, que não tem a chave `feeds`.

Em `Service::load_media`, consulte cada leitor junto com as outras fontes e
junte tudo:

```rust
        let feeds = join_all(p.feeds.iter().map(|provider| async move {
            MediaSource {
                name: provider.name(),
                data: section(Some(provider.feeds()), limit).await,
            }
        }));
        let (servers, downloads, wanted, requests, feeds) =
            tokio::join!(servers, downloads, wanted, requests, feeds);
        Media {
            servers,
            downloads,
            wanted,
            requests,
            feeds,
        }
```

`section` roda a chamada dentro do limite de tempo e devolve
`Section::Ready`, `Section::Failed` com o motivo, ou
`Section::NotConfigured`. O módulo de Mídia fica em cache por 30 segundos
(`SLOW_TTL`), então a página web, a API e a ferramenta MCP compartilham uma
mesma carga.

## 9. Monte os blocos

Em `crates/paapeos-app/src/screens.rs`, acrescente `Feeds` à lista
`use paapeos_core::model::{...}` do topo do arquivo, em ordem alfabética.
Depois de `cargo fmt --all`, ela fica assim:

```rust
use paapeos_core::model::{
    Agent, App, AppSource, Check, Disk, DnsOutcome, Downloads, Feeds, Health, IngressRoute, Jobs,
    LoadBalancer, Machine, Module, Pool, Principal, Requests, VolumeClaim, Wanted, Workload,
    WorkloadKind,
};
```

Em `media`, conte os leitores entre as fontes e acrescente um bloco por
leitor:

```rust
    let nothing = data.servers.is_empty()
        && data.downloads.is_empty()
        && data.wanted.is_empty()
        && data.requests.is_empty()
        && data.feeds.is_empty();
```

```rust
    for source in &data.requests {
        blocks.push(requests_block(tx, source));
    }
    for source in &data.feeds {
        blocks.push(feeds_block(tx, source));
    }
    tx.screen(Module::Media, blocks)
```

Depois o próprio bloco, após `requests_block`:

```rust
fn feeds_block(tx: &Texts, source: &MediaSource<Feeds>) -> Block {
    tx.section(
        format!("{} · {}", source.name, tx.t("media.feeds")),
        &source.data,
        tx.hint_for(Capability::Feeds),
        |title, feeds| {
            if feeds.items.is_empty() {
                return tx.note(title, Tone::Good, "media.all_read");
            }
            Block::Table {
                title,
                note: Some(tx.count("media.unread_total", feeds.unread)),
                columns: vec![
                    Column::text(tx.t("media.feed")),
                    Column::text(tx.t("media.category")),
                    Column::number(tx.t("media.unread")),
                ],
                rows: feeds
                    .items
                    .iter()
                    .map(|feed| {
                        vec![
                            Cell::link(feed.title.as_str(), feed.site_url.as_deref()),
                            Cell::optional(feed.category.as_deref()),
                            Cell::text(feed.unread.to_string()),
                        ]
                    })
                    .collect(),
            }
        },
    )
}
```

| Auxiliar | O que dá |
|---|---|
| `tx.section(title, data, hint, ready)` | A closure `ready` para os dados; um aviso `not_configured` com `hint`; um aviso `failed` com o erro. |
| `tx.hint_for(Capability::Feeds)` | O trecho `[[services]]`, montado a partir de todos os adaptadores que fornecem a capacidade. |
| `tx.note(title, Tone::Good, key)` | Um `notice` com uma frase traduzida. |
| `tx.t(key)`, `tx.count(key, n)` | Um texto traduzido; uma contagem com sua forma de plural (`key.one`, `key.other`). |
| `Cell::link(text, Some(url))` | Um link, ou texto simples quando não há endereço. |
| `Cell::optional(Some(text))` | Texto, ou `empty` para `None` e `""`. |

Todo bloco e toda célula estão descritos na
[referência de blocos](../reference/blocks.md).

Três testes em `screens.rs` montam um valor `Media` à mão. Acrescente
`feeds: Vec::new(),` a cada um e depois um teste para o bloco novo:

```rust
    #[test]
    fn media_shows_unread_feeds() {
        use paapeos_core::model::Feed;
        let data = Media {
            servers: Vec::new(),
            downloads: Vec::new(),
            wanted: Vec::new(),
            requests: Vec::new(),
            feeds: vec![MediaSource {
                name: "News".to_string(),
                data: Section::Ready(Feeds {
                    items: vec![Feed {
                        title: "Example blog".to_string(),
                        category: Some("All".to_string()),
                        site_url: Some("https://blog.example.com".to_string()),
                        unread: 3,
                    }],
                    unread: 3,
                }),
            }],
        };
        let screen = with(Lang::En, &[], |tx| media(tx, &data));
        assert_eq!(table_titles(&screen), vec!["News · Feeds"]);
        let json = serde_json::to_value(&screen).unwrap();
        let row = &json["blocks"][0]["rows"][0];
        assert_eq!(row[0]["type"], "link");
        assert_eq!(row[2]["text"], "3");
        assert_eq!(json["blocks"][0]["note"], "3 unread entries in all");
    }
```

## 10. Avise os agentes

A ferramenta MCP `media` e `GET /api/v1/media` serializam `Media`, então
`feeds` já está no JSON delas. Vale atualizar duas descrições.

`crates/paapeos-web/src/context.rs`, o contexto em Markdown para agentes
(`/api/v1/context`). Conte os leitores entre as fontes:

```rust
        && media.requests.is_empty()
        && media.feeds.is_empty()
    {
        out.push_str("Not configured.\n");
    }
```

e escreva uma linha por leitor, antes do laço sobre `snapshot.media.servers`:

```rust
    for source in &media.feeds {
        match &source.data {
            Section::Ready(feeds) => {
                out.push_str(&format!(
                    "- {}: {} unread entries\n",
                    source.name, feeds.unread
                ));
            }
            Section::NotConfigured => {}
            Section::Failed(error) => {
                out.push_str(&format!("- {}: failed to load ({error})\n", source.name));
            }
        }
    }
```

`crates/paapeos-web/src/mcp.rs`, a descrição da ferramenta `media`:

```rust
    tool(
        "media",
        "Media",
        "Media libraries, playback, downloads, requests and unread feeds.",
    ),
```

`crates/paapeos-cli/src/args.rs`, a ajuda de `paapeos media`:

```rust
    /// Media libraries, playback, downloads, requests and unread feeds.
    Media,
```

## 11. Traduza

Acrescente ao fim de `locales/en.toml`:

```toml
"capability.feeds" = "Feeds"
"adapter.rss-reader" = "Unread entries per feed of an RSS reader with the Miniflux API"
"media.feeds" = "Feeds"
"media.feed" = "Feed"
"media.category" = "Category"
"media.unread" = "Unread"
"media.all_read" = "Everything is read."
"media.unread_total.one" = "{count} unread entry in all"
"media.unread_total.other" = "{count} unread entries in all"
```

`locales/es.toml`:

```toml
"capability.feeds" = "Fuentes RSS"
"adapter.rss-reader" = "Entradas sin leer por fuente de un lector RSS con la API de Miniflux"
"media.feeds" = "Fuentes RSS"
"media.feed" = "Fuente"
"media.category" = "Categoría"
"media.unread" = "Sin leer"
"media.all_read" = "Todo está leído."
"media.unread_total.one" = "{count} entrada sin leer en total"
"media.unread_total.other" = "{count} entradas sin leer en total"
```

`locales/pt.toml`:

```toml
"capability.feeds" = "Feeds"
"adapter.rss-reader" = "Itens não lidos por feed de um leitor RSS com a API do Miniflux"
"media.feeds" = "Feeds"
"media.feed" = "Feed"
"media.category" = "Categoria"
"media.unread" = "Não lidos"
"media.all_read" = "Tudo foi lido."
"media.unread_total.one" = "{count} item não lido no total"
"media.unread_total.other" = "{count} itens não lidos no total"
```

Um teste falha quando falta uma chave em algum idioma.

## 12. Configure

Acrescente um exemplo comentado em `config.example.toml`, depois do exemplo do
`seerr` (um teste lê este arquivo):

```toml
# Unread entries per feed of an RSS reader with the Miniflux API.
# [[services]]
# id = "news"
# name = "News"
# adapter = "rss-reader"
# url = "http://rss.example.internal:8080"
# health_path = "/healthcheck"
# token_file = "/etc/paapeos/miniflux-token"
```

Para testar localmente, trabalhe na raiz do repositório com o seu próprio
usuário. Ponha o token num arquivo que só você pode ler:

```sh
install -m 600 /dev/null ./miniflux-token
printf '%s' 'PASTE-THE-API-TOKEN' > ./miniflux-token
```

Depois crie um `config.toml` mínimo ao lado dele. Não é preciso copiar o
`config.example.toml`; uma tabela `[server]` e o serviço bastam:

```toml
[server]
listen = "127.0.0.1:8080"

[[services]]
id = "news"
name = "News"
adapter = "rss-reader"
url = "http://10.0.0.30:8080"
health_path = "/healthcheck"
token_file = "./miniflux-token"
runs_on = "media server"
```

O `paaped` sobe com este arquivo e só avisa que `[state]` não tem `path`
(nenhum histórico de saúde é guardado) e que `[auth]` está aberto (sem login).
Os dois estão bem para um teste em `127.0.0.1`.

Um `token_file` relativo é lido a partir do diretório em que o `paaped` roda,
então inicie-o da raiz do repositório.

Numa instalação real, acrescente o serviço à configuração que você já tem e
guarde o token em `/etc/paapeos`, o que exige root:

```sh
sudo install -d /etc/paapeos
sudo install -m 600 /dev/null /etc/paapeos/miniflux-token
sudo sh -c "printf '%s' 'PASTE-THE-API-TOKEN' > /etc/paapeos/miniflux-token"
```

com `token_file = "/etc/paapeos/miniflux-token"` em `[[services]]`. O arquivo
precisa poder ser lido pelo usuário que roda o `paaped`; com a unit do
systemd, que usa um usuário dinâmico, entregue-o como explica
[Run with systemd](run-with-systemd.md) (`LoadCredential=`).

| Chave | Efeito |
|---|---|
| `name` | O título do bloco: "News · Feeds". Sem ela, "Feeds". |
| `health_path` | O Miniflux responde `GET /healthcheck` com `OK`. O mapa de Serviços verifica esse caminho. |
| `category` | Opcional. Mostra também o leitor como um bloco na tela de Apps. |

Confira a configuração e depois suba o servidor:

```sh
cargo run -p paaped -- --config config.toml --check
cargo run -p paaped -- --config config.toml --adapters | grep rss-reader
cargo run -p paaped -- --config config.toml
```

## 13. Veja em todo lugar

| Onde | Como |
|---|---|
| Web | `http://localhost:8080/media`: uma tabela "News · Feeds". |
| JSON dos blocos | `curl -s -H 'Accept-Language: pt' http://localhost:8080/api/v1/ui/media` |
| JSON do módulo | `curl -s http://localhost:8080/api/v1/media`: a lista `feeds`. |
| Linha de comando | `cargo run -p paapeos-cli -- --url http://localhost:8080 media` |
| TUI | `cargo run -p paapeos-cli -- --url http://localhost:8080 tui`, depois Media. |
| MCP | A ferramenta `media` devolve o mesmo JSON que `/api/v1/media`. |
| Agentes | `curl -s http://localhost:8080/api/v1/context` traz "- News: 15 unread entries". |
| Mapa de Serviços | `/services`: o serviço `news`, sua capacidade `feeds`, sua saúde. |

A linha de comando desenha a tabela assim (colunas alinhadas, o link na cor de
destaque, a contagem alinhada à direita):

```text
Media

News · Feeds
15 unread entries in all
Feed           Category  Unread
Release notes  Software      12
Example blog   All            3
```

Quando algo está errado, o bloco diz isso em vez de não mostrar nada:

| Situação | Bloco |
|---|---|
| Nenhum serviço `rss-reader` e nenhuma outra fonte de Mídia | Aviso `not_configured` com o trecho `[[services]]`. |
| Token errado | Aviso `failed`: `rss-reader: HTTP 401`. |
| Leitor fora do ar | Aviso `failed`: `rss-reader: connection failed`. |
| Todos os feeds lidos | Aviso `good`: "Everything is read." |

Um leitor com falha não aparece em "precisa de atenção" na visão geral: a
visão geral acompanha alertas, verificações, máquinas, apps, agentes, DNS,
jobs e armazenamento. Pôr os feeds ali é uma mudança em `load_overview` e
`screens::overview` no `paapeos-app`.

## 14. Rode as checagens

Numa máquina pequena, limite os jobs e mantenha o build fora da árvore de
código. Use um diretório de build por clone ou worktree:

```sh
export CARGO_BUILD_JOBS=2
export CARGO_TARGET_DIR="$HOME/.cache/paapeos-target-$(basename "$PWD")"
```

Dois builds que compartilham um diretório de build esperam um pelo outro. O
cargo então imprime `Blocking waiting for file lock on build directory`, e com
`-q` não imprime nada e parece travado. Se um comando ficar em silêncio, rode
de novo sem `-q` e procure essa linha.

Conte com demora numa máquina pequena: com 2 núcleos e `CARGO_BUILD_JOBS=2`,
o `cargo clippy` levou cerca de 7 minutos e o `cargo test --workspace` mais de
10 minutos, partindo de um diretório de build vazio. As rodadas seguintes só
recompilam o que mudou.

Formate primeiro. Os trechos que você colou, e qualquer lista que você editou
à mão, não têm garantia de estar formatados:

```sh
cargo fmt --all
```

Depois, na raiz do repositório, os mesmos comandos que a CI roda:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
```

Enquanto trabalha, teste só o que você mexeu:

```sh
cargo test -p paapeos-providers rss_reader
cargo test -p paapeos-providers registry
cargo test -p paapeos-app media
```

## 15. Documente

Acrescente uma linha à tabela de resumo de `docs/reference/adapters.md`:

```markdown
| `rss-reader` | feeds | required | **required**, `X-Auth-Token` | – |
```

e uma seção, entre `## seerr` e `## web` (a mesma ordem da tabela de resumo):

```markdown
## rss-reader

Unread entries per feed of an RSS reader with the Miniflux API v1.

| | |
|---|---|
| Reads | `GET /v1/feeds/counters`, `GET /v1/feeds` |
| Token | A Miniflux API key, sent as `X-Auth-Token` |
| Shows | The 20 feeds with the most unread entries, and the total of every feed |
| Health | `health_path = "/healthcheck"` |
```

Atualize a linha `media` de `docs/reference/mcp.md` com a nova descrição da
ferramenta. Em `CHANGELOG.md`, acrescente este item sob o cabeçalho
`### Added` que já existe em `## [Unreleased]` (crie o cabeçalho só se ele
não existir):

```markdown
- `rss-reader` adapter and `feeds` capability: unread entries per feed of an
  RSS reader with the Miniflux API, on the Media screen.
```

Acrescente também `feeds` à lista de capacidades em
`docs/explanation/services-and-adapters.md` (a lista e a seção "Limits").

Os documentos do repositório são em inglês, por isso os trechos deste passo
ficam em inglês.

## 16. Checklist do pull request

Copie isto para a descrição do pull request.

```markdown
- [ ] The adapter implements a port of `paapeos-core::ports`; it names no screen.
- [ ] Parsing is in `pub` pure functions, tested against fixtures in
      `crates/paapeos-providers/tests/fixtures/<adapter>/`.
- [ ] A body the parser does not understand is `ProviderError::Invalid`, never an empty list.
- [ ] Every request goes through `crate::http` (shared client, time limit, safe redirects).
- [ ] Tokens are read from `token_file` with `secret()` on every call; no token in errors or logs.
- [ ] `ADAPTERS` has one entry; `capabilities`, `options`, `needs_url` and `token` are exact.
- [ ] A registry test builds a service of the adapter and checks its capabilities and modules.
- [ ] New capability only: `Capability` variant, `ALL`, `slug`, `modules`, `many`; port; `Providers` slot; `Plug` slot; `plug_in`.
- [ ] New capability only: the use case loads it with `section(...)`; the screen builds blocks with `tx.section(...)`.
- [ ] Every text a person reads is in `locales/en.toml`, `es.toml` and `pt.toml`.
- [ ] `config.example.toml` has a commented example.
- [ ] `docs/reference/adapters.md`, `docs/reference/mcp.md` (if a description changed) and `CHANGELOG.md` are updated.
- [ ] Examples use `example.com`, `homelab.example` or `example.internal`, and `10.0.0.x`.
- [ ] `cargo fmt --all -- --check` passes.
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings` passes.
- [ ] `cargo test --workspace --locked` passes.
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked` passes.
- [ ] No front end changed. If one had to, the change belongs in the kernel instead.
```

O checklist fica em inglês, como o pull request.

## Um módulo próprio

Um widget com entrada própria na navegação é um `Module` novo. `Module` é
exaustivo de propósito: assim o compilador lista todos os lugares a mudar.
Além dos passos acima, espere estes arquivos:

| Arquivo | Mudança |
|---|---|
| `crates/paapeos-core/src/model.rs` | A variante, `Module::ALL`, `slug`. |
| `crates/paapeos-core/src/presentation/i18n.rs` | Sua chave `nav.*` em `text_key`. |
| `crates/paapeos-core/src/service.rs` | `Capability::modules` devolve o módulo novo. |
| `crates/paapeos-app/src/lib.rs` | O tipo agregado, seu cache em `Caches`, o caso de uso, `Snapshot`, o braço em `Service::screen`. |
| `crates/paapeos-app/src/screens.rs` | Uma `pub fn` que monta a tela. |
| `crates/paapeos-web/src/routes.rs` | `page_path`, a rota da página e a rota `/api/v1/<module>`. |
| `crates/paapeos-web/src/controllers/pages.rs`, `controllers/api.rs` | Os handlers. |
| `crates/paapeos-web/src/mcp.rs` | Uma ferramenta e seu braço no despachante. |
| `crates/paapeos-web/src/icons.rs` | O ícone da navegação. |
| `crates/paapeos-web/src/context.rs` | Uma seção do contexto para agentes. |
| `crates/paapeos-cli/src/args.rs` | Um comando e seu `Module`. |
| `locales/*.toml` | `nav.<module>` e todo texto da tela. |
| `docs/reference/api.md`, `mcp.md`, `cli.md`, `cli-tui-parity.md` | Linhas que os testes conferem. |

Rode `cargo build --workspace` depois de acrescentar a variante e siga os
erros. Na 0.10, está previsto que seções por manifesto substituam esta lista;
veja [o rascunho do manifesto de widget](../reference/widget-manifest.pt-BR.md).

## Próximos passos

- [Blocks reference](../reference/blocks.md): todo bloco e toda célula que você
  pode montar.
- [Widgets and apps](../explanation/widgets-and-apps.md): os níveis que um
  widget pode alcançar, agora e na 0.10.
- [Manifesto de widget (rascunho)](../reference/widget-manifest.pt-BR.md): o
  formato da 0.10 para este mesmo widget, em
  [`examples/widgets/rss-reader/paapeos-app.toml`](../../examples/widgets/rss-reader/paapeos-app.toml).
