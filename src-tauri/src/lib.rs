mod commands;
mod compare;
mod config;
mod db;
mod error;
mod export;
mod history;
mod import;
mod mongo_export;
mod secrets;
mod state;
mod store;
mod tunnel;

use std::sync::Arc;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&dir)?;
            let history = tauri::async_runtime::block_on(history::History::open(
                &dir.join("history.sqlite"),
            ))?;
            app.manage(state::AppState {
                store: store::ConnectionStore::new(dir.join("connections.json")),
                secrets: Arc::new(secrets::Keychain),
                history,
                conns: state::Connections::default(),
                dir,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::list_connections,
            commands::secret_status,
            commands::save_connection,
            commands::add_sqlite_file,
            commands::remove_connection,
            commands::test_connection,
            commands::test_tunnel,
            commands::connect,
            commands::open_sample,
            commands::disconnect,
            commands::get_schema,
            commands::table_page,
            commands::table_detail,
            commands::table_ddl,
            commands::schema_relations,
            commands::explain_query,
            commands::end_session,
            commands::export_table,
            commands::export_rows,
            commands::export_preview,
            commands::save_text,
            commands::import_inspect,
            commands::import_sample,
            commands::import_apply,
            commands::compare_tables,
            commands::mongo_find,
            commands::mongo_insert,
            commands::mongo_replace,
            commands::mongo_delete,
            commands::mongo_indexes,
            commands::mongo_create_index,
            commands::mongo_drop_index,
            commands::mongo_aggregate,
            commands::mongo_export,
            commands::preview_edits,
            commands::apply_edits,
            commands::edit_current_rows,
            commands::preview_changes,
            commands::apply_changes,
            commands::run_query,
            commands::history_list,
            commands::history_clear,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
