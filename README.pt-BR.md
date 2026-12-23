# paapeOS

O paapeOS é uma plataforma modular de aplicativos, serviços e infraestrutura que você pode hospedar. O portal reúne as ferramentas do dia a dia e a gestão do ambiente, com acesso definido por pessoa.

[English](README.md) · [Español](README.es.md)

Um serviço pode usar um aplicativo pronto, uma implementação sua ou ambos. Você pode, por exemplo, manter a biblioteca de mídia no Plex e criar sua própria interface para navegar por ela. Comece com um link, conecte um adaptador ou integre um aplicativo independente por [manifesto](docs/reference/app-manifest.md).

- **Nada é inventado.** Todo número vem de um serviço. Módulo sem serviço aparece como "não configurado"; se o serviço falha, o erro aparece.
- **Agnóstico.** Nada de uma rede específica está no código. Tudo fica em um arquivo de configuração, e todo serviço é opcional.
- **As permissões limitam as ações.** Operações administrativas como reiniciar uma carga de trabalho exigem um operador e ficam registradas em auditoria. Um dispositivo pode receber uma permissão específica, como pedir um título.
- **Um binário estático**, escrito em Rust. Um pequeno banco embutido próprio (auditoria, histórico de saúde), nenhum externo. Páginas geradas no servidor que se instalam no celular como app, sem framework e com um único service worker pequeno.
- **Os clientes compartilham uma API JSON.** Portal, terminal, celular e TV podem apresentar as funções adequadas ao aparelho e à pessoa conectada.
- **Inglês, espanhol e português**, escolhidos pelo navegador ou com um clique.

## Módulos

| Módulo | Mostra | Serviços |
|---|---|---|
| Visão geral | Saúde geral e o que precisa de atenção | todos os abaixo |
| Aplicativos | Todos os apps web e se respondem | arquivo de configuração, Ingress do Kubernetes |
| Mídia | Bibliotecas, o que está tocando, downloads, o que falta, pedidos pendentes, indexadores, legendas faltando | Plex, Jellyfin, Sonarr, Radarr, qBittorrent, Overseerr/Jellyseerr/Seerr, Prowlarr, Bazarr |
| Código | Repositórios | Forgejo, Gitea |
| Agentes | Seus agentes de IA e a carga que roda cada um | arquivo de configuração, Kubernetes |
| Infraestrutura | Máquinas, nós do cluster, cargas de trabalho (DaemonSets inclusive), tarefas agendadas e execuções com falha | Prometheus (node_exporter), Kubernetes, Proxmox VE (somente leitura), libvirt, TrueNAS, uma lista de máquinas |
| Armazenamento | Sistemas de arquivos, pools ZFS, saúde SMART dos discos, pedidos de armazenamento (PVCs), volumes replicados | Prometheus (node_exporter, zfs_exporter, smartctl_exporter), Kubernetes, Longhorn, TrueNAS |
| Rede | Filtragem DNS com suas listas (pausa, registros locais, permitir e bloquear); acessos de fora e seus dispositivos (cadastro uma vez, remoção); o que um firewall deixa aberto, somente leitura; concessões DHCP e certificados que terminam logo; cada nome, como cada servidor DNS resolve; endereços de balanceador e rotas de entrada | AdGuard Home, Pi-hole 6, Headscale, wg-easy 15, Tailscale (somente leitura), OPNsense, cliente DNS embutido, Kubernetes |
| Conectividade | Portas e verificações de saúde da rede sondadas pelo paapeOS, banda por interface, resultados de testes de velocidade | `[[networking.ports]]`, `[[networking.health]]`, Prometheus, Speedtest Tracker |
| Monitoramento | Alertas disparando, verificações de saúde | Alertmanager, Gatus, Uptime Kuma, TrueNAS |
| Machine learning | Modelos que você serve e publica | servidores compatíveis com OpenAI, hubs compatíveis com Hugging Face, Hangar |
| Cofre | Se o cofre de senhas responde | Vaultwarden |
| Serviços | O mapa de serviços: cada serviço registrado, o que alimenta e se responde, com o histórico de saúde | o arquivo de configuração |
| Pool | Máquinas que entraram na pool para rodar tarefas, com carga atual e capacidade livre; tarefas, e por que cada uma roda onde roda | `paapeos-agent` em qualquer máquina, nós do Kubernetes |

Cada módulo é uma página, um endpoint JSON em `/api/v1/`, uma tela em blocos genéricos em `/api/v1/ui/{module}` e uma ferramenta MCP. As máquinas em si, como você as descreve em `[[inventory]]`, ficam em `/api/v1/inventory`.

## Início rápido

```sh
cp config.example.toml config.toml     # deixe só os serviços que você tem
paaped --config config.toml --check    # valida o arquivo
paaped --config config.toml            # http://localhost:8080
```

Passo a passo com [Docker Compose](docs/tutorials/first-deploy-compose.md) ou [Kubernetes](docs/tutorials/first-deploy-kubernetes.md); também [systemd](docs/how-to/run-with-systemd.md) e [instalação sem registro de imagens](docs/how-to/install-offline.md). A documentação está em inglês.

## Instalação

Cada [release](https://github.com/Mpaape/paapeos/releases/latest) traz programas estáticos, pacotes Debian e RPM e uma imagem de contêiner, todos listados num `SHA256SUMS` assinado. Uma máquina entra no pool com uma linha da página de inscrição. No macOS e no Linux, o Homebrew instala a partir deste repositório:

```sh
brew tap mpaape/paapeos https://github.com/Mpaape/paapeos
brew trust mpaape/paapeos
brew install mpaape/paapeos/paapeos mpaape/paapeos/paapeos-agent
```

Todas as formas de instalar, por sistema, e o que ainda falta: [instalar o paapeOS](docs/reference/install.md) (em inglês).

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

## Pool de máquinas

Qualquer máquina (Linux, macOS ou Windows, qualquer arquitetura, com ou sem GPU) entra na pool rodando um único programa, o `paapeos-agent`, que só abre conexão para o servidor. Uma tarefa diz do que precisa (processadores, memória, arquitetura, GPUs, rótulos) e nunca nomeia uma máquina: o agendador escolhe uma e mostra por quê. Desligada por padrão.

```sh
paapeos pool enroll                                   # um token de uso único e a linha para rodar na máquina
paapeos tasks run --profile builds --cpu 4 --memory 8G -f -- cargo test --locked
```

Comece por [adicionar uma máquina à pool](docs/tutorials/add-a-machine-to-the-pool.md); depois [inscrever uma máquina](docs/how-to/enroll-a-machine.md), [rodar uma tarefa](docs/how-to/run-a-task.md) e [como o agendador decide](docs/explanation/pool-and-scheduler.md).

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
