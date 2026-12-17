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
            commands::connections::list_connections,
            commands::connections::secret_status,
            commands::connections::save_connection,
            commands::connections::add_sqlite_file,
            commands::connections::remove_connection,
            commands::connections::test_connection,
            commands::connections::test_tunnel,
            commands::connections::connect,
            commands::connections::open_sample,
            commands::connections::disconnect,
            commands::connections::get_schema,
            commands::connections::table_page,
            commands::schema::table_detail,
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
            commands::schema::apply_changes,
            commands::query::run_query,
            commands::query::cancel_query,
            commands::query::history_list,
            commands::query::history_clear,
            commands::query::history_keep,
            commands::query::console_txn,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

#[cfg(test)]
mod app_config_tests {
    use serde_json::Value;

    fn conf() -> Value {
        serde_json::from_str(include_str!("../tauri.conf.json")).unwrap()
    }

    fn policy(key: &str) -> String {
        conf()["app"]["security"][key]
            .as_str()
            .unwrap_or_else(|| panic!("app.security.{key} must be a policy string"))
            .to_string()
    }

    /// The policy is the main defence if script ever reaches the webview, so
    /// it must exist and must not allow script from anywhere else.
    #[test]
    fn the_content_security_policy_is_set_and_strict() {
        for key in ["csp", "devCsp"] {
            let csp = policy(key);
            assert!(csp.contains("default-src 'self'"), "{key}: {csp}");
            assert!(!csp.contains("unsafe-eval"), "{key}: {csp}");
            assert!(
                !csp.contains("https:") && !csp.contains(" *"),
                "{key}: {csp}"
            );
            assert!(csp.contains("object-src 'none'"), "{key}: {csp}");
            assert!(csp.contains("frame-src 'none'"), "{key}: {csp}");
        }
        // Inline script is only for the dev server's refresh preamble.
        let csp = policy("csp");
        let script = csp
            .split(';')
            .find(|d| d.trim().starts_with("script-src"))
            .unwrap();
        assert!(!script.contains("unsafe-inline"), "{script}");
    }
}

#[cfg(test)]
mod capability_tests {
    use serde_json::Value;

    /// The window may open and save files through the system dialog and call
    /// the app's own commands; nothing else (no shell, fs, opener, http).
    #[test]
    fn the_window_gets_only_the_permissions_it_uses() {
        let cap: Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).unwrap();
        let granted: Vec<&str> = cap["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p.as_str().unwrap())
            .collect();
        assert_eq!(
            granted,
            ["core:default", "dialog:allow-open", "dialog:allow-save"]
        );
    }
}
