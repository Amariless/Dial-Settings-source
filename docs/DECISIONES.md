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
