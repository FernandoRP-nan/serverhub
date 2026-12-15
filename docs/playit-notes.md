# Notas de investigación: playit.gg

Fuente: código de `playit-cloud/playit-agent` (BSD-2-Clause) en la release v2.1.0 y llamadas de prueba a `api.playit.gg`.

## Agente (confianza alta)
- Desde la 2.0 el agente es un demonio (`playitd`) más una CLI/TUI que habla con él por IPC. No hay modo "headless con SECRET_KEY" como en la 0.x/1.x.
- Binarios de la release v2.1.0 que sirven como demonio sin ventana:
  - Linux x86_64: `playit-linux-amd64` (es el demonio; `--help` lista `--secret`, `--secret-path`, `--socket-path`, `-l/--log-path`).
  - Windows x86_64: `playitd-windows-x86_64-signed.exe` (subsistema consola; ServerHub lo lanza con CREATE_NO_WINDOW).
  - Evitar `playit-gui-*` (interfaz gráfica) y `playit-cli-*`/`playit-windows-*.exe` (TUI/CLI que arranca o instala un servicio).
- SHA-256 fijados en `scripts/fetch-playit.mjs` (coinciden con los `digest` de la release).
- Invocación usada: `playit --secret-path <fichero> --socket-path <socket propio>`. El fichero lleva solo la clave en hexadecimal (0600). `--secret` en la línea de comandos se descartó porque la clave sería visible en la lista de procesos. El socket propio evita chocar con un `playitd` ya instalado.
- Log: sin `--log-path` escribe a stderr con formato `tracing`. Líneas útiles: `playit connected; tunnels loaded ... tunnel_count=N pending_tunnel_count=N disabled_tunnel_count=N` (listo), `playit tunnel state updated` (cambios), `configured agent secret is no longer valid`, `failed to start playit agent`, `playit agent stopped unexpectedly`, `agent disabled because the account is over the agent limit`. ServerHub las interpreta en `tunnel/agent.rs`.
- Cierre: SIGTERM en Linux (apaga con limpieza); en Windows `taskkill /T` y, al salir de ServerHub, `/F`.

## Vinculación (confianza alta; probada contra la API sin cuenta)
API HTTP: todo es `POST` con JSON a `https://api.playit.gg<ruta>`; respuesta `{"status":"success|fail|error","data":...}`. Autenticación con `Authorization: Agent-Key <secreto>`.
1. Código: 5 bytes aleatorios en hexadecimal (`playit claim generate`).
2. `POST /claim/setup {"code","agent_type":"self-managed","version"}` -> `"WaitingForUserVisit" | "WaitingForUser" | "UserAccepted" | "UserRejected"` (sin autenticación; comprobado: devuelve `WaitingForUserVisit`).
3. El usuario abre `https://playit.gg/claim/<código>` e inicia sesión / acepta.
4. `POST /claim/exchange {"code"}` -> `{"secret_key": "<hex>"}` (mientras no esté aceptado devuelve `fail`, p. ej. `NotAccepted`). La CLI repite `setup` + `exchange` cada pocos segundos.
`self-managed` es el tipo de la CLI (`claim exchange`): el agente no se reasigna desde el panel y los túneles se crean por API con su `agent_id`.

## Túnel (confianza media: formas tomadas del código; no se creó ninguno)
- No existe un tipo "Project Zomboid" en el enum `TunnelType` del cliente (aunque la guía web de playit lo menciona). Se usa un túnel UDP personalizado de 2 puertos: `POST /v1/tunnels/create`
  `{"ports":{"type":"custom-udp","details":2},"origin":{"type":"agent","data":{"agent_id":"<id>","config":{"fields":[{"name":"local_ip","value":"127.0.0.1"}]}}},"enabled":true,"alloc":null,"name":"serverhub-<grupo>","firewall_id":null}` -> `{"id":"<uuid>"}`.
- `agent_id` sale de `POST /v1/agents/rundata` (con la clave del agente).
- Asignación: `POST /v1/tunnels/list {}` -> `tunnels[].public_allocations[]` con `{"type":"PortAllocation","details":{"ip","port","port_count","ip_hostname","auto_domain",...}}` y `connect_addresses`. La IP/puerto pueden tardar unos segundos (`offline_reasons`, `port_allocation_requests` con `Pending | RanOutOfPorts | AccountPortLimitReached`).
- Semántica del origen: `local_ip` es local al PC que ejecuta el agente. Si no se indica `local_port`, el agente reenvía el puerto público P a `local_ip:P` y el segundo puerto a P+1. Por eso ServerHub pone `DefaultPort=P` y `UDPPort=P+1` en el `.ini` (la guía de playit exige que coincidan con los puertos del túnel).
- El túnel está ligado a la clave del agente, no al PC: la misma clave puede ejecutarse en otro PC (de uno en uno) y el túnel "sigue" al agente que esté conectado. Eso permite que cualquiera del grupo aloje. Dos agentes a la vez con la misma clave no están soportados; ServerHub solo lo lanza a quien tiene el bloqueo.
- Reutilización: se busca un túnel UDP con 2+ puertos llamado `serverhub-<grupo>` (o el id guardado) antes de crear otro.

## Plan gratuito (confianza baja)
- Fuentes públicas dicen que el plan gratuito incluye túneles UDP y unos 4 túneles/puertos por tipo, y que hay reportes de "ran out of available ports in the selected region" y de límites a veces distintos. No se pudo verificar en una cuenta real.
- Por eso ServerHub muestra literalmente el error de la API (`RequiresPlayitPremium`, `RequiresVerifiedAccount`, `AccountPortLimitReached`, `RanOutOfPorts`…) traducido, y nunca rompe el alojamiento directo.
- Cuentas "guest" o con correo sin verificar pueden no poder crear túneles (`RequiresVerifiedAccount`).

## Riesgos abiertos
- Forma exacta del `config` del origen para `custom-udp` (se envía solo `local_ip`; si la API responde `InvalidTunnelConfig` se reintenta con `local_port` y `proxy_protocol` vacíos).
- Los clientes de Project Zomboid deben desmarcar «Usar relé de Steam».
- La clave del agente vive en el bucket del grupo (`tunnel.json`) y en las invitaciones: cualquiera con acceso al grupo puede usar el túnel.
