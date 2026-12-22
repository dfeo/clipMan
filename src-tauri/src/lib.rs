//! clipMan — gestor de portapapeles minimalista y multiplataforma.
//!
//! Vive en la bandeja del sistema, guarda un historial de texto y muestra una
//! ventana emergente con búsqueda al pulsar el atajo global. Al elegir un
//! elemento lo copia al portapapeles y (opcionalmente) lo pega en la app activa.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, Runtime, State, WindowEvent,
};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutEvent, ShortcutState};

const DEFAULT_HOTKEY_MAC: &str = "cmd+shift+v";
const DEFAULT_HOTKEY_OTHER: &str = "ctrl+shift+v";
const MAX_TEXT_BYTES: usize = 100_000;
const SHOW_GRACE_MS: u64 = 250;
const PASTE_DELAY_MS: u64 = 180;
/// Frecuencia con la que se revisa si hay que purgar el historial antiguo.
const PRUNE_CHECK_MS: u64 = 15 * 60 * 1000;
/// Días de retención predeterminados del historial no fijado.
const DEFAULT_RETENTION_DAYS: u64 = 7;

static SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Item {
    id: u64,
    text: String,
    pinned: bool,
    ts: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    max_items: usize,
    paste_on_select: bool,
    hotkey: String,
    watch_interval_ms: u64,
    /// Días que se conserva el historial no fijado; 0 = sin límite de tiempo.
    /// Los fijados («favoritos») nunca se purgan.
    retention_days: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_items: 200,
            // Auto-pegado desactivado por defecto: seleccionar solo copia.
            // Se activa desde el menú de la bandeja ("Pegar automáticamente").
            paste_on_select: false,
            hotkey: "CmdOrCtrl+Shift+V".to_string(),
            watch_interval_ms: 450,
            retention_days: DEFAULT_RETENTION_DAYS,
        }
    }
}

