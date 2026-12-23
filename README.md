# ServerHub

Gestor de servidores de juegos de escritorio (Windows y Linux), hecho con Tauri 2 y Svelte 5. Soporta **Project Zomboid**, **Minecraft** (Java, Bedrock y mixto con Geyser/Floodgate) **Terraria** (normal y tModLoader), **Valheim**, **Palworld**, **Satisfactory** y **7 Days to Die**, y está pensado para añadir más juegos.

## Qué hace

- Instala, actualiza y repara servidores dedicados con SteamCMD (Project Zomboid, Valheim, Palworld, Satisfactory, 7 Days to Die) o descargándolos de la fuente oficial (Minecraft, Terraria).
- Inicia y detiene servidores, con consola en vivo, registro persistente y detección de caídas.
- **Editor visual de configuración** con pestañas Servidor y Mundo: campos con descripción, valores por defecto, listas y validación, sin tocar los archivos `.ini` ni `.lua` a mano.
- **Memoria RAM por PC**: cada equipo elige cuánta RAM usa el servidor; se lanza Java directamente.
- **Importar** un mundo o servidor que ya tenías (carpeta o `.zip`) de Minecraft Java/Bedrock, Terraria o Zomboid, sin tocar el original.
- Varias instancias, clonado, ramas de versión y bandeja del sistema (los servidores siguen vivos al cerrar la ventana).
- **Modo amigos**: comparte un servidor con tus amigos. El mundo se sincroniza entre PCs con la **Nube del grupo** (S3 / Cloudflare R2, recomendado) o con Syncthing (incluido en la app), y solo una persona a la vez actúa como anfitrión.
- **Lista de miembros** con presencia en la nube del grupo y tarjeta **Cómo unirse** con IP, puerto y contraseña del servidor para tus amigos.
- Actualización automática de la propia app desde GitHub Releases.

## Instalación para amigos (Windows)

1. Descarga `ServerHub_x.y.z_x64-setup.exe` desde la sección [Releases](../../releases/latest).
2. Al ejecutarlo, Windows SmartScreen avisará porque el instalador no está firmado con un certificado de pago: pulsa **Más información → Ejecutar de todas formas**.
3. Abre ServerHub, pulsa **Unirse con código** y pega el código que te pasó tu amigo.
4. Espera a que se reciba el mundo y pulsa **Iniciar** cuando te toque ser anfitrión.

En Linux hay `.AppImage` y `.deb` en la misma página.

## Apagado automático y manual

En la pestaña **Apagado** de cada servidor:

- **Apagar si no hay nadie:** tras N minutos sin jugadores (30 por defecto) se detiene el servidor, o el servidor y la PC. Un aviso de 60 s permite cancelar y un jugador que entra lo cancela. Cuenta jugadores con el comando `players` de Project Zomboid; si no se puede leer el recuento, nunca apaga.
- **Acciones:** detener el servidor, reiniciarlo, o detenerlo y apagar / suspender / hibernar la PC. Antes de cada una hay un aviso (notificación y mensaje en el juego) y se puede cancelar.
- **Apagar ahora:** cuenta atrás de 10 s.
- **Programado y límites:** apagado diario a una hora, franja protegida sin apagado por inactividad, y tiempo máximo encendido.
- **Permitir que otros lo apaguen** (grupos con Nube): dos interruptores de consentimiento, uno para detener/reiniciar el servidor y otro para apagar/suspender/hibernar la PC. Con ellos activos, los demás miembros ven «Pedir…» en su pestaña Apagado cuando tú alojas; recibes 30 s de aviso y puedes cancelar.
- **Wake-on-LAN:** «Despertar» envía un paquete mágico a una PC de tu misma red (por su MAC). No funciona por internet.
- Antes de apagar la PC se espera a que el mundo esté guardado y subido a la nube; si la subida falla, la PC no se apaga.

## Control desde el celular

Engranaje ⚙ → **Control desde el celular…** (desactivado de fábrica). ServerHub sirve una página en el puerto 8787 (configurable) de tu red local:

