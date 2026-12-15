mod commands;
mod db;
mod error;
mod state;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(state::Connections::default())
        .invoke_handler(tauri::generate_handler![
            commands::test_sqlite,
            commands::connect_sqlite,
            commands::open_sample,
            commands::disconnect,
            commands::get_schema,
            commands::table_page,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