#[derive(Default)]
struct AppState {
    items: Vec<Item>,
    settings: Settings,
    /// Texto que clipMan acaba de escribir en el portapapeles: hay que
    /// ignorarlo una vez para no duplicarlo en el historial.
    skip_text: Option<String>,
    /// Última vez que se mostró la ventana (para no ocultarla al instante).
    last_show_ms: u64,
    /// Última pasada de la purga por antigüedad.
    last_prune_ms: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn data_dir(app: &AppHandle) -> PathBuf {
    app.path().app_data_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn save_items(app: &AppHandle, items: &[Item]) {
    let dir = data_dir(app);
    if std::fs::create_dir_all(&dir).is_ok() {
        if let Ok(json) = serde_json::to_vec(items) {
            let _ = std::fs::write(dir.join("history.json"), json);
        }
    }
}

fn save_settings(app: &AppHandle, settings: &Settings) {
    let dir = data_dir(app);
    if std::fs::create_dir_all(&dir).is_ok() {
        if let Ok(json) = serde_json::to_vec(settings) {
            let _ = std::fs::write(dir.join("settings.json"), json);
        }
    }
}

fn load_state(app: &AppHandle) -> AppState {
    let mut st = AppState::default();
    if let Ok(raw) = std::fs::read(data_dir(app).join("settings.json")) {
        if let Ok(s) = serde_json::from_slice::<Settings>(&raw) {
            st.settings = s;
        }
    }
    if let Ok(raw) = std::fs::read(data_dir(app).join("history.json")) {
        if let Ok(mut v) = serde_json::from_slice::<Vec<Item>>(&raw) {
            v.retain(|i| !i.text.trim().is_empty());
            sort_items(&mut v);
            // IDs frescos y únicos: los persistidos pueden colisionar con los
            // que genere esta sesión (el contador SEQ se reinicia al arrancar).
            let mut max_id = 0u64;
            for (idx, item) in v.iter_mut().enumerate() {
                item.id = idx as u64 + 1;
                max_id = item.id;
            }
            SEQ.store(max_id + 1, Ordering::Relaxed);
            st.items = v;
        }
    }
    st
}

/// Fijados primero, luego por más reciente.
fn sort_items(items: &mut [Item]) {
    items.sort_by(|a, b| b.pinned.cmp(&a.pinned).then_with(|| b.ts.cmp(&a.ts)));
}

fn publish(app: &AppHandle, items: &[Item]) {
    let _ = app.emit("clipman:history", items);
}

/// Inserta un texto en el historial; devuelve `true` si cambió algo.
///
/// clipMan guarda **solo texto**: el watcher lee `read_text()`, de modo que
/// las imágenes, archivos y otros formatos del portapapeles se ignoran.
fn push_item(app: &AppHandle, st: &mut AppState, text: String) -> bool {
    if text.is_empty() || text.len() > MAX_TEXT_BYTES || text.trim().is_empty() {
        return false;
    }
    if let Some(skip) = &st.skip_text {
        if *skip == text {
            st.skip_text = None;
            return false;
        }
    }
    // Ya es lo más reciente: nada que hacer.
    if st.items.first().map(|i| i.text == text).unwrap_or(false) {
        return false;
    }
    let ts = now_ms();
    if let Some(pos) = st.items.iter().position(|i| i.text == text) {
        // Duplicado: subir a la parte superior.
        let mut it = st.items.remove(pos);
        it.ts = ts;
        st.items.insert(0, it);
    } else {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        st.items.insert(0, Item { id, text, pinned: false, ts });
    }
    // Recortar: nunca se descartan los fijados.
    let max = st.settings.max_items.max(1);
    let mut kept: Vec<Item> = Vec::with_capacity(st.items.len());
    let mut unpinned = 0usize;
    for it in st.items.drain(..) {
        if it.pinned {
            kept.push(it);
        } else if unpinned < max {
            unpinned += 1;
            kept.push(it);
        }
    }
    st.items = kept;
    sort_items(&mut st.items);
    save_items(app, &st.items);
    true
}

/// Purga por antigüedad («limpieza inteligente»): descarta los elementos no
/// fijados anteriores a `retention_days` y conserva siempre los fijados.
/// Devuelve `true` si se borró algo.
fn prune_old_items(app: &AppHandle, st: &mut AppState) -> bool {
    let days = st.settings.retention_days;
    if days == 0 {
        return false;
    }
    let cutoff = now_ms().saturating_sub(days.saturating_mul(86_400_000));
    let before = st.items.len();
    st.items.retain(|i| i.pinned || i.ts >= cutoff);
    if st.items.len() == before {
        return false;
    }
    save_items(app, &st.items);
    publish(app, &st.items);
    true
}

/// El plugin de portapapeles opera sobre el hilo principal en macOS: enviamos
/// la operación allí y esperamos el resultado por un canal.
fn read_clipboard_main(app: &AppHandle) -> Option<String> {
    let (tx, rx) = mpsc::channel();
    let h = app.clone();
    app.run_on_main_thread(move || {
        let _ = tx.send(h.clipboard().read_text().ok());
    })
    .ok()?;
    rx.recv_timeout(Duration::from_millis(800)).ok().flatten()
}

fn write_clipboard_main(app: &AppHandle, text: String) {
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        let _ = h.clipboard().write_text(text);
    });
}

