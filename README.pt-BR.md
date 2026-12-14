# paapeOS

Um painel único para o homelab: aplicativos, infraestrutura, armazenamento, monitoramento, machine learning e o cofre de senhas, em um só lugar.

[English](README.md) · [Español](README.es.md)

O paapeOS não substitui as ferramentas que você já usa. Ele lê essas ferramentas (Prometheus, Alertmanager, Gatus, Kubernetes, Longhorn, Vaultwarden, qualquer servidor de modelos compatível com a API da OpenAI, Hugging Face) e mostra um retrato único.

- **Nada é inventado.** Todo número vem de um provedor. Módulo sem provedor aparece como "não configurado"; se o provedor falha, o erro aparece.
- **Agnóstico.** Nada de uma rede específica está no código. Tudo fica em um arquivo de configuração, e todo provedor é opcional.
- **Primeiro lê; só age quando permitido.** Nunca lê segredos. A única ação, reiniciar uma carga de trabalho, exige um token de operador, fica desligada até você listar os namespaces permitidos e cada tentativa vai para um registro de auditoria.
- **Um binário estático**, escrito em Rust. Um pequeno banco embutido próprio (auditoria, histórico de saúde), nenhum externo. Páginas geradas no servidor que se instalam no celular como app, sem framework e com um único service worker pequeno.
- **Inglês, espanhol e português**, escolhidos pelo navegador ou com um clique.

## Módulos

| Módulo | Mostra | Provedor |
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
| Machine learning | Modelos que você serve e publica | servidores compatíveis com OpenAI, Hugging Face |
| Cofre | Se o cofre de senhas responde | Vaultwarden |

Cada módulo é uma página e um endpoint JSON em `/api/v1/`.

## Como rodar

```sh
cp config.example.toml config.toml     # deixe só os provedores que você tem
paaped --config config.toml            # http://localhost:8080
```

Com container, Kubernetes ou systemd, e para atualizar: [docs/deploy.md](docs/deploy.md) (em inglês).

## No terminal

`paapeos` é a linha de comando e a interface de terminal, para Linux, macOS e Windows:

```sh
cargo install --path crates/paapeos-cli
paapeos login --url https://paapeos.homelab.example
paapeos status --lang pt
paapeos tui
```

Veja [docs/cli.md](docs/cli.md) (em inglês).

## Licença

Apache-2.0.
