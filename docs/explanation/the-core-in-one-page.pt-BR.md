# O núcleo em uma página

Comece aqui antes de construir uma funcionalidade. Esta página é o caminho
mais curto entre "clonei o paapeOS" e "sei onde minha funcionalidade entra e
o que prova que ela funciona". Os detalhes estão nas páginas longas, ligadas
abaixo. [English](the-core-in-one-page.md).

## A ideia em três frases

1. **O núcleo decide; o resto traduz.** O `paapeos-core` guarda os tipos e
   as regras (funções puras, sem E/S), o `paapeos-app` guarda os casos de
   uso que os combinam, e todo outro crate traduz entre o núcleo e o mundo
   de fora: HTTP, um banco de dados, um servidor de e-mail, um terminal.
2. **O mundo de fora fica atrás de portas.** Uma porta é uma trait Rust em
   `paapeos_core::ports` (`ClusterProvider`, `AuditLog`, `Channel`,
   `OutboxStore`...). Um adaptador a implementa. O núcleo nunca cita um
   produto nem um transporte.
3. **Todo front end desenha as mesmas telas.** O núcleo monta cada tela como
   blocos genéricos, já traduzidos; a web, o terminal e qualquer app de
   celular ou desktop só desenham blocos e devolvem os comandos que os
   blocos carregam.

```mermaid
flowchart LR
    fe["Front ends<br/>web · paapeos · seu app"] -- HTTP --> web["paapeos-web<br/>rotas · autenticação · MCP"]
    web --> app["paapeos-app<br/>casos de uso · telas"]
    app --> core["paapeos-core<br/>tipos · regras · portas"]
    prov["paapeos-providers<br/>adaptadores"] -. implementa portas .-> core
    store["paapeos-store<br/>redb"] -. implementa portas .-> core
    paaped(["paaped<br/>liga tudo ao iniciar"]) --> web & app & prov & store
```

## As seis coisas para saber

| Coisa | Onde | O que é |
|---|---|---|
| `Section<T>` | `paapeos_core::Section` | Todo dado é `NotConfigured`, `Ready(T)` ou `Failed(motivo)`. Nunca um valor padrão: nada é inventado. |
| Uma porta | `paapeos_core::ports` | Uma trait de que o núcleo precisa de fora. Assíncrona, `Send + Sync`, erros como `ProviderError` com um tipo. |
| Um caso de uso | `paapeos_app` | Uma struct sobre portas (`Pool`, `Apps`, `Comms`...) com um método por coisa que uma pessoa ou um programa faz. Confere o papel e grava a auditoria: uma recusa uma vez, uma ação como `requested` antes de mudar qualquer coisa, depois o resultado. |
| Uma tela | `paapeos_core::presentation::ui` | `Screen { module, title, blocks }`: hero, tabela, cartões, aviso, formulário, log. Células podem carregar um `Command` (um botão). Montada em `paapeos_app::screens`, traduzida com `locales/*.toml`. |
| Uma rota | `paapeos_web::routes::catalog()` | Declarada uma vez com seu acesso (`public`, `read`, `act`, `machine`). O roteador, `/api/v1/routes`, o teste da documentação e o teste de paridade da CLI leem o catálogo. |
| Uma configuração | `paapeos_core::config` (ou a borda dona dela) | Uma `[seção]` do arquivo de configuração, desligada por padrão para tudo que é novo, conferida por `paaped --check`. |

## Construir uma funcionalidade independente: a receita

Siga as camadas de dentro para fora. Cada passo compila e vira um commit
pequeno. A camada de comunicações ([ADR 18](../adr/0018-communications.md))
foi construída exatamente assim; os arquivos dela servem de exemplo.

1. **Escreva a decisão.** Um ADR em `docs/adr/` (copie `template.md`) com o
   contexto, a decisão, o modelo de ameaças se fala com o mundo de fora, e
   os padrões que você escolheu. *Exemplo:* `docs/adr/0018-communications.md`.
2. **Tipos e regras no núcleo.** Dados simples com `serde`, um `validate()`
   que recusa o que está errado, decisões como funções puras com testes.
   Enums que um servidor mais novo pode ampliar levam `#[non_exhaustive]` e
   uma variante `Unknown` lida com `#[serde(other)]`. *Exemplo:*
   `crates/paapeos-core/src/comms/`.
3. **A porta.** Uma trait em `paapeos_core::ports` para cada coisa de que
   você precisa de fora (um armazenamento, um serviço). *Exemplo:*
   `Channel`, `OutboxStore`.