/// Simula Cmd/Ctrl+V sobre la app activa (requiere Accesibilidad en macOS).
fn paste_into_active_app(app: AppHandle) {
    thread::spawn(move || {
        // Pequeña espera para que la app anterior recupere el foco tras
        // ocultarse nuestra ventana.
        thread::sleep(Duration::from_millis(PASTE_DELAY_MS));
        let result: Result<(), String> = (|| {
            use enigo::{Direction, Enigo, Key, Keyboard, Settings as EnigoSettings};
            let modifier = if cfg!(target_os = "macos") { Key::Meta } else { Key::Control };
            let mut e = Enigo::new(&EnigoSettings::default()).map_err(|err| err.to_string())?;
            e.key(modifier, Direction::Press).map_err(|err| err.to_string())?;
            e.key(Key::Unicode('v'), Direction::Press).map_err(|err| err.to_string())?;
            e.key(Key::Unicode('v'), Direction::Release).map_err(|err| err.to_string())?;
            e.key(modifier, Direction::Release).map_err(|err| err.to_string())?;
            Ok(())
        })();
        if let Err(err) = result {
            eprintln!("clipMan: no se pudo simular el pegado: {err}");
            // La ventana ya está oculta: la interfaz la vuelve a mostrar
            // para que el aviso sea visible (payload `true` = reabrir).
            let _ = app.emit("clipman:paste-failed", true);
        }
    });
}

/// ¿Tiene clipMan permiso de Accesibilidad (macOS)? Es imprescindible para
/// simular el Cmd+V del auto-pegado.
#[cfg(target_os = "macos")]
fn accessibility_trusted() -> bool {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn AXIsProcessTrusted() -> u8;
    }
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Devuelve `true` si el auto-pegado debe abortarse por falta de permisos.
/// En macOS comprueba Accesibilidad y avisa por la interfaz.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn paste_permission_missing(app: &AppHandle) -> bool {
    #[cfg(target_os = "macos")]
    {
        if !accessibility_trusted() {
            let _ = app.emit("clipman:paste-failed", false);
            return true;
        }
    }
    false
}

fn hide_popup<R: Runtime>(app: &AppHandle<R>) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.hide();
    }
}

fn show_popup<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = app.get_webview_window("main") else { return };

    // Posicionar cerca del cursor, dentro de los límites del monitor.
    if let Ok(cur) = app.cursor_position() {
        let mon = app
            .monitor_from_point(cur.x, cur.y)
            .ok()
            .flatten()
            .or_else(|| win.current_monitor().ok().flatten());
        if let Some(m) = mon {
            if let Ok(size) = win.outer_size() {
                let scale = m.scale_factor();
                let gap = 14.0 * scale;
                let margin = 10.0 * scale;
                let (ww, wh) = (size.width as f64, size.height as f64);
                let (mx, my) = (m.position().x as f64, m.position().y as f64);
                let (mw, mh) = (m.size().width as f64, m.size().height as f64);
                let mut x = cur.x - ww / 2.0;
                let mut y = cur.y + gap;
                // Si no cabe debajo, mostrarlo encima del cursor.
                if y + wh > my + mh - margin {
                    y = cur.y - gap - wh;
                }
                x = x.clamp(mx + margin, (mx + mw - margin - ww).max(mx + margin));
                y = y.clamp(my + margin, (my + mh - margin - wh).max(my + margin));
                let _ = win.set_position(tauri::PhysicalPosition::new(
                    x.round() as i32,
                    y.round() as i32,
                ));
            }
        }
    }

    {
        let st = app.state::<Mutex<AppState>>();
        st.lock().unwrap().last_show_ms = now_ms();
    }
    let _ = win.show();
    #[cfg(target_os = "macos")]
    {
        let _ = app.show();
    }
    let _ = win.set_focus();
    let _ = app.emit("clipman:show", ());
}

fn toggle_popup<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = app.get_webview_window("main") else { return };
    let visible = win.is_visible().unwrap_or(false);
    let focused = win.is_focused().unwrap_or(false);
    if visible && focused {
        hide_popup(app);
        return;
    }
    show_popup(app);
}

