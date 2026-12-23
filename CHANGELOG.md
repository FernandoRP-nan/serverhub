# Cambios

## 0.17.1
- Con ventanas estrechas, la barra de pestañas del servidor se desplaza en horizontal y se llega a todas (antes la última quedaba cortada).
- La pestaña «Rendimiento» tiene el mismo margen que las demás.
- En «Versión», el botón de cambio de tipo muestra el nombre del tipo (p. ej. «Fabric (mods) · 1.21.4») y no su clave interna.

## 0.17.0
- **Plugins y mods sincronizados con el grupo:** en servidores compartidos, los `.jar` de `plugins/` y `mods/` (y los desactivados) viajan con el mundo, igual que sus configuraciones, para que cualquiera pueda alojar. Geyser y Floodgate no se sincronizan: ServerHub los instala en cada PC.
- **Exportar paquete para jugadores:** desde la pestaña Mods, un `.zip` con los mods activos y un LEEME con el cargador, la versión y los pasos (Fabric, Forge, NeoForge, tModLoader; en Zomboid, la lista del Workshop).
- **Buscador de mods y plugins** (Modrinth) dentro de la pestaña Mods: solo muestra lo compatible con la versión de Minecraft y el cargador del servidor, instala las dependencias obligatorias, comprueba la firma de la descarga y reemplaza la versión anterior del mismo mod.

## 0.16.0
- **Copias de seguridad en todos los juegos:** nueva pestaña «Copias». Guarda el mundo, la configuración y los plugins en un `.zip` por copia (carpeta de ServerHub, «Abrir carpeta» desde la pestaña).
  - **Automáticas** (activadas de fábrica): cada hora con el servidor encendido (configurable, 15 min a 12 h), y al detenerse o caerse. Si nada cambió no se repite. Se conservan las últimas 10 automáticas; las manuales nunca se borran solas.
  - **Restaurar en un clic** con el servidor detenido. Antes se guarda una copia del estado actual, así que también se puede deshacer la restauración.
  - **Copia previa** al actualizar, cambiar de versión (también la actualización al iniciar) y al añadir, quitar o desactivar mods. Se pueden desactivar por separado.
  - En servidores compartidos, tras restaurar hay que subir el mundo desde «Amigos» para que los demás reciban esa versión.
- **Reinicio automático si el servidor se cae** (activado de fábrica, 3 intentos): espera 15 s, 30 s, 60 s entre intentos y deja terminar la copia de la caída. Solo reinicia servidores que ya estaban en marcha (un fallo al arrancar no se repite) y nunca las paradas pedidas. El contador se reinicia si el servidor aguanta 10 min encendido o lo inicias tú. Se configura y cancela en la pestaña «Copias».

## 0.15.0
- **Cuatro juegos nuevos**, con SteamCMD: **Valheim**, **Palworld**, **Satisfactory** y **7 Days to Die**. Se crean desde «Nuevo servidor» como los demás, con editor de ajustes, consola, firewall, UPnP, copias en la Nube y modo amigos.
  - **Valheim:** nombre, contraseña (mínimo 5 caracteres), mundo, dificultad, lista pública y juego cruzado; listas de administradores, bloqueados y lista blanca. Admite el túnel de playit.gg. Se detiene con Ctrl+C (en Windows, cierre normal).
  - **Palworld:** editor visual de todas las opciones de `PalWorldSettings.ini` (experiencia, captura, PvP…). ServerHub activa RCON solo para este equipo y lo usa para guardar y cerrar sin perder el mundo, avisar a los jugadores y contarlos (apagado por inactividad). Admite el túnel de playit.gg. Cada servidor tiene su mundo; solo puede haber uno en marcha por instalación.
  - **Satisfactory:** jugadores máximos y puertos (7777 TCP/UDP y 8888 TCP). El mundo y la configuración se guardan en la carpeta del servidor. La contraseña de administrador y la partida se reclaman desde el «Server Manager» del juego. Además de al detenerlo, el juego guarda solo cada pocos minutos.
  - **7 Days to Die:** editor visual de `serverconfig.xml` (mapa, dificultad, luna de sangre…). Usa la consola telnet, solo local, para guardar y cerrar, avisar y contar jugadores. Puertos TCP 26900 y UDP 26900-26903.
- Nuevas piezas comunes: consola remota (RCON y telnet) para juegos que no leen comandos por la consola, y puertos adicionales en el firewall y el router.
- Nota: estos cuatro juegos se probaron con pruebas automáticas y servidores simulados; los textos de «listo» y los argumentos de arranque siguen la documentación oficial de cada juego.