- Abres el enlace que muestra la ventana (lleva el código de acceso) en el navegador del celular. Ves cada servidor, su estado, los jugadores y quién ha entrado en la sesión, y puedes **encender, reiniciar y apagar**. Detener y reiniciar avisan 30 s a los jugadores (3 s si no hay nadie) y se pueden cancelar.
- **Seguridad:** código aleatorio de 32 caracteres exigido en cada petición, bloqueo de 5 min tras 5 códigos erróneos, y solo responde a direcciones privadas (Wi‑Fi, VPN). «Generar un código nuevo» invalida el anterior. Apagar/suspender/hibernar la PC es un permiso aparte y también viene apagado.
- **Límites:** HTTP sin cifrar, pensado para tu Wi‑Fi de casa. Fuera de casa usa una VPN (Tailscale, WireGuard); no abras el puerto en el router. La PC y ServerHub deben estar encendidos, así que esta función no enciende una PC apagada (para eso está Wake‑on‑LAN en la pestaña Apagado, solo en la misma red).

## Cómo funciona el traspaso de anfitrión

- Mientras alguien tiene el servidor encendido, es el anfitrión y el resto ve «Lo tiene prendido X».
- Al detener el servidor, ServerHub sincroniza el mundo con tus amigos y libera el turno.
- **Deja la PC encendida hasta que ServerHub diga «Ya puedes apagar la PC»**: ese aviso confirma que el mundo ya está en manos de tus amigos. Si apagas antes, el siguiente anfitrión podría no tener tu progreso.
- Si un anfitrión desaparece sin detener el servidor, el bloqueo se considera abandonado tras 3 minutos sin latido (salvo que su PC siga conectada por Syncthing); arrancar entonces pide confirmación.

## Nube del grupo (recomendado)

Además de Syncthing, un grupo puede usar **un almacenamiento en la nube compatible con S3** (Cloudflare R2, Backblaze B2 o cualquier S3) como fuente de verdad del mundo. Así el mundo siempre está disponible aunque nadie tenga el PC encendido, y el bloqueo de «quién hospeda» es atómico.

- Al **iniciar**, ServerHub reserva el servidor en la nube (si otro lo tiene prendido verás «Lo tiene prendido X desde HH:MM»), descarga solo lo que cambió desde tu última versión y arranca.
- Mientras corre, late cada 60 s. Al **detener**, sube solo los cambios (empaquetados en bloques de ~32 MB, no un objeto por archivo), publica la versión nueva y libera el turno. **Espera a «Ya puedes apagar la PC».** Si falla la red, el servidor sigue reservado a tu nombre, se reintenta solo y aparece «Reintentar». Al salir de la app o actualizarla, ServerHub espera a que termine la subida.
- Si un anfitrión desaparece, pasados 3 minutos sin latido se puede tomar su lugar (pide confirmación).
- La nube guarda las **últimas 5 versiones**; en la pestaña Amigos puedes **restaurar una versión anterior** (pasa a ser la más nueva). Los bloques sin uso se borran solos.
- Las credenciales se guardan en `config.json` (permisos 0600). El **código de invitación `SH2-…` contiene el acceso a la nube**: pásalo solo a gente de confianza. Quien lo pegue no necesita Syncthing; su primer «Iniciar» descarga el mundo. Los códigos `SH1-…` (Syncthing) siguen funcionando. Un dueño puede pasar un grupo de Syncthing a la nube desde la pestaña Amigos.

### Crear tu nube gratis en Cloudflare R2

El plan gratuito de R2 (10 GB, 1 millón de operaciones al mes) sobra para un mundo de Project Zomboid.

