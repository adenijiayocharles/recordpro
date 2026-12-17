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
            commands::console_txn,
            commands::export_table,
            commands::export_rows,
            commands::export_preview,
            commands::save_text,
            commands::import_inspect,
            commands::import_sample,
            commands::import_apply,
            commands::compare_tables,
            commands::mongo_find,
            commands::redis_scan,
            commands::redis_key,
            commands::redis_memory,
            commands::redis_edit,
            commands::redis_rename,
            commands::redis_delete,
            commands::redis_ttl,
            commands::redis_command,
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
            commands::cancel_query,
            commands::history_list,
            commands::history_clear,
            commands::history_keep,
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
