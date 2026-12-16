// Evita abrir una consola adicional en Windows al compilar en release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    clipman_lib::run()
}
