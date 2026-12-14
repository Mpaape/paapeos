# paapeOS

Un único panel para el homelab: aplicaciones, infraestructura, almacenamiento, monitoreo, aprendizaje automático y la bóveda de contraseñas, en un solo lugar.

[English](README.md) · [Português](README.pt-BR.md)

paapeOS no reemplaza las herramientas que ya usas. Las lee (Prometheus, Alertmanager, Gatus, Kubernetes, Longhorn, Vaultwarden, cualquier servidor de modelos compatible con la API de OpenAI, Hugging Face) y muestra una imagen única.

- **Nada es inventado.** Cada número viene de un proveedor. Un módulo sin proveedor dice "sin configurar"; si el proveedor falla, se muestra el error.
- **Agnóstico.** Nada de una red concreta está en el código. Todo vive en un archivo de configuración y cada proveedor es opcional.
- **Primero lee; actúa solo si se permite.** Nunca lee secretos. La única acción, reiniciar una carga de trabajo, necesita un token de operador, está apagada hasta que listes los namespaces permitidos y cada intento queda en un registro de auditoría.
- **Un binario estático**, escrito en Rust. Una pequeña base de datos embebida propia (auditoría, historial de salud), ninguna externa. Páginas generadas en el servidor que se instalan en el teléfono como app, sin framework y con un único service worker pequeño.
- **Inglés, español y portugués**, elegidos por el navegador o con un clic.

## Módulos

| Módulo | Muestra | Proveedor |
|---|---|---|
| Resumen | Salud general y lo que requiere atención | todos los siguientes |
| Aplicaciones | Todas las apps web y si responden | archivo de configuración, Ingress de Kubernetes |
| Multimedia | Bibliotecas, lo que se está reproduciendo, descargas, lo que falta, pedidos pendientes | Plex, Sonarr, Radarr, qBittorrent, Overseerr/Jellyseerr/Seerr |
| Código | Repositorios | Forgejo, Gitea |
| Agentes | Tus agentes de IA y la carga que ejecuta cada uno | archivo de configuración, Kubernetes |
| Infraestructura | Máquinas, nodos del clúster, cargas de trabajo (DaemonSets incluidos), tareas programadas y ejecuciones fallidas | Prometheus (node_exporter), Kubernetes |
| Almacenamiento | Sistemas de archivos, pools ZFS, salud SMART de los discos, reclamaciones de almacenamiento (PVC), volúmenes replicados | Prometheus (node_exporter, zfs_exporter, smartctl_exporter), Kubernetes, Longhorn |
| Red | Cada nombre, tal como lo resuelve cada servidor DNS; direcciones de balanceador y rutas de entrada | cliente DNS integrado, Kubernetes |
| Monitoreo | Alertas activas, comprobaciones de salud | Alertmanager, Gatus |
| Aprendizaje automático | Modelos que sirves y publicas | servidores compatibles con OpenAI, Hugging Face |
| Bóveda | Si la bóveda de contraseñas responde | Vaultwarden |

Cada módulo es una página y un endpoint JSON en `/api/v1/`.

## Cómo ejecutarlo

```sh
cp config.example.toml config.toml     # deja solo los proveedores que tengas
paaped --config config.toml            # http://localhost:8080
```

Con contenedor, Kubernetes o systemd, y para actualizar: [docs/deploy.md](docs/deploy.md) (en inglés).

## Desde la terminal

`paapeos` es la línea de comandos y la interfaz de terminal, para Linux, macOS y Windows:

```sh
cargo install --path crates/paapeos-cli
paapeos login --url https://paapeos.homelab.example
paapeos status --lang es
paapeos tui
```

Vea [docs/cli.md](docs/cli.md) (en inglés).

## Licencia

Apache-2.0.