- **Control desde el celular:** engranaje ⚙ → «Control desde el celular…». ServerHub sirve una página en tu red local; desde el navegador del celular ves tus servidores, cuántos jugadores hay y quién ha entrado en la sesión, y puedes encender, reiniciar y apagar.
  - **Desactivado de fábrica.** Al activarlo se crea un código de acceso aleatorio; sin él la API no responde. «Generar un código nuevo» invalida el anterior al instante.
  - Solo atiende a equipos de redes privadas (Wi‑Fi de casa o VPN como Tailscale), nunca a internet abierto aunque se abra el puerto en el router. Tras 5 códigos erróneos bloquea esa dirección 5 minutos.
  - Apagar, suspender o hibernar la PC es un permiso aparte, también desactivado. Detener y reiniciar avisan 30 s a los jugadores y se pueden cancelar desde el celular.
  - Límites: la conexión es HTTP sin cifrar (úsala en tu Wi‑Fi o por VPN); ServerHub y la PC deben estar encendidos; los nombres son los que han entrado desde que arrancó la sesión.

## 0.14.0
- **Avisos en Discord:** nueva pestaña «Discord» en cada servidor. Pega un webhook de tu canal y ServerHub publica un mensaje cuando el servidor **abre** (con la dirección para entrar: túnel de playit o IP pública y puerto), **cierra** o **se cae** (con el motivo). Cada aviso se activa por separado y hay un botón «Enviar prueba». El webhook se guarda solo en esta PC y la interfaz nunca lo muestra completo.

## 0.13.0
- **Pestaña «Jugadores»:** quién está conectado, y expulsar (con motivo), bloquear, dar o quitar permisos de administrador y manejar la lista blanca sin escribir comandos. También por nombre, para quien no está conectado, y con las listas guardadas del servidor (lista blanca, administradores y bloqueados).
  - **Minecraft: Java:** expulsar, bloquear y desbloquear, administradores y lista blanca (con interruptor para activarla).
  - **Minecraft: Bedrock:** expulsar, administradores y lista blanca (Bedrock no tiene comando de bloqueo).
  - **Terraria:** expulsar y bloquear; los bloqueos se quitan con el servidor detenido.
  - **Project Zomboid:** expulsar, bloquear, desbloquear, administrador y lista blanca (no se pueden mostrar las listas guardadas).
- **Pestaña «Programado»:** botones rápidos según el juego (guardar el mundo, día, noche, clima, lluvia…) y anuncios a todos los jugadores. Además, tareas programadas que corren solas mientras el servidor está encendido en esta PC: un anuncio, un botón o un comando cada cierto tiempo o cada día a una hora.

## 0.11.0
- **Pestaña «Rendimiento»** en cada servidor: gráficas de procesador, memoria y jugadores de la última hora, medidas cada 5 segundos mientras el servidor está en marcha.
- **Alerta de servidor lento:** si el procesador pasa del 90 % o la memoria del equipo del 92 % durante un minuto seguido, ServerHub avisa con una notificación y un mensaje en la pestaña, con consejos para arreglarlo.

## 0.10.0
- **Minecraft: Fabric, Forge y NeoForge** como nuevos tipos de servidor, con su carpeta `mods/` gestionada desde la pestaña «Mods». Fabric: versiones estables de Minecraft. Forge: desde 1.17.1. NeoForge: desde 1.20.2. Forge y NeoForge se instalan con su instalador oficial (descarga Minecraft y bibliotecas; tarda unos minutos).
- **Elegir la versión de Minecraft** (también anteriores) en Vanilla, Paper, «Java + Bedrock», Fabric, Forge y NeoForge, al crear el servidor y desde la pestaña Versión. Sin elegir, se usa la última.
- **Java adecuado por versión:** los Minecraft que piden Java 8 o 17 ya no se ejecutan con un Java más nuevo; ServerHub descarga el Java exacto (Temurin) si falta.

## 0.9.0
- **Pestaña «Mods»** en cada servidor: ver, añadir, activar/desactivar y quitar mods y plugins sin tocar carpetas.
  - **Minecraft (Paper y «Java + Bedrock»):** plugins `.jar`; desactivar los renombra a `.jar.disabled`. Geyser y Floodgate se pueden desactivar pero no quitar.
  - **Terraria con tModLoader:** archivos `.tmod` y su lista de activos (`enabled.json`).
  - **Project Zomboid:** listas de Mods y de elementos del Workshop, con validación de IDs.
  - Se añaden arrastrando archivos a la ventana o con una dirección https de descarga. Los cambios solo se permiten con el servidor detenido.
  - Minecraft Vanilla, Bedrock y Terraria normal explican por qué no admiten mods.