fn spawn_clipboard_watcher(app: AppHandle) {
    thread::spawn(move || loop {
        let interval_ms = {
            let st = app.state::<Mutex<AppState>>();
            let s = st.lock().unwrap();
            s.settings.watch_interval_ms.clamp(150, 3000)
        };
        thread::sleep(Duration::from_millis(interval_ms));
        // Purga periódica del historial anterior a la retención configurada.
        {
            let state = app.state::<Mutex<AppState>>();
            let mut st = state.lock().unwrap();
            if now_ms().saturating_sub(st.last_prune_ms) > PRUNE_CHECK_MS {
                st.last_prune_ms = now_ms();
                prune_old_items(&app, &mut st);
            }
        }
        let Some(text) = read_clipboard_main(&app) else { continue };
        let changed = {
            let state = app.state::<Mutex<AppState>>();
            let mut st = state.lock().unwrap();
            push_item(&app, &mut st, text)
        };
        if changed {
            let st = app.state::<Mutex<AppState>>();
            let s = st.lock().unwrap();
            publish(&app, &s.items);
        }
    });
}

fn hotkey_handler<R: Runtime>(app: &AppHandle<R>, _shortcut: &Shortcut, event: ShortcutEvent) {
    if event.state == ShortcutState::Pressed {
        toggle_popup(app);
    }
}

/// Normaliza el atajo escrito en settings.json para la plataforma actual.
fn normalize_hotkey(raw: &str) -> String {
    let mut s = raw.trim().to_lowercase();
    s = s.replace([' ', '_'], "");
    s = s.replace("option", "alt");
    if cfg!(target_os = "macos") {
        s = s
            .replace("commandorcontrol", "cmd")
            .replace("cmdorctrl", "cmd")
            .replace("command", "cmd")
            .replace("control", "ctrl")
            .replace("meta", "cmd");
    } else {
        s = s
            .replace("commandorcontrol", "ctrl")
            .replace("cmdorctrl", "ctrl")
            .replace("command", "ctrl")
            .replace("cmd", "ctrl")
            .replace("meta", "ctrl");
    }
    s
}

/// Distintos parsers aceptan notaciones distintas: probamos varias formas.
fn hotkey_candidates(raw: &str) -> Vec<String> {
    let base = normalize_hotkey(raw);
    let mut out = vec![base.clone()];
    // Variante con nombres de tecla estilo winit ("KeyV", "Digit1"...).
    let mut parts: Vec<String> = base.split('+').map(|p| p.to_string()).collect();
    if let Some(last) = parts.last_mut() {
        let mut chars = last.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            if c.is_ascii_digit() {
                *last = format!("Digit{c}");
            } else if c.is_ascii_alphabetic() {
                *last = format!("Key{}", c.to_ascii_uppercase());
            }
        }
    }
    let coded = parts.join("+");
    if coded != base {
        out.push(coded);
    }
    out.push("CmdOrCtrl+Shift+V".to_string());
    out.push("CommandOrControl+Shift+KeyV".to_string());
    out
}

fn register_hotkey(handle: &AppHandle, wanted: String) {
    for candidate in hotkey_candidates(&wanted) {
        match candidate.parse::<Shortcut>() {
            Ok(sc) => {
                if handle.global_shortcut().on_shortcut(sc, hotkey_handler).is_ok() {
                    return;
                }
            }
            Err(_) => continue,
        }
    }
    let fallback = if cfg!(target_os = "macos") { DEFAULT_HOTKEY_MAC } else { DEFAULT_HOTKEY_OTHER };
    eprintln!("clipMan: atajo inválido ({wanted}); usando {fallback}");
    let _ = handle.global_shortcut().on_shortcut(fallback, hotkey_handler);
}

#[tauri::command]
fn get_state(state: State<'_, Mutex<AppState>>) -> serde_json::Value {
    let st = state.lock().unwrap();
    serde_json::json!({ "items": st.items, "settings": st.settings })
}