1. Crea una cuenta en <https://dash.cloudflare.com> (pide una tarjeta para verificar; el plan gratuito no cobra).
2. En el panel entra en **R2 Object Storage** y actívalo.
3. **Create bucket** con el nombre `serverhub`.
4. En R2, **Manage API tokens** → **Create API token**.
5. Permisos **Object Read & Write**, limitado **solo al bucket `serverhub`**.
6. Copia el **Access Key ID** y el **Secret Access Key** (el secreto solo se muestra una vez).
7. Copia tu **Account ID** (página principal de R2).
8. En ServerHub: *Compartir con amigos* → **Nube** → pega Account ID, bucket, Access Key ID y Secret → **Probar conexión** → **Compartir y subir mundo**.

Para Backblaze B2 o S3 propio elige ese proveedor y escribe el endpoint (por ejemplo `https://s3.us-west-004.backblazeb2.com`), el bucket y la clave. «Probar conexión» comprueba escritura, lectura, lectura por rango, borrado y escrituras condicionales; si el almacén no las admite se usa un bloqueo no atómico con aviso.

## Túnel (playit.gg)

Si algún amigo tiene CGNAT o doble router, nadie puede entrar cuando él aloja. El **túnel integrado** lo resuelve: todos entran por una dirección fija (`IP:puerto`) sin abrir puertos ni tocar el router, aloje quien aloje.

**Configuración (una sola vez, solo quien creó el grupo):**
1. Pestaña Amigos → tarjeta «Túnel (playit.gg)» → **Vincular con playit**.
2. Se abre playit.gg en el navegador: crea una cuenta gratuita (verifica el correo) o inicia sesión y acepta la vinculación.
3. ServerHub crea el túnel (2 puertos UDP), ajusta `DefaultPort` y `UDPPort` del servidor a esos puertos y comparte el túnel con el grupo. Los amigos que ya están lo reciben solos; los nuevos lo traen en su código de invitación.

**Para jugar:** en Project Zomboid → Unirse → añadir servidor → IP y puerto de «Dirección del grupo» → **desmarca «Usar relé de Steam»**.

- La opción «Conexión» (Automática / Directa / Túnel) se elige por PC. «Automática» usa el túnel si el grupo lo tiene. Con túnel no hace falta permitir el Firewall ni abrir puertos.
- El agente de playit se ejecuta solo en el PC que aloja, mientras el servidor corre, y se cierra al detenerlo.
- La clave de playit se guarda en `config.json` (0600) y en la nube del grupo (`tunnel.json`) y en los códigos de invitación: pasa los códigos solo a gente de confianza.
- El plan gratuito de playit puede tener límites; si la creación falla, ServerHub muestra el motivo exacto y el modo directo sigue funcionando. Detalles técnicos en `docs/playit-notes.md`.

## Añadir un juego nuevo

Cada juego es un proveedor que implementa el trait `GameProvider` en [`src-tauri/src/providers/mod.rs`](src-tauri/src/providers/mod.rs). Mira [`zomboid.rs`](src-tauri/src/providers/zomboid.rs) como ejemplo y registra el nuevo proveedor en `Registry::new()`.

## Compilar desde el código

Requisitos: Node 22, pnpm, Rust estable y, en Linux, `libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf`.

```sh
pnpm install
pnpm tauri dev              # desarrollo
pnpm tauri build            # instaladores
cargo test --manifest-path src-tauri/Cargo.toml
pnpm check
```

`pnpm tauri build` descarga el binario de Syncthing (versión fijada y verificada por SHA-256) antes de compilar. Para que las actualizaciones automáticas funcionen en tus propios builds hace falta tu propia clave: `pnpm tauri signer generate`, la clave pública en `tauri.conf.json` y la privada en las variables `TAURI_SIGNING_PRIVATE_KEY(_PASSWORD)`.

## Publicar una versión

```sh
node scripts/bump-version.mjs 0.3.0   # sincroniza package.json, Cargo.toml y tauri.conf.json
git commit -am "v0.3.0" && git tag v0.3.0 && git push --follow-tags
```

El flujo `release.yml` compila para Windows y Linux, firma y publica la release con `latest.json`.

## Licencia

[MIT](LICENSE)