4. **O armazenamento, se a funcionalidade guarda estado.** Registros em
   `crates/paapeos-store/src/<funcionalidade>.rs` sobre a camada `Tables`,
   para que o arquivo redb e o armazenamento em memória dividam uma só
   implementação; toda escrita é uma transação; um teste de contrato roda
   contra os dois. Arquivos de estado antigos ganham as tabelas novas ao
   serem abertos. *Exemplo:* `crates/paapeos-store/src/comms.rs`.
5. **Os adaptadores.** Um módulo por sistema de fora em `paapeos-providers`,
   tratando toda resposta como hostil: limites de tempo, de tamanho, texto
   limpo. Testes contra servidores locais, nunca a internet. *Exemplo:*
   `crates/paapeos-providers/src/comms/`.
6. **O caso de uso.** Uma struct em `paapeos-app` sobre as portas, com
   papéis e auditoria. Testes com o armazenamento em memória e um
   `ManualClock`. *Exemplo:* `crates/paapeos-app/src/comms/`.
7. **A configuração e a ligação.** Uma seção `[funcionalidade]`,
   `enabled = false` por padrão, conferida por `paaped --check`; o `paaped`
   monta o caso de uso só quando ela está ligada e o entrega ao `Service`
   (`with_<funcionalidade>`). *Exemplo:* `[comms]` em
   `crates/paapeos-core/src/config.rs` e `crates/paaped/src/main.rs`.
8. **A API, a CLI e o MCP.** Rotas no catálogo, corpos em
   `paapeos_core::api::<funcionalidade>`, um método no cliente, um comando
   `paapeos`, ferramentas MCP se um agente deve usá-la. *Exemplo:*
   `crates/paapeos-web/src/controllers/comms.rs`,
   `crates/paapeos-client/src/comms.rs`, `crates/paapeos-cli/src/comms.rs`.
9. **Uma tela, se pessoas devem vê-la.** Blocos em `paapeos_app::screens`;
   todo front end os desenha sem mudança. Botões são `Command`s que os front
   ends enviam para `POST /api/v1/commands`.
10. **Textos, documentação, changelog.** Todo texto que uma pessoa lê em
    `locales/en.toml`, `es.toml` e `pt.toml`; um tutorial, um guia prático e
    a referência; uma entrada no `CHANGELOG.md`.
11. **Teste de ponta a ponta, se atravessa processos.** `crates/paaped/tests/`
    sobe o servidor de verdade. *Exemplo:* `crates/paaped/tests/comms_end_to_end.rs`.

## As proteções que avisam o que você esqueceu

Você não precisa decorar a lista: testes falham quando falta uma peça.

| Você esqueceu | O que falha |
|---|---|
| A linha da rota em `docs/reference/api.md` | `paapeos-web` `tests/api_reference.rs` |
| Um comando da CLI para a rota, ou sua documentação | `paapeos-cli` `tests/parity.rs` |
| A linha da ferramenta MCP em `docs/reference/mcp.md` | `paapeos-web` `mcp::tests` |
| Um texto em uma das três línguas | o teste de i18n no `paapeos-core` |
| Um comentário de documentação num item público | `missing_docs = "deny"` em todo crate |
| Um link quebrado no rustdoc | `cargo doc` com `-D warnings` |
| A configuração de exemplo | `paaped` `settings::tests` |

Rode as quatro verificações antes de enviar (`AGENTS.md`): `cargo fmt`,
`clippy`, `test`, `doc`.

## Regras que você não pode quebrar

- Só Rust; nenhum nome de produto no núcleo; nada inventado; nada privado
  no repositório (`example.org`, `192.0.2.0/24`). Veja `AGENTS.md`.
- Uma ação é auditada antes de mudar qualquer coisa, e uma recusa também.
- Segredos são lidos de arquivos, guardados em tipos cujo `Debug` os
  esconde, e nunca chegam a um log, a uma resposta nem à auditoria.
- Uma funcionalidade nova vem desligada: um servidor sem a seção dela se
  comporta como antes.

## Leia a seguir

- [Arquitetura](architecture.md): o hexágono, uma requisição de ponta a ponta.
- [UI em blocos](ui-blocks.md) e a [referência de blocos](../reference/blocks.md).
- [Construir um app cliente](../how-to/build-a-client-app.pt-BR.md): Android, desktop, Windows, Linux.
- [Modelo de segurança](security.md).
- [Seu primeiro adaptador](../tutorials/first-adapter.md).
