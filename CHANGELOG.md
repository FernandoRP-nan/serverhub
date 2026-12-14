# Cambios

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