## 0.8.0
- **Importar mundos y servidores existentes:** nuevo botón «Importar mundo o servidor». Eliges una carpeta o un `.zip` y ServerHub lo copia a un servidor nuevo sin tocar el original. Funciona con Minecraft: Java (mundo suelto o servidor completo, con plugins y configuración), Minecraft: Bedrock (carpeta, `.zip` o `.mcworld`), Terraria (archivo `.wld` o carpeta/`.zip`) y Project Zomboid (carpeta con «Server» y «Saves»). Si eliges el juego equivocado, te dice qué encontró.

## 0.7.1
- El diagnóstico del router dice «ServerHub abrió los puertos» en Minecraft y Terraria (antes decía «el juego»).

## 0.7.0
- **Túnel de playit.gg para todos los juegos:** ahora también con Minecraft (Java), Minecraft (Bedrock) y Terraria, no solo Project Zomboid. Cada juego crea el túnel que necesita (TCP o UDP) y ajusta su puerto al público. En Java + Bedrock el túnel cubre a los jugadores de Java; Bedrock sigue necesitando puertos abiertos.
- **Diagnóstico del router para todos los juegos:** en Minecraft y Terraria, ServerHub abre los puertos por UPnP él mismo (y los renueva mientras el servidor corre; los cierra al detenerlo) y lo muestra en el diagnóstico y la consola, junto con la detección de CGNAT / doble router. Se puede desactivar por servidor.
## 0.6.0
- **Más juegos:** además de Project Zomboid, ServerHub gestiona servidores de **Minecraft: Java**, **Minecraft: Bedrock** y **Terraria**. Se crean desde «Nuevo servidor» eligiendo el juego y el tipo.
- **Minecraft: Java** en cuatro variantes: Vanilla (última versión), Vanilla (instantánea), Paper (plugins) y **Java + Bedrock** (Paper con Geyser y Floodgate, para que jugadores de Java y de Bedrock entren al mismo mundo). Si falta Java, se descarga solo (Temurin). Al crearlo se acepta el EULA de Minecraft.
- **Minecraft: Bedrock** (servidor oficial de Mojang), estable o Preview.
- **Terraria** normal (vanilla) o con mods (**tModLoader**).
- Instalación y actualización directas desde las fuentes oficiales (sin Steam), con «Buscar actualizaciones» y «Reparar instalación».
- Editor visual de ajustes, consola, memoria (Java), clonar, historial de sesiones con jugadores, apagado por inactividad y aviso dentro del juego (`say`) también para los juegos nuevos.
- **Modo amigos** (Nube y Syncthing) con los juegos nuevos: se sincroniza el mundo y la configuración (y los datos de Geyser/Floodgate), nunca los programas ni los registros.
- Firewall con reglas TCP además de UDP. La tarjeta «Cómo unirse» explica cómo entrar a cada juego.

## 0.5.0
- **Registro por sesión:** cada vez que se enciende el servidor se guarda su consola aparte; desde «Historial» se puede ver o borrar cada registro (o todos). Se conservan los últimos 20 por servidor (configurable, 1–200) y los más antiguos se borran solos.
- **Consola limpia en cada sesión:** al iniciar el servidor se borra el registro viejo de la pantalla (el archivo en disco sigue, con un separador). Con el servidor apagado, el registro anterior se ve atenuado y avisado.
- **Pestaña «Historial»:** quién encendió el servidor, desde cuándo y hasta cuándo, cuánto duró, cómo terminó (manual, por inactividad, a petición de quién, caída, o corte), si se apagó la PC, tiempo total encendido, máximo de jugadores a la vez y nombres de los jugadores. En servidores de la nube se ven también las sesiones de los demás miembros.
- **Pestaña «Apagado»:** apaga el servidor (y opcionalmente la PC) si no hay jugadores durante N minutos (30 por defecto). Avisa 60 s antes y se puede cancelar; si entra alguien, se cancela solo.
- **Apagar ahora** (servidor, o servidor y PC) con cuenta atrás de 10 s. La PC solo se apaga cuando el mundo ya está guardado y subido.
- Más acciones: reiniciar el servidor, suspender o hibernar la PC, además de apagar.
- Aviso previo en una notificación del sistema y como mensaje dentro del juego (`servermsg`); se avisa también si se cancela.
- Apagado diario a una hora fija, franja protegida (sin apagado por inactividad) y tiempo máximo encendido.
- La inactividad se confirma durante 1 min antes de empezar a contar.
- Permisos remotos separados: uno para detener/reiniciar el servidor y otro para apagar/suspender/hibernar la PC.
- Wake-on-LAN: botón «Despertar» para encender una PC de tu misma red.
- **Interruptor de consentimiento:** el anfitrión permite que otros miembros del grupo (nube) pidan apagar su servidor o su PC; avisa 30 s antes y puede cancelar. Se retira solo al detener el servidor.

