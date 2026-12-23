# paapeOS

paapeOS es una plataforma modular de aplicaciones, servicios e infraestructura que puedes alojar en tu propio entorno. El portal reúne las herramientas de uso diario y la gestión del entorno, con acceso definido para cada persona.

[English](README.md) · [Português](README.pt-BR.md)

Un servicio puede usar una aplicación existente, una implementación propia o ambas. Por ejemplo, puedes mantener tu biblioteca multimedia en Plex y crear tu propia interfaz para explorarla. Empieza con un enlace, conecta un adaptador o integra una aplicación independiente mediante un [manifiesto](docs/reference/app-manifest.md).

- **Nada es inventado.** Cada número viene de un servicio. Un módulo sin servicio dice "sin configurar"; si el servicio falla, se muestra el error.
- **Agnóstico.** Nada de una red concreta está en el código. Todo vive en un archivo de configuración y cada servicio es opcional.
- **Los permisos limitan las acciones.** Las operaciones administrativas como reiniciar una carga de trabajo requieren un operador y quedan registradas en la auditoría. Un dispositivo puede recibir un permiso específico, como solicitar un título.
- **Un binario estático**, escrito en Rust. Una pequeña base de datos embebida propia (auditoría, historial de salud), ninguna externa. Páginas generadas en el servidor que se instalan en el teléfono como app, sin framework y con un único service worker pequeño.
- **Los clientes comparten una API JSON.** El portal, la terminal, el teléfono y el televisor pueden presentar las funciones adecuadas para cada dispositivo y persona.
- **Inglés, español y portugués**, elegidos por el navegador o con un clic.

## Módulos

| Módulo | Muestra | Servicios |
|---|---|---|
| Resumen | Salud general y lo que necesita atención | todos los de abajo |
| Aplicaciones | Cada app web y si responde | archivo de configuración, Ingress de Kubernetes |
| Medios | Bibliotecas, lo que se reproduce, descargas, lo que falta, solicitudes pendientes, indexadores, subtítulos que faltan | Plex, Jellyfin, Sonarr, Radarr, qBittorrent, Overseerr/Jellyseerr/Seerr, Prowlarr, Bazarr |
| Código | Repositorios | Forgejo, Gitea |
| Agentes | Tus agentes de IA y la carga que ejecuta cada uno | archivo de configuración, Kubernetes |
| Infraestructura | Máquinas, nodos del clúster, cargas de trabajo (DaemonSets incluidos), tareas programadas y ejecuciones fallidas | Prometheus (node_exporter), Kubernetes, Proxmox VE (solo lectura), libvirt, TrueNAS, una lista de máquinas |
| Almacenamiento | Sistemas de archivos, pools ZFS, salud SMART de los discos, solicitudes de almacenamiento (PVCs), volúmenes replicados | Prometheus (node_exporter, zfs_exporter, smartctl_exporter), Kubernetes, Longhorn, TrueNAS |
| Red | Filtrado DNS con sus listas (pausa, registros locales, permitir y bloquear); accesos desde fuera y sus dispositivos (alta una vez, baja); lo que un cortafuegos deja abierto, solo lectura; préstamos DHCP y certificados que terminan pronto; cada nombre, como lo resuelve cada servidor DNS; direcciones de balanceadores y rutas de entrada | AdGuard Home, Pi-hole 6, Headscale, wg-easy 15, Tailscale (solo lectura), OPNsense, cliente DNS integrado, Kubernetes |
| Conectividad | Puertos y comprobaciones de salud de red sondeados por paapeOS, ancho de banda por interfaz, resultados de pruebas de velocidad | `[[networking.ports]]`, `[[networking.health]]`, Prometheus, Speedtest Tracker |
| Monitoreo | Alertas activas, comprobaciones de salud | Alertmanager, Gatus, Uptime Kuma, TrueNAS |
| Aprendizaje automático | Modelos que sirves y publicas | servidores compatibles con OpenAI, hubs compatibles con Hugging Face, Hangar |
| Bóveda | Si la bóveda de contraseñas responde | Vaultwarden |
| Servicios | El mapa de servicios: cada servicio registrado, lo que alimenta y si responde, con su historial de salud | el archivo de configuración |
| Pool | Máquinas que se unieron al pool para ejecutar tareas, con su carga actual y capacidad libre; tareas, y por qué cada una corre donde corre | `paapeos-agent` en cualquier máquina, nodos de Kubernetes |

Cada módulo es una página, un endpoint JSON en `/api/v1/`, una pantalla de bloques genéricos en `/api/v1/ui/{module}` y una herramienta MCP. Las máquinas, tal como las describes en `[[inventory]]`, están en `/api/v1/inventory`.

## Inicio rápido

