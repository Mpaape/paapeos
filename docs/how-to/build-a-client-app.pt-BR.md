# Construir um app cliente (Android, desktop, Windows, Linux)

Como construir um front end do paapeOS para celular ou computador: o que o
servidor entrega, em que ordem chamá-lo, e o que o app nunca deve decidir
sozinho. [English](build-a-client-app.md).

Um ponto de partida que já roda é `crates/paapeos-client/examples/shell.rs`:
ele entra aprovando o dispositivo, lê a navegação, desenha uma tela como
texto, abre os lugares para onde ela leva e executa seus botões e
formulários. Todos os passos abaixo estão nele.

```sh
cargo run -p paapeos-client --example shell -- http://192.0.2.10:8080 pool
```

## O contrato em um parágrafo

O app desenha; o servidor decide. Toda tela vem do servidor como blocos
genéricos, já traduzidos e já filtrados para a pessoa conectada (quem só lê
não recebe botões). O app os desenha e devolve o que eles carregam: um
**lugar** para abrir (`POST /api/v1/ui/open`) ou um **comando** para
executar (`POST /api/v1/commands`). Quem pode fazer o quê, o que aparece e
todo texto são do servidor. Assim, um módulo, serviço ou app novo no
servidor aparece no seu app sem atualizar o app.
Veja [UI em blocos](../explanation/ui-blocks.md) e a
[referência de blocos](../reference/blocks.md).

## 1. Escolha a pilha

O paapeOS é Rust (`AGENTS.md`), e seus front ends também. Construa sobre
dois crates deste repositório:

- `paapeos-core`: todo tipo que o servidor envia (`Screen`, `Block`,
  `Cell`, `Command`, `Target`, seções, eventos, notificações), com o JSON
  deles.
- `paapeos-client`: um cliente tipado de toda a API, sobre `reqwest` e
  rustls (sem OpenSSL). O CI o compila para Linux, macOS, Windows e Android
  (`aarch64-linux-android`, `x86_64-linux-android`).

Para a interface, escolha um toolkit Rust que atenda celulares e
computadores, e registre a escolha num ADR. Slint, Dioxus e egui (`eframe`)
geram um só código para Android, Windows, macOS e Linux. Seja qual for a
escolha, mantenha as regras abaixo no núcleo do app, não nos widgets: são
elas que deixam o app fino.

No Android você precisa do NDK (a criptografia do rustls, `ring`, compila
C); o caminho usual é `cargo ndk -t arm64-v8a -t x86_64 build`, ou as
ferramentas de Android do próprio toolkit. O job de CI `client for Android`
em `.github/workflows/ci.yml` mostra o ambiente necessário.

## 2. Conecte

```rust,no_run
use paapeos_client::{Client, ClientConfig};
use paapeos_core::presentation::i18n::Lang;

# async fn run() -> Result<(), paapeos_client::ClientError> {
let config = ClientConfig::new("https://paapeos.example.org")?
    .with_lang(Lang::Pt); // a língua da pessoa: en, es ou pt
let client = Client::new(config)?;
let version = client.version().await?; // não precisa estar conectado
# let _ = version;
# Ok(())
# }
```

Servidor com autoridade certificadora privada: adicione-a com
`ClientConfig::extra_ca_pem`. Confira `version` uma vez ao iniciar; um app
mais novo que o servidor continua funcionando, como dizem as próximas
seções.

## 3. Entre sem digitar um token

Use a concessão de dispositivo ([entrar num dispositivo novo](sign-in-on-a-new-device.md)):

1. `client.device_code("Celular da Ana")` devolve um `user_code` curto e um
   `verification_uri_complete`. Mostre os dois, e o link como QR code.
   `verification()` é o código de verificação, `47` ou `482 913`: mostre-o
   grande, porque quem aprova o escolhe ou digita
   ([ADR 86](../adr/0086-signing-in-without-a-token.md)). Um servidor mais
   antigo não o envia. Quando a pessoa digita o nome no seu programa,
   `client.device_code_for("Celular da Ana", "Ana")` pede em nome dela.
2. A pessoa aprova num dispositivo já conectado.
3. Consulte `client.device_token(&device_code)` a cada `interval` segundos
   (mais cinco depois de `slow_down`) até `DevicePoll::Approved(credential)`.
   Uma recusa com `mismatch` verdadeiro não foi uma recusa: o código informado
   era outro.
4. Guarde `credential.access_token` no cofre de chaves do sistema (Android
   Keystore; o chaveiro do Windows, macOS ou Linux), nunca num arquivo
   comum nem num log, e crie um cliente novo `with_token`.

`client.whoami()` diz quem está conectado e com qual papel. Sair revoga a
sessão no servidor (`DELETE /api/v1/sessions/{id}`, com
`credential.session`) antes de esquecer o token.

## 4. Desenhe a navegação

`client.sections()` lista toda seção em ordem: seus `names` nas três
línguas, um nome de `icon` e, se for embutida, seu `module`.

- Seção com `module`: a tela dela é `client.screen(module)`
  (`GET /api/v1/ui/{module}`).