#[tauri::command]
fn select_item(app: AppHandle, state: State<'_, Mutex<AppState>>, id: u64, paste: Option<bool>) {
    let (text, items, do_paste) = {
        let mut st = state.lock().unwrap();
        let Some(pos) = st.items.iter().position(|i| i.id == id) else { return };
        let mut it = st.items.remove(pos);
        it.ts = now_ms();
        // Capturar el texto ANTES de reordenar: sort_items antepone los
        // fijados, así que items[0] no siempre es el item seleccionado.
        let text = it.text.clone();
        st.items.insert(0, it);
        sort_items(&mut st.items);
        st.skip_text = Some(text.clone());
        save_items(&app, &st.items);
        (text, st.items.clone(), paste.unwrap_or(st.settings.paste_on_select))
    };
    publish(&app, &items);
    write_clipboard_main(&app, text);

    if !do_paste {
        hide_popup(&app);
        return;
    }

    // macOS: sin permiso de Accesibilidad el pegado no puede funcionar.
    // No cerrar la ventana en silencio: avisar con la UI todavía visible.
    if paste_permission_missing(&app) {
        return;
    }

    // En macOS, win.hide() solo hace orderOut: la app sigue activa y el foco
    // no vuelve a la app anterior, así que el Cmd+V simulado no llega a
    // destino. Ocultar la app completa (NSApp.hide) sí devuelve el foco.
    #[cfg(target_os = "macos")]
    let _ = app.hide();
    #[cfg(not(target_os = "macos"))]
    hide_popup(&app);

    paste_into_active_app(app);
}

#[tauri::command]
fn delete_item(app: AppHandle, state: State<'_, Mutex<AppState>>, id: u64) {
    let mut st = state.lock().unwrap();
    if let Some(pos) = st.items.iter().position(|i| i.id == id) {
        st.items.remove(pos);
        save_items(&app, &st.items);
        publish(&app, &st.items);
    }
}

#[tauri::command]
fn pin_item(app: AppHandle, state: State<'_, Mutex<AppState>>, id: u64, pinned: bool) {
    let mut st = state.lock().unwrap();
    if let Some(it) = st.items.iter_mut().find(|i| i.id == id) {
        it.pinned = pinned;
    }
    sort_items(&mut st.items);
    save_items(&app, &st.items);
    publish(&app, &st.items);
}

#[tauri::command]
fn clear_history(app: AppHandle, state: State<'_, Mutex<AppState>>) {
    let mut st = state.lock().unwrap();
    st.items.retain(|i| i.pinned);
    save_items(&app, &st.items);
    publish(&app, &st.items);
}

#[tauri::command]
fn hide_popup_cmd(app: AppHandle) {
    hide_popup(&app);
}

