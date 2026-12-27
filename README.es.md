# Unwipe

[English](README.md) · [Português](README.pt-BR.md) · **Español**

Formatea Windows sin perder lo que importa. Unwipe analiza el PC, muestra qué vale la pena guardar, lo guarda cifrado y lo devuelve en el Windows nuevo, paso a paso.

Un solo `.exe`, sin instalador, sin cuenta y sin telemetría. La copia va solo adonde tú elijas.

![Lista de lo que encontró Unwipe, con IA y navegadores marcados](docs/es/2-list.png)

## Qué guarda

| | |
|---|---|
| **IA** | Conversaciones, memoria, skills y ajustes de Claude, Codex, Cursor, Gemini, OpenCode, Windsurf, LM Studio y otros |
| **Navegadores** | Perfiles completos de Chrome, Edge, Brave, Firefox, Vivaldi y Opera |
| **Apariencia** | Fondo de pantalla, posición de los iconos, barra, colores, monitores, Windhawk, Rainmeter, PowerToys |
| **Programas** | La lista con versiones, reinstalada con winget, más extensiones de VS Code y paquetes npm globales |
| **Ajustes** | PATH, variables, tareas programadas, `hosts`, terminal, Git, OBS, Blender y más |
| **Archivos** | Documentos, Escritorio, otras carpetas personales, partidas guardadas y cualquier carpeta que añadas |

IA, navegadores y apariencia ya vienen marcados. El resto lo eliges tú.

## Cómo se usa

**Antes de formatear**

1. Abre Unwipe y marca lo que quieras en **Guardar**.
2. Elige el destino: otro disco, un pendrive, la carpeta de Google Drive o una nube configurada en [rclone](https://rclone.org).
3. Haz clic en **Revisar y guardar**, lee los avisos y crea una contraseña. Guárdala fuera de este PC: sin ella, nadie abre la copia.
4. En **Restaurar**, trae todo a una carpeta aparte y comprueba que esté ahí.

![Avisos y contraseña antes de guardar](docs/es/5-before-saving.png)

**En el Windows nuevo**

1. Abre el `Unwipe.exe` que se guardó dentro de la carpeta de la copia.
2. Elige **Restaurar**, señala la copia y escribe la contraseña.
3. Sigue los cinco pasos. Si reinicias a la mitad, continúa donde lo dejaste.

![Los cinco pasos de la restauración, con los programas que aún faltan](docs/es/14-guide.png)

Restaurar nunca borra: lo que ya exista se renombra.

## También ayuda a

**Liberar espacio.** Encuentra cachés, compilaciones, proyectos parados y archivos grandes, y explica por qué cada uno puede salir. Nada sale sin tu confirmación.

![Espacio en disco dividido en se puede borrar, revisar y no tocar](docs/es/12-space.png)

**Un Windows más tranquilo.** Desactiva publicidad, sugerencias y recopilación opcional de datos. Cada ajuste se puede deshacer, y Defender, Windows Update y la Tienda quedan intactos.

![Ajustes de Windows que se pueden desactivar](docs/es/10-clean.png)

**Sacar el máximo del PC.** Para quien juega competitivo: plan de energía, Modo de juego, baja latencia en juegos en ventana, USB y PCI Express siempre despiertos, programas que se inician con Windows. También señala lo que ningún ajuste resuelve, como un monitor de 240 Hz funcionando a 60 o memoria sin XMP. Desactivar la Integridad de memoria también está ahí, nunca marcado de antemano, con lo que pierdes al hacerlo.

![Ajustes de rendimiento para juegos](docs/es/18-performance.png)

**Controladores.** Busca versiones más nuevas en Windows Update y en los sitios de los fabricantes (NVIDIA, AMD e Intel), y comprueba la firma digital de lo que descarga. Nada se instala sin tu clic. Los sitios reciben solo los modelos de tus piezas.

![Controladores encontrados, con la versión instalada y la nueva](docs/es/19-drivers.png)

**Pedir opinión a una IA.** Opcional. Usa el Claude Code, Codex, Gemini u OpenCode que ya tienes. Por defecto solo ve nombres, carpetas y tamaños, y tú ves el texto antes de enviarlo.

## Antes de formatear, ten en cuenta

- **Chrome, Edge, Brave y otros basados en Chromium:** se guardan favoritos, historial y datos de las extensiones, pero Windows ata las contraseñas y sesiones a la instalación actual. Activa la sincronización o exporta las contraseñas antes. Las de Firefox vuelven con el perfil.
- **Programas:** lo que winget no tiene aparece con un enlace o una búsqueda, para que lo instales.
- **Conversaciones de las IA:** dependen de la ruta de las carpetas. Crea el usuario de Windows con el mismo nombre.
- **Probado en Windows 11**, incluida una restauración completa en Windows Sandbox con datos de ejemplo.

## Compilar

Necesitas [Rust](https://rustup.rs) con las herramientas MSVC, en Windows.

```powershell
cargo build --release
```

El programa queda en `target\release\unwipe.exe`.

Ejemplos en la línea de comandos, que solo leen y nunca borran:

```powershell
unwipe.exe --scan informe.txt
unwipe.exe --disk discos.json
unwipe.exe --lang es
```

El primero escribe lo que entraría en la copia, el segundo lo que ocupa espacio, y el tercero abre la app en español. La app habla inglés, portugués, español, francés, alemán, ruso, chino y japonés.

Notas sobre el código, en inglés: [docs/development.md](docs/development.md).

## Sin Unwipe

La copia usa formatos abiertos: [age](https://age-encryption.org), zstd y tar. El `README.txt` que lleva dentro muestra cómo abrir todo sin esta app.

## Licencia

[MIT](LICENSE). La fuente Sora, en `assets/fonts/`, está bajo la [OFL](assets/fonts/OFL.txt).
