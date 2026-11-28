mod auth;
mod commands;
mod drive;

use tauri::Manager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            app.manage(commands::AppState::load(dir.join("accounts.json")));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::account_list,
            commands::account_add,
            commands::account_remove,
            commands::shared_drives,
            commands::folder_children,
            commands::folder_shared_with_me,
            commands::folder_resolve_link,
            commands::folder_create,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
