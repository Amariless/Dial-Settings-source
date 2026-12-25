# Decisiones

## Respuestas de Alejo (25/12/2026)

- Tema al abrir por primera vez: **Sistema**. También habrá claro, oscuro y colores del sistema.
- Si KDE cambia un ajuste y no se puede manejar con seguridad: **se ve bloqueado, con el motivo y un botón que abre la página de KDE**.
- Ajustes de archivos que nadie describe: **solo lectura** hasta permitir la edición de ese archivo.
- Páginas que deben ser más cómodas que las de KDE: Apariencia; Pantallas y energía; Ratón, teclado y atajos; Ventanas y escritorio. Además: «Recuerda personalizar todo, incluida la barra de titulo».
- Versiones: **solo Plasma 6**. En Plasma 5 se abre, lo explica y no modifica nada de KDE.
- Caelestia: **seis bloques con pestañas dentro**.
- Ajustes de administrador: **se ven y se cambian en KDE**.
- Nombre público: **Dial Settings**. El programa sigue siendo `dial`.

## Tomadas al trabajar

- **«Incluida la barra de título» se entiende de las dos formas**: la barra de título de las ventanas de KDE tiene su propio editor (botones, tamaño, posición, acciones), y la ventana de Dial tiene barra propia con el tema elegido, que sigue los botones de KDE y se puede cambiar por la del sistema.
- **Se quitó el ayudante que se ejecutaba como root.** Con la respuesta sobre administrador ya no hacía falta y era la pieza con más riesgo.
- **Una versión mayor distinta de 6 es de solo lectura**, también Plasma 7: entre versiones mayores KDE ha cambiado archivos y formatos enteros.
- **Un ajuste que falta en una versión más antigua no se muestra**; uno que falta en una más nueva se muestra bloqueado. Lo primero es normal, lo segundo es un cambio que conviene explicar.
- **Las pruebas usan los esquemas reales** de Plasma 5.27.12 (Ubuntu 24.04), 6.3.6 (Debian 13), 6.4.5 (Fedora 43), 6.6.4 (Fedora 42) y 6.8.4 (openSUSE Tumbleweed), no imitaciones.
- **Deshacer un tema global deshace también lo que ese tema cambió** (colores, iconos, puntero, estilo…).
- `qdbus` y `dbus-send` se cambiaron por llamadas propias: cada distribución los llama de otra forma.
- **La ventana la dibuja el procesador, no la tarjeta gráfica.** Se compararon los dos con la misma página: se ve igual; memoria propia 61 MB contra 100 MB (total 83 contra 184); al desplazar, 28 contra 23 unidades de procesador a 1120x760 y 21 contra 20 a 2560x1440. Gasta mucho menos, abre sin controlador gráfico y en máquinas virtuales. A cambio no gira dibujos, así que el mando y las flechas son trazos.
- **Abre en unos 0,17 s y lo muestra todo en unos 0,26 s**; quieta no usa procesador. Medido en el PC de Alejo; falta un equipo modesto.
- **Cada ajuste se cambia y se deshace en Plasma de verdad** (`plasma-real.sh`): 315 en Debian 13 (6.3.6), 456 en Tumbleweed (6.8.4), 497 en Fedora 44 (6.8.4), sin fallos; en Ubuntu 24.04 (5.27) los 260 de KDE quedan bloqueados. Esa prueba encontró fallos que las de archivos no veían, como el inicio automático escrito al revés.
- **`unset` en los ajustes por comando**: hay programas (Git, el color de acento) sin un valor que signifique «ninguno». Restablecer debe quitar, no escribir algo inventado.
- **Si una herramienta falla después de cambiar algo, el cambio se anota igual**, con su aviso: así se puede deshacer y, si era arriesgado, vuelve solo.
- **La versión de Plasma se lee de sus archivos** (sesión o ficha de la aplicación) y solo se pregunta al programa si faltan los dos: preguntar abre media biblioteca de Qt.
- **Los colores «del sistema» se buscan en el esquema** cuando `kdeglobals` no los tiene: un Plasma recién instalado los deja fuera hasta que se elige otro.
- **AppImage sin bibliotecas dentro**: las que usa (Wayland, X11, xkbcommon, fontconfig) están en cualquier escritorio KDE, y así las herramientas de KDE que abre Dial no reciben bibliotecas ajenas. Pesa 12 MB. En un sistema sin escritorio hay que instalar `libxkbcommon-x11`.
- **Paquetes hechos en Ubuntu 22.04** (glibc 2.35), con las licencias de todas las bibliotecas dentro.
- **El aviso de versión nueva usa `curl` o `wget`**: meter TLS en el programa para una pregunta al día no compensa. No descarga ni instala nada, solo avisa.
- **La marca de «ya vi la bienvenida» va aparte de `dial.toml`**, para que dos escrituras a la vez no pierdan el tema recién elegido.
- **Si un cambio no se puede anotar en el historial, se deshace** y se dice. Al deshacer es al revés: volver importa más que anotarlo.
- **La nota de un cambio arriesgado se queda si volver atrás falla** (por ejemplo, con la sesión ya caída) y se intenta otra vez al abrir Dial. El tiempo para responder cuenta desde que el cambio está hecho, no desde que se pidió la contraseña.
- **Un cambio arriesgado hecho desde la terminal no espera respuesta**: nadie la da, y antes la siguiente ventana lo revertía. Se vuelve con `dial undo`.
- **Nada espera para siempre**: 8 s para KDE y D-Bus, 120 s si puede haber una contraseña. Al rendirse se cierra también lo que ese programa abrió.
- **Dial comprueba que el valor cambió**: hay herramientas (`kscreen-doctor`) que dicen que sí sin hacer nada. En ese caso avisa.
- **Los valores de programas y D-Bus se vuelven a leer al regresar a la ventana**, no cada pocos segundos: quieta sigue sin gastar.
- **Solo se leen archivos normales de hasta 16 MB**: una tubería o un dispositivo pueden no terminar nunca.