## 0.4.1
- Corrige el agente de playit en el AppImage de Linux: se dañaba al empaquetar y no arrancaba.
- Corrige la creación del túnel (error «failed to parse body» y «AgentVersionTooOld»).
- La vinculación reutiliza la cuenta de playit guardada en vez de pedir vincular de nuevo.
- Registro detallado de las llamadas a playit para diagnosticar fallos.

## 0.4.0
- **Túnel integrado (playit.gg):** todos entran al servidor aunque quien aloja tenga CGNAT o doble router. Se vincula una vez desde Amigos → «Túnel (playit.gg)»; el túnel se comparte con el grupo y con las invitaciones nuevas, y el agente solo corre en el PC que aloja.
- Opción «Conexión» por grupo: Automática, Directa o Túnel. Con túnel no se pide el aviso del Firewall.
- La tarjeta «Cómo unirse» muestra la «Dirección del grupo» (siempre la misma) y recuerda desmarcar «Usar relé de Steam».
- Windows: el servidor vuelve a arrancar tras una actualización del juego, sin modo script, y se contesta solo la pregunta de la contraseña de administrador.
- El estado del router se lee del propio log del servidor y se elige la interfaz de red correcta (sin adaptadores virtuales).
- Una sola comprobación de Firewall (misma en la tarjeta, la consola y el aviso previo) y aviso antes de arrancar si falta la regla.

## 0.3.3
- El diagnóstico de red está siempre visible en la tarjeta del anfitrión, con los apartados «Firewall» y «Router».
- Detecta y elimina las reglas de Windows que bloquean Java, que impedían que los amigos entraran.
- La comprobación del router usa límites de tiempo y tiene el botón «Volver a comprobar».
- El resultado de la comprobación de red también se escribe en la consola.
- Corrige que el estado del router desapareciera.

## 0.3.2
- Diagnóstico de conexión del anfitrión: aviso y botón «Permitir en el Firewall» (Windows) o para abrir los puertos en firewalld (Linux), con permisos de administrador solo al pulsar.
- UPnP propio: ServerHub abre los puertos UDP en el router mientras el servidor corre y avisa si el router no lo permite o si el proveedor usa CGNAT.
- «Probar conexión» para quien se une: comprueba si el servidor responde por UDP y cuánto tarda.
- La tarjeta «Cómo unirse» muestra «Listo para entrar» solo cuando el servidor ya arrancó.
- «Comprobar ahora» y una comprobación automática cada 3 minutos descargan la última versión del mundo (con el servidor parado). Interruptor por grupo «Descargar versiones nuevas automáticamente».
- Tras descargar, el editor de configuración muestra los valores nuevos.

## 0.3.1
- Corrige el arranque en Windows: el servidor no encontraba la clase principal (ClassNotFoundException) porque no se expandía %PZ_CLASSPATH% del script oficial; ahora se valida el classpath y se muestra el comando en la consola.

## 0.3.0
- Editor visual de configuración con pestañas Servidor y Mundo (reemplaza la pestaña Ajustes).
- Lista de miembros con presencia en la nube del grupo.
- Tarjeta «Cómo unirse» con IP, puerto y contraseña del servidor.
- Memoria RAM configurable por PC y arranque directo de Java.
- Mejor manejo de fallos al iniciar el servidor y liberación del bloqueo del anfitrión.

## 0.2.0
- Nube del grupo (Cloudflare R2 / S3) como fuente de verdad del mundo, con bloqueo atómico de anfitrión.
- Subidas incrementales en bloques, últimas 5 versiones y restauración de versiones anteriores.
- Códigos de invitación `SH2-…` y migración de grupos de Syncthing a la nube.

## 0.1.0
- Primera versión: instalación, actualización y reparación de servidores de Project Zomboid con SteamCMD.
- Consola en vivo, varias instancias, bandeja del sistema y modo amigos con Syncthing.
- Actualización automática desde GitHub Releases.
