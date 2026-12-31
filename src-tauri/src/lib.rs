mod cleanup;
mod commands;
mod connection;
mod db;
mod error;
mod mcp;
mod menu;
mod platform;
mod storage;
mod transfer;

use std::sync::Arc;

use tauri::{Emitter, Manager};

/// Where connections and history live. A debug build (`pnpm tauri dev`) uses a
/// sibling folder with `.dev` added, so running from source never reads or
/// changes the data of an installed release.
fn data_dir(release_dir: std::path::PathBuf) -> std::path::PathBuf {
    if !cfg!(debug_assertions) {
        return release_dir;
    }
    let mut name = release_dir.file_name().unwrap_or_default().to_os_string();
    name.push(".dev");
    release_dir.with_file_name(name)
}

/// On Windows `ssh` runs the app itself to ask for a tunnel's password. Answers
/// and returns true when this run is for that; see `connection::tunnel`.
pub fn answer_askpass() -> bool {
    connection::tunnel::answer_askpass()
}

/// An assistant runs the app with `--mcp` to use it as an MCP server. Serves it
/// and returns true when this run is for that.
pub fn answer_mcp() -> bool {
    if !std::env::args().skip(1).any(|a| a == "--mcp") {
        return false;
    }
    if let Err(why) = mcp::run_stdio() {
        // Standard output carries the protocol, so this goes to the error log
        // the assistant keeps.
        eprintln!("RecordPro: {why}");
        std::process::exit(1);
    }
    true
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .menu(menu::build)
        .on_menu_event(menu::handle)
        .setup(|app| {
            let dir = data_dir(app.path().app_data_dir()?);
            std::fs::create_dir_all(&dir)?;
            storage::crashlog::install(
                dir.join("crash.log"),
                app.package_info().version.to_string(),
            );
            let (history, history_set_aside) = tauri::async_runtime::block_on(
                storage::history::History::open_or_replace(&dir.join("history.sqlite")),
            )?;
            let ai_log = storage::errorlog::ErrorLog::new(
                dir.join("errors.log"),
                app.package_info().version.to_string(),
            );
            let window = app.handle().clone();
            let broker = Arc::new(mcp::approval::Broker::new(Box::new(move || {
                let _ = window.emit("ai-changed", ());
            })));
            app.manage(commands::ai::AiHub::new(dir.clone(), broker.clone()));
            let (ai_dir, app_handle) = (dir.clone(), app.handle().clone());
            tauri::async_runtime::spawn(async move {
                match mcp::start_in_app(ai_dir, broker).await {
                    Ok(service) => {
                        let _ = app_handle
                            .state::<commands::ai::AiHub>()
                            .service
                            .set(service);
                    }
                    Err(e) => ai_log.ai_listen_failed(&e),
                }
            });
            app.manage(connection::state::AppState {
                log: storage::errorlog::ErrorLog::new(
                    dir.join("errors.log"),
                    app.package_info().version.to_string(),
                ),
                store: Arc::new(storage::store::ConnectionStore::new(
                    dir.join("connections.json"),
                )),
                secrets: Arc::new(storage::secrets::Keychain),
                history,
                history_set_aside,
                conns: connection::state::Connections::default(),
                exports: Default::default(),
                dir,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::ai::ai_state,
            commands::ai::ai_decide,
            commands::ai::ai_cancel,
            commands::ai::ai_stop,
            commands::ai::ai_command,
            commands::connections::list_connections,
            commands::connections::log_screen_error,
            commands::connections::stop_leftovers,
            commands::connections::secret_status,
            commands::connections::save_connection,
            commands::connections::add_sqlite_file,
            commands::connections::remove_connection,
            commands::connections::test_connection,
            commands::connections::test_tunnel,
            commands::connections::connect,
            commands::connections_import::import_scan,
            commands::connections_import::import_read_file,
            commands::connections_import::import_connections,
            commands::connections::open_sample,
            commands::connections::disconnect,
            commands::connections::get_schema,
            commands::connections::table_page,
            commands::connections::table_count,
            commands::connections::cancel_page,
            commands::schema::table_detail,
            commands::schema::list_column_types,
            commands::schema::server_objects,
            commands::schema::system_schema,
            commands::routines::list_routines,
            commands::routines::routine_detail,
            commands::routines::preview_routine_save,
            commands::routines::save_routine,
            commands::routines::drop_routine,
            commands::routines::run_routine,
            commands::routines::stop_routine,
            commands::schema::table_ddl,
            commands::schema::schema_relations,
            commands::schema::explain_query,
            commands::query::end_session,
            commands::data_export::export_table,
            commands::data_export::export_rows,
            commands::data_export::export_preview,
            commands::data_export::save_text,
            commands::data_import::import_inspect,
            commands::data_import::import_sample,
            commands::data_import::import_apply,
            commands::data_compare::compare_tables,
            commands::mongo::mongo_find,
            commands::redis::redis_scan,
            commands::redis::redis_key,
            commands::redis::redis_memory,
            commands::redis::redis_edit,
            commands::redis::redis_rename,
            commands::redis::redis_delete,
            commands::redis::redis_ttl,
            commands::redis::redis_command,
            commands::mongo::mongo_insert,
            commands::mongo::mongo_replace,
            commands::mongo::mongo_delete,
            commands::mongo::mongo_indexes,
            commands::mongo::mongo_create_index,
            commands::mongo::mongo_drop_index,
            commands::mongo::mongo_aggregate,
            commands::mongo::mongo_export,
            commands::schema::preview_edits,
            commands::schema::apply_edits,
            commands::schema::edit_current_rows,
            commands::schema::preview_changes,
            commands::schema::preview_new_table,
            commands::schema::create_table,
            commands::schema::preview_new_view,
            commands::schema::create_view,
            commands::schema::list_charsets,
            commands::schema::preview_new_schema,
            commands::schema::create_schema,
            commands::schema::preview_drop_schema,
            commands::schema::drop_schema,
            commands::schema_export::schema_preview,
            commands::schema_export::schema_export_info,
            commands::schema_export::schema_export,
            commands::schema_export::cancel_export,
            commands::schema::apply_changes,
            commands::query::run_query,
            commands::query::check_sql,
            commands::query::cancel_query,
            commands::query::history_list,
            commands::query::history_set_aside,
            commands::query::history_clear,
            commands::query::history_keep,
            commands::query::console_txn,
        ])
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run(|_, event| {
            // The process ends right after this, without dropping anything.
            if let tauri::RunEvent::Exit = event {
                cleanup::LEFT.run();
            }
        });
}

#[cfg(test)]
#[path = "../tests/unit/lib_app_config.rs"]
mod app_config_tests;

#[cfg(test)]
#[path = "../tests/unit/lib_capability.rs"]
mod capability_tests;