#[tauri::command]
fn show_popup_cmd(app: AppHandle) {
    show_popup(&app);
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, None))
        .manage(Mutex::new(AppState::default()))
        .invoke_handler(tauri::generate_handler![
            get_state,
            select_item,
            delete_item,
            pin_item,
            clear_history,
            hide_popup_cmd,
            show_popup_cmd
        ])
        .on_window_event(|window, event| {
            // Comportamiento tipo Maccy: la ventana se oculta al perder foco.
            if let WindowEvent::Focused(false) = event {
                if window.label() == "main" {
                    let app = window.app_handle();
                    let last = app
                        .state::<Mutex<AppState>>()
                        .lock()
                        .unwrap()
                        .last_show_ms;
                    if now_ms().saturating_sub(last) > SHOW_GRACE_MS {
                        let _ = window.hide();
                    }
                }
            }
        })
        .setup(|app| {
            // App de bandeja: sin icono en el Dock (macOS).
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);

            let handle = app.handle().clone();

            {
                let state = handle.state::<Mutex<AppState>>();
                let mut st = state.lock().unwrap();
                *st = load_state(&handle);
                // Guardar siempre: garantiza que los ajustes nuevos (p. ej.
                // retention_days) queden en settings.json tras actualizar.
                save_settings(&handle, &st.settings);
                // Limpieza inicial de lo anterior a la retención.
                prune_old_items(&handle, &mut st);
                st.last_prune_ms = now_ms();
            }

            let wanted_hotkey = {
                let state = handle.state::<Mutex<AppState>>();
                let st = state.lock().unwrap();
                st.settings.hotkey.clone()
            };
            register_hotkey(&handle, wanted_hotkey);

            // --- Bandeja del sistema ---
            let paste_on_select = {
                let state = handle.state::<Mutex<AppState>>();
                let st = state.lock().unwrap();
                st.settings.paste_on_select
            };
            let show_item = MenuItem::with_id(app, "show", "Mostrar clipMan", true, None::<&str>)?;
            let clear_item = MenuItem::with_id(app, "clear", "Vaciar historial", true, None::<&str>)?;
            let retention_on = {
                let state = handle.state::<Mutex<AppState>>();
                let st = state.lock().unwrap();
                st.settings.retention_days != 0
            };
            let retention_item = CheckMenuItem::with_id(
                app,
                "retention",
                "Conservar solo la última semana",
                true,
                retention_on,
                None::<&str>,
            )?;
            let paste_item = CheckMenuItem::with_id(
                app,
                "paste",
                "Pegar automáticamente",
                true,
                paste_on_select,
                None::<&str>,
            )?;
            let autostart_item = CheckMenuItem::with_id(
                app,
                "autostart",
                "Iniciar al iniciar sesión",
                true,
                app.autolaunch().is_enabled().unwrap_or(false),
                None::<&str>,
            )?;
            let quit_item = MenuItem::with_id(app, "quit", "Salir de clipMan", true, None::<&str>)?;
            let sep1 = PredefinedMenuItem::separator(app)?;
            let sep2 = PredefinedMenuItem::separator(app)?;
            let sep3 = PredefinedMenuItem::separator(app)?;
            let menu = Menu::with_items(
                app,
                &[&show_item, &sep1, &clear_item, &retention_item, &sep2, &paste_item, &autostart_item, &sep3, &quit_item],
            )?;

            let tray_icon = tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))?;

            let paste_handle = paste_item.clone();
            let retention_handle = retention_item.clone();
            let builder = TrayIconBuilder::with_id("main")
                .tooltip("clipMan")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, event| match event.id().as_ref() {
                    "show" => toggle_popup(app),
                    "clear" => {
                        let st = app.state::<Mutex<AppState>>();
                        let mut s = st.lock().unwrap();
                        s.items.retain(|i| i.pinned);
                        save_items(app, &s.items);
                        publish(app, &s.items);
                    }
                    "retention" => {
                        // Alternar la retención semanal; al activarla, purgar ya.
                        let st = app.state::<Mutex<AppState>>();
                        let enabled = {
                            let mut s = st.lock().unwrap();
                            s.settings.retention_days =
                                if s.settings.retention_days == 0 { DEFAULT_RETENTION_DAYS } else { 0 };
                            s.settings.retention_days != 0
                        };
                        save_settings(app, &st.lock().unwrap().settings);
                        if enabled {
                            let mut s = st.lock().unwrap();
                            prune_old_items(app, &mut s);
                        }
                        let _ = retention_handle.set_checked(enabled);
                    }
                    "paste" => {
                        // Toggle persistente del auto-pegado (paste_on_select).
                        let st = app.state::<Mutex<AppState>>();
                        let enabled = {
                            let mut s = st.lock().unwrap();
                            s.settings.paste_on_select = !s.settings.paste_on_select;
                            s.settings.paste_on_select
                        };
                        save_settings(app, &st.lock().unwrap().settings);
                        let _ = paste_handle.set_checked(enabled);
                    }
                    "autostart" => {
                        let al = app.autolaunch();
                        let enabled = al.is_enabled().unwrap_or(false);
                        let _ = if enabled { al.disable() } else { al.enable() };
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, event| {
                    // Clic izquierdo: abrir/cerrar la ventana emergente.
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        toggle_popup(tray.app_handle());
                    }
                });
            // macOS: plantilla monocroma para la barra de menú.
            #[cfg(target_os = "macos")]
            let builder = builder.icon_templated(tray_icon);
            #[cfg(not(target_os = "macos"))]
            let builder = builder.icon(tray_icon);
            let _tray = builder.build(app)?;

            spawn_clipboard_watcher(handle);
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error al ejecutar clipMan");
}
