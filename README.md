# MiauJoy

Usa los **Joy-Con 2 de la Switch 2** (y los Joy-Con de la Switch 1) en Linux por Bluetooth. Escrita en Rust, pensada para CachyOS y empaquetada en un solo AppImage.

## Instalar

Pega esto en una terminal (sirve igual en fish, bash o zsh):

```
curl -fsSL https://raw.githubusercontent.com/Mcatdos/MiauJoy/main/instalar.sh | bash
```

Descarga la app, comprueba su SHA-256, la añade al menú y prepara el Bluetooth y los permisos. Pide tu contraseña una vez.

¿Prefieres no usar la terminal? Descarga [`release/MiauJoy-x86_64.AppImage`](release/MiauJoy-x86_64.AppImage), márcalo como ejecutable, ábrelo y pulsa **Instalar y dejar todo listo**.

## Conectar un Joy-Con 2

1. Abre MiauJoy y pulsa **Buscar Joy-Con**.
2. Mantén presionado el botón de sincronización (el pequeño del riel) hasta que las luces corran.
3. Pulsa **Conectar**. La próxima vez que lo sincronices, se conecta solo.

En los juegos aparece como un control de Xbox 360, así que Steam y casi todo lo reconoce sin configurar nada.

En **Jugadores** > **Los juegos ven** puedes cambiarlo:

| Tipo | Para qué sirve |
|---|---|
| Control de Xbox 360 | El más compatible. Es el predeterminado. |
| Switch Pro Controller | Íconos de Switch en los juegos que los tienen, y el botón Captura. |
| Joy-Con (L+R) | Lo anterior y SL/SR como botones traseros (juegos con SDL 3.4 o posterior). |

## Qué hace

- Une dos Joy-Con en un control o usa cada uno por separado, en horizontal, como en la consola.
- Recuerda cada Joy-Con con su calibración, luces, vibración y atajos.
- Prueba de botones, drift, rango del stick, giroscopio y sensor óptico.
- Calibración con asistente. También lee la que el propio Joy-Con trae de fábrica.
- Panel de atajos para Blender y otras apps: cada botón envía teclas o botones de mouse, y se eligen en un teclado en pantalla.
- Modo mouse opcional con sensor óptico, giroscopio o stick.
- Se actualiza sola desde este repositorio. Se puede apagar en **Sistema**.

## Requisitos

- Linux x86-64 con glibc 2.31 o posterior y BlueZ.
- Bluetooth 4.0 o superior.
- Para los Joy-Con de Switch 1, el driver `hid-nintendo` (viene en los kernels normales desde 5.16).

Los Joy-Con 2 no necesitan ningún driver del kernel: MiauJoy habla su protocolo directamente.

## Si algo falla

| Problema | Qué hacer |
|---|---|
| No aparece al buscar | Mantén el botón de sincronización. Si la Switch 2 está cerca y encendida, apágala o aléjala. |
| La entrada se siente lenta | **Sistema** > **Configurar todo**: fija el intervalo de Bluetooth en 7.5 ms. |
| Se conecta y se cae | **Dispositivos** > **Reparar**, y vuelve a sincronizar. |
| Un juego ve dos controles | **Jugadores** > **Ocultar los dispositivos originales**. |

En **Sistema** > **Registro** está el detalle de lo que pasó. `miaujoy --check` muestra el estado del sistema en la terminal.

## Desinstalar

```
~/.local/bin/miaujoy --uninstall
```

Tu configuración se queda en `~/.config/miaujoy`.

## Qué cambia en tu sistema

La instalación escribe estos archivos, y `--uninstall` los deshace:

- `/etc/udev/rules.d/70-miaujoy.rules`: permiso para crear controles virtuales y leer los Joy-Con 1.
- `/etc/modules-load.d/miaujoy.conf`: carga `uinput` y `hid_nintendo` al arrancar.
- `/etc/bluetooth/main.conf`, sección `[LE]`: intervalo de 7.5 ms. Afecta a todos los aparatos Bluetooth LE. Se guarda una copia del original.

## Límites conocidos

- Un Joy-Con 2 dormido no se conecta a la PC con cualquier botón: hay que pulsar el de sincronización. En **Sistema** hay una vinculación experimental que lo permite, pero el Joy-Con deja de estar vinculado a tu consola.
- El protocolo sale de ingeniería inversa de la comunidad, así que un firmware nuevo de Nintendo podría cambiar algo.

## Compilar

```
sudo pacman -S --needed rust squashfs-tools
bash build-appimage.sh
```

## Créditos

El protocolo de los Joy-Con 2 está documentado gracias a [ndeadly/switch2_controller_research](https://github.com/ndeadly/switch2_controller_research), [linux-switch2](https://github.com/novakpetya/linux-switch2) y [BlueRetro](https://github.com/darthcloud/BlueRetro).

Proyecto no oficial, sin relación con Nintendo. Licencia MIT.
