//! Тонкая обёртка Tauri v2 для Stratio.
//! Главное окно открывает удалённый URL из `tauri.conf.json` (переопределяется в CI).

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .run(tauri::generate_context!())
        .expect("error while running Stratio");
}
