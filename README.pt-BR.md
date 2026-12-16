# paapeOS

Um painel único para o homelab: aplicativos, infraestrutura, armazenamento, rede, monitoramento, mídia, código, modelos, agentes de IA e o cofre de senhas, em um só lugar, para pessoas, terminais e agentes de IA.

[English](README.md) · [Español](README.es.md)

O paapeOS não substitui as ferramentas que você já usa. Ele lê essas ferramentas (Prometheus, Alertmanager, Gatus, Kubernetes, Longhorn, Vaultwarden, Forgejo, Plex, Sonarr, Radarr, qBittorrent, Seerr, qualquer servidor de modelos compatível com a API da OpenAI, hubs compatíveis com o Hugging Face) e mostra um retrato único.

- **Nada é inventado.** Todo número vem de um serviço. Módulo sem serviço aparece como "não configurado"; se o serviço falha, o erro aparece.
- **Agnóstico.** Nada de uma rede específica está no código. Tudo fica em um arquivo de configuração, e todo serviço é opcional.
- **Primeiro lê; só age quando permitido.** Nunca lê segredos. A única ação, reiniciar uma carga de trabalho, exige um token de operador, fica desligada até você listar os namespaces permitidos e cada tentativa vai para um registro de auditoria.
- **Um binário estático**, escrito em Rust. Um pequeno banco embutido próprio (auditoria, histórico de saúde), nenhum externo. Páginas geradas no servidor que se instalam no celular como app, sem framework e com um único service worker pequeno.
- **Toda interface desenha as mesmas telas**: as páginas web, a linha de comando e interface de terminal `paapeos`, e qualquer outro cliente da API JSON.
- **Inglês, espanhol e português**, escolhidos pelo navegador ou com um clique.

## Módulos

| Módulo | Mostra | Serviços |
|---|---|---|
| Visão geral | Saúde geral e o que precisa de atenção | todos os abaixo |
| Aplicativos | Todos os apps web e se respondem | arquivo de configuração, Ingress do Kubernetes |
| Mídia | Bibliotecas, o que está tocando, downloads, o que falta, pedidos pendentes | Plex, Sonarr, Radarr, qBittorrent, Overseerr/Jellyseerr/Seerr |
| Código | Repositórios | Forgejo, Gitea |
| Agentes | Seus agentes de IA e a carga que roda cada um | arquivo de configuração, Kubernetes |
| Infraestrutura | Máquinas, nós do cluster, cargas de trabalho (DaemonSets inclusive), tarefas agendadas e execuções com falha | Prometheus (node_exporter), Kubernetes |
| Armazenamento | Sistemas de arquivos, pools ZFS, saúde SMART dos discos, pedidos de armazenamento (PVCs), volumes replicados | Prometheus (node_exporter, zfs_exporter, smartctl_exporter), Kubernetes, Longhorn |
| Rede | Cada nome, como cada servidor DNS resolve; endereços de balanceador e rotas de entrada | cliente DNS embutido, Kubernetes |
| Monitoramento | Alertas disparando, verificações de saúde | Alertmanager, Gatus |
| Machine learning | Modelos que você serve e publica | servidores compatíveis com OpenAI, hubs compatíveis com Hugging Face, Hangar |
| Cofre | Se o cofre de senhas responde | Vaultwarden |
| Serviços | O mapa de serviços: cada serviço registrado, o que alimenta e se responde, com o histórico de saúde | o arquivo de configuração |

Cada módulo é uma página, um endpoint JSON em `/api/v1/`, uma tela em blocos genéricos em `/api/v1/ui/{module}` e uma ferramenta MCP. As máquinas em si, como você as descreve em `[[inventory]]`, ficam em `/api/v1/inventory`.

## Início rápido

```sh
cp config.example.toml config.toml     # deixe só os serviços que você tem
paaped --config config.toml --check    # valida o arquivo
paaped --config config.toml            # http://localhost:8080
```

Passo a passo com [Docker Compose](docs/tutorials/first-deploy-compose.md) ou [Kubernetes](docs/tutorials/first-deploy-kubernetes.md); também [systemd](docs/how-to/run-with-systemd.md) e [instalação sem registro de imagens](docs/how-to/install-offline.md). A documentação está em inglês.

## No terminal

`paapeos` é a linha de comando e a interface de terminal, para Linux, macOS e Windows. Ele lê as mesmas telas e o mesmo JSON das páginas web:

```sh
cargo install --path crates/paapeos-cli
paapeos login --url https://paapeos.homelab.example
paapeos status --lang pt  # a visão geral, em texto
paapeos infra --json      # a resposta da API JSON, para scripts e agentes
paapeos tui               # a interface interativa
```

Veja [como usar](docs/how-to/use-the-cli.md) e [todos os comandos](docs/reference/cli.md).

## Para agentes de IA

`GET /api/v1/context` é um documento Markdown com as suas notas e o estado atual de cada módulo. `POST /mcp` oferece cada módulo como ferramenta do Model Context Protocol, além de um reinício auditado para tokens de operador. Veja [como conectar um agente](docs/how-to/connect-an-agent-mcp.md).

## Documentação

O [índice da documentação](docs/README.md) segue tutoriais, guias práticos, referência e explicação. Alguns pontos de partida:

- [Arquitetura](docs/explanation/architecture.md): as camadas e onde cada mudança entra
- [Referência de configuração](docs/reference/configuration.md): todas as chaves e seus padrões
- Referências da [API HTTP](docs/reference/api.md) e do [MCP](docs/reference/mcp.md)
- [Adaptadores](docs/reference/adapters.md): cada tipo de serviço, o que lê e suas opções
- [Modelo de segurança](docs/explanation/security.md) e [registros de decisão](docs/adr/README.md)
- [Changelog](CHANGELOG.md) e [roadmap](docs/roadmap.md)

## Estado

Por padrão a leitura funciona sem login (`[auth] mode = "open"`, com um aviso); `mode = "token"` fecha tudo atrás de tokens de API e sessões do navegador ([como](docs/how-to/enable-token-login.md)). Um celular pode continuar conectado depois de um reinício, e um dispositivo novo entra ao ser aprovado por outro já conectado, sem digitar token ([como](docs/how-to/sign-in-on-a-new-device.md)). Ações exigem token de operador e são auditadas ([ADR 4](docs/adr/0004-actions-with-tokens-and-audit.md)). Não exponha o paapeOS na internet; veja a [política de segurança](SECURITY.md).

## Contribuir

Veja [CONTRIBUTING.md](CONTRIBUTING.md) e o [código de conduta](CODE_OF_CONDUCT.md). Relate vulnerabilidades de forma privada, como explica o [SECURITY.md](SECURITY.md).

## Licença

[Apache-2.0](LICENSE).
