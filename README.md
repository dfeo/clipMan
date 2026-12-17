# clipMan

Gestor de portapapeles **minimalista y multiplataforma** (macOS · Windows · Linux).
Vive en la bandeja del sistema, recuerda lo que copias y te lo devuelve con un atajo.
Estilo limpio al que Maccy te tiene acostumbrado, en techos de Rust + Tauri.

![stack](https://img.shields.io/badge/Tauri-2-blue) ![plataformas](https://img.shields.io/badge/macOS%20·%20Windows%20·%20Linux-lightgrey)

## Características

- 🔍 **Búsqueda instantánea** mientras escribes.
- ⌨️ **Atajo global** para invocar la ventana en cualquier app.
- 📌 **Fijar favoritos** para que nunca se pierdan (sección superior).
- 📋 **Auto-pegado (opcional)**: desactivado por defecto — elegir un elemento
  solo lo copia. Se activa desde el menú de la bandeja del sistema.
- 🗑️ Borrar elementos sueltos o vaciar el historial completo.
- 🌗 **Tema claro/oscuro automático** según el sistema.
- 💾 Historial persistente entre sesiones (JSON local, sin nube).
- 🔤 **Solo texto**: no guarda imágenes ni archivos (se ignoran al copiarlos).
- 🚀 Opcional: iniciar automáticamente con la sesión.
- 🪶 Binario pequeño, sin Electron: Rust + WebView nativo.

## Atajos

### Globales (en cualquier app)

| Atajo | Acción |
| --- | --- |
| `⌘⇧V` (macOS) / `Ctrl+Shift+V` (Win/Linux) | Abrir/cerrar clipMan |

### Dentro de la ventana

| Atajo | Acción |
| --- | --- |
| `↑` / `↓` | Navegar |
| `↵` | Copiar y pegar |
| `⇧↵` | Solo copiar (sin pegar) |
| `⌘⌫` / `Ctrl+Supr` | Eliminar elemento |
| clic derecho | Menú del elemento (fijar · eliminar) |
| `esc` | Cerrar |

## Desarrollo

Requisitos: [Node.js](https://nodejs.org), [Rust](https://rustup.rs) y, en Linux, las
dependencias nativas de Tauri:

```bash
# Debian/Ubuntu
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libayatana-appindicator3-dev librsvg2-dev
```

```bash
npm install
npm run dev      # modo desarrollo
npm run build    # binario + instaladores en src-tauri/target/release/bundle/
```

## Permisos

- **macOS**: para el auto-pegado, la primera vez concede clipMan en
  *Ajustes → Privacidad y seguridad → Accesibilidad*. Sin el permiso, la app
  sigue funcionando: copia el elemento, te avisa con un mensaje y puedes
  pegar manualmente con `⌘V`.
- **Windows**: WebView2 (ya incluido en Windows 10/11).
- **Linux**: el pegado simulado usa `libxdo` (X11). En Wayland los atajos
  globales pueden requerir configuración del compositor.

## Configuración

Edita `settings.json` (se crea en el primer arranque) y reinicia la app:

| Sistema | Ruta |
| --- | --- |
| macOS | `~/Library/Application Support/com.clipman.desktop/settings.json` |
| Windows | `%APPDATA%\com.clipman.desktop\settings.json` |
| Linux | `~/.local/share/com.clipman.desktop/settings.json` |

```json
{
  "max_items": 200,
  "paste_on_select": true,
  "hotkey": "CmdOrCtrl+Shift+V",
  "watch_interval_ms": 450
}
```

El historial se guarda junto a `settings.json` en `history.json`.

## Estructura

```
├── ui/                    # Frontend (HTML/CSS/JS, sin bundler)
├── src-tauri/
│   ├── src/lib.rs         # Núcleo: historial, atajo, bandeja, pegado
│   ├── tauri.conf.json    # Ventana, bundle y permisos
│   ├── capabilities/      # Permisos del WebView
│   └── icons/             # Iconos (app + bandeja)
└── tools/gen_icons.py     # Generador de iconos (solo stdlib)
```
