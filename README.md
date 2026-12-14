# ServerHub

Gestor de servidores de juegos de escritorio (Windows y Linux), hecho con Tauri 2 y Svelte 5. Hoy soporta **Project Zomboid**, y está pensado para añadir más juegos.

## Qué hace

- Instala, actualiza y repara servidores dedicados con SteamCMD.
- Inicia y detiene servidores, con consola en vivo, registro persistente y detección de caídas.
- Edita la configuración (ajustes, archivos `.ini`, sandbox) desde la propia app.
- Varias instancias, clonado, ramas de versión y bandeja del sistema (los servidores siguen vivos al cerrar la ventana).
- **Modo amigos**: comparte un servidor con tus amigos. El mundo se sincroniza entre PCs con Syncthing (incluido en la app) y solo una persona a la vez actúa como anfitrión.
- Actualización automática de la propia app desde GitHub Releases.

## Instalación para amigos (Windows)

1. Descarga `ServerHub_x.y.z_x64-setup.exe` desde la sección [Releases](../../releases/latest).
2. Al ejecutarlo, Windows SmartScreen avisará porque el instalador no está firmado con un certificado de pago: pulsa **Más información → Ejecutar de todas formas**.
3. Abre ServerHub, pulsa **Unirse con código** y pega el código que te pasó tu amigo.
4. Espera a que se reciba el mundo y pulsa **Iniciar** cuando te toque ser anfitrión.

En Linux hay `.AppImage` y `.deb` en la misma página.

## Cómo funciona el traspaso de anfitrión

- Mientras alguien tiene el servidor encendido, es el anfitrión y el resto ve «Lo tiene prendido X».
- Al detener el servidor, ServerHub sincroniza el mundo con tus amigos y libera el turno.
- **Deja la PC encendida hasta que ServerHub diga «Ya puedes apagar la PC»**: ese aviso confirma que el mundo ya está en manos de tus amigos. Si apagas antes, el siguiente anfitrión podría no tener tu progreso.
- Si un anfitrión desaparece sin detener el servidor, el bloqueo se considera abandonado tras 3 minutos sin latido (salvo que su PC siga conectada por Syncthing); arrancar entonces pide confirmación.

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
node scripts/bump-version.mjs 0.2.0   # sincroniza package.json, Cargo.toml y tauri.conf.json
git commit -am "v0.2.0" && git tag v0.2.0 && git push --follow-tags
```

El flujo `release.yml` compila para Windows y Linux, firma y publica la release con `latest.json`.

## Licencia

[MIT](LICENSE)