```sh
cp config.example.toml config.toml     # deja solo los servicios que tienes
paaped --config config.toml --check    # valida el archivo
paaped --config config.toml            # http://localhost:8080
```

Paso a paso con [Docker Compose](docs/tutorials/first-deploy-compose.md) o [Kubernetes](docs/tutorials/first-deploy-kubernetes.md); también [systemd](docs/how-to/run-with-systemd.md) e [instalación sin registro de imágenes](docs/how-to/install-offline.md). La documentación está en inglés.

## Instalación

Cada [release](https://github.com/Mpaape/paapeos/releases/latest) trae programas estáticos, paquetes Debian y RPM y una imagen de contenedor, todos listados en un `SHA256SUMS` firmado. Una máquina entra en el pool con una línea de la página de inscripción. En macOS y Linux, Homebrew instala desde este repositorio:

```sh
brew tap mpaape/paapeos https://github.com/Mpaape/paapeos
brew trust mpaape/paapeos
brew install mpaape/paapeos/paapeos mpaape/paapeos/paapeos-agent
```

Todas las formas de instalar, por sistema, y lo que aún falta: [instalar paapeOS](docs/reference/install.md) (en inglés).

## Desde una terminal

`paapeos` es la línea de comandos y la interfaz de terminal, para Linux, macOS y Windows. Lee las mismas pantallas y el mismo JSON que las páginas web:

```sh
cargo install --path crates/paapeos-cli
paapeos login --url https://paapeos.homelab.example
paapeos status --lang es  # el resumen, en texto
paapeos infra --json      # la respuesta de la API JSON, para scripts y agentes
paapeos tui               # la interfaz interactiva
```

Consulta [cómo usarlo](docs/how-to/use-the-cli.md) y [todos los comandos](docs/reference/cli.md).

## Pool de máquinas

Cualquier máquina (Linux, macOS o Windows, cualquier arquitectura, con o sin GPU) se une al pool ejecutando un solo programa, `paapeos-agent`, que solo abre conexiones hacia el servidor. Una tarea dice lo que necesita (procesadores, memoria, arquitectura, GPU, etiquetas) y nunca nombra una máquina: el planificador elige una y muestra por qué. Apagado por defecto.

```sh
paapeos pool enroll                                   # un token de un solo uso y la línea para ejecutar en la máquina
paapeos tasks run --profile builds --cpu 4 --memory 8G -f -- cargo test --locked
```

Empieza por [añadir una máquina al pool](docs/tutorials/add-a-machine-to-the-pool.md); luego [inscribir una máquina](docs/how-to/enroll-a-machine.md), [ejecutar una tarea](docs/how-to/run-a-task.md) y [cómo decide el planificador](docs/explanation/pool-and-scheduler.md). La documentación está en inglés.

## Para agentes de IA

`GET /api/v1/context` es un documento Markdown con tus notas y el estado actual de cada módulo. `POST /mcp` ofrece cada módulo como herramienta del Model Context Protocol, además de un reinicio auditado para tokens de operador. Consulta [cómo conectar un agente](docs/how-to/connect-an-agent-mcp.md).

## Documentación

El [índice de la documentación](docs/README.md) se organiza en tutoriales, guías prácticas, referencia y explicación. Algunos puntos de partida:

- [Arquitectura](docs/explanation/architecture.md): las capas y dónde va cada cambio
- [Referencia de configuración](docs/reference/configuration.md): cada clave y su valor por defecto
- Referencias de la [API HTTP](docs/reference/api.md) y del [MCP](docs/reference/mcp.md)
- [Adaptadores](docs/reference/adapters.md): cada tipo de servicio, lo que lee y sus opciones
- [Modelo de seguridad](docs/explanation/security.md) y [registros de decisiones](docs/adr/README.md)
- [Changelog](CHANGELOG.md) y [roadmap](docs/roadmap.md)

## Estado

Por defecto la lectura funciona sin inicio de sesión (`[auth] mode = "open"`, con un aviso); `mode = "token"` cierra todo detrás de tokens de API y sesiones del navegador ([cómo](docs/how-to/enable-token-login.md)). Un teléfono puede seguir conectado tras un reinicio, y un dispositivo nuevo entra al ser aprobado desde otro ya conectado, sin escribir ningún token ([cómo](docs/how-to/sign-in-on-a-new-device.md)). Las acciones necesitan un token de operador y se auditan ([ADR 4](docs/adr/0004-actions-with-tokens-and-audit.md)). No expongas paapeOS a internet; consulta la [política de seguridad](SECURITY.md).

## Contribuir

Consulta [CONTRIBUTING.md](CONTRIBUTING.md) y el [código de conducta](CODE_OF_CONDUCT.md). Informa de vulnerabilidades de forma privada, como explica [SECURITY.md](SECURITY.md).

## Licencia

[Apache-2.0](LICENSE).