- Seção declarada: `client.section_apps(id)`, os apps colocados nela.

## 5. Desenhe uma tela

Uma tela é um título e blocos: `hero`, `table`, `cards`, `notice`, `form`,
`log`, `chart`. Células de tabela são `text`, `code`, `link`, `status`, `meter`,
`tags`, `warning`, `command`, `open`, `trend` ou `empty`.

- **Desconhecido é normal.** Todo enum que o servidor envia tem uma
  variante `Unknown`. Desenhe um bloco desconhecido como nada, uma célula
  desconhecida como um traço, um tom desconhecido como texto simples. Nunca
  falhe uma tela por causa de um item.
- **Saúde nunca é só uma cor.** Um status traz um rótulo na língua da
  pessoa; mostre-o.
- **Os textos já vêm traduzidos.** Não traduza, encurte nem reescreva. Os
  poucos textos que são do próprio app (seu menu, "tentar de novo") são do
  app, nos arquivos dele.
- **A URL de uma célula `link` sai do paapeOS:** abra-a no navegador do
  sistema.

## 6. Abra um lugar

O `target` (ou `module`) de um cartão e uma célula `open` levam a um lugar.
Devolva-o como veio:

```rust,no_run
# use paapeos_client::Client;
# use paapeos_core::presentation::ui::Target;
# async fn run(client: &Client, target: &Target) -> Result<(), paapeos_client::ClientError> {
let opened = client.open(target).await?; // POST /api/v1/ui/open
// opened.status: 200, ou 403/404 com uma tela que diz o porquê
// desenhe opened.screen
# Ok(())
# }
```

## 7. Execute um botão ou um formulário

Uma célula `command` é um botão; um bloco `form` carrega o `command` que
seu envio executa e seus `fields` (com o tipo, se é obrigatório, o valor
atual e o erro). Devolva o comando com os campos por nome:

```rust,no_run
# use paapeos_client::Client;
# use paapeos_core::api::commands::CommandAnswer;
# use paapeos_core::presentation::ui::Command;
# use std::collections::BTreeMap;
# async fn run(client: &Client, command: &Command, fields: BTreeMap<String, String>) -> Result<(), paapeos_client::ClientError> {
let ran = client.run_command(command, &fields).await?; // POST /api/v1/commands
match ran.answer {
    CommandAnswer::Done { target } => { /* abra `target`: ele mostra o que mudou */ }
    CommandAnswer::Screen { screen } => { /* desenhe: o formulário de novo (422), um resultado, uma recusa */ }
    _ => { /* uma resposta mais nova: recarregue a tela atual */ }
}
# Ok(())
# }
```

Pergunte antes de um comando destrutivo, como a web e o terminal fazem. O
servidor confere o papel e audita todo comando; o app nunca esconde uma
recusa.

## 8. Mantenha-se atualizado

- **Com o app aberto:** acompanhe `GET /api/v1/events/stream` (eventos
  enviados pelo servidor, retoma com `Last-Event-ID`), ou consulte
  `client.events(after, limit)`. Quando chegar um evento, recarregue a tela
  visível. Sem eventos, recarregue a cada 15 a 60 segundos.
- **Notificações:** `client.notifications(unread)` lista as da própria
  pessoa, com quantas não foram lidas (um contador); `client.mark_read(id)`
  as marca. Cada pessoa escolhe seus tópicos (`client.subscribe(...)`);
  ninguém recebe nada por padrão.
- **Com o app fechado (celulares):** o servidor envia pela camada de
  comunicações: um canal `push` para um servidor no estilo ntfy e o app de
  celular dele, ou e-mail ([configurar e-mail, push e webhooks](set-up-communications.md)).
  O app não precisa ficar acordado para receber alertas.

## 9. Sem conexão e erros

Toda chamada devolve um `ClientError` com um `kind()` estável
(`unreachable`, `timeout`, `unauthorized`, `forbidden`, `not_found`,
`refused`...). `unauthorized` quer dizer que o token foi revogado: entre de
novo. Mostre a última tela desenhada como desatualizada em vez de uma tela
vazia, e nunca guarde dados que o servidor não enviou.

## Lista de verificação

- [ ] Construído sobre `paapeos-core` e `paapeos-client`; sem cópia dos tipos.
- [ ] Entra pela concessão de dispositivo; o token fica no cofre do sistema.
- [ ] Desenha todo bloco e célula, e um desconhecido como nada ou um traço.
- [ ] Abre lugares com `/api/v1/ui/open` e executa comandos com
      `/api/v1/commands`, devolvendo o que a tela carregou.
- [ ] Envia `Accept-Language` (`with_lang`).
- [ ] Recarrega com eventos, mostra notificações não lidas.
- [ ] Nenhuma regra própria: nenhuma checagem de papel, nenhum botão
      escondido, nenhum valor inventado.

## Veja também

- [O núcleo em uma página](../explanation/the-core-in-one-page.pt-BR.md)
- [Referência da API HTTP](../reference/api.md), em especial
  "Places and commands of screens"
- [Acompanhar eventos e notificações](follow-events-and-notifications.md)
- [Modelo de segurança](../explanation/security.md)
