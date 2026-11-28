//! Lệnh Tauri cho giao diện: quản lý tài khoản và bộ chọn thư mục.

use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;
use tokio::sync::Mutex;

use crate::auth::{self, Authenticator, OAuth};
use crate::drive::client::Client;
use crate::drive::error::DriveError;
use crate::drive::link;
use crate::drive::list::File;
use crate::drive::{FOLDER_MIME, SHORTCUT_MIME};

type CmdResult<T> = Result<T, String>;

fn msg(e: DriveError) -> String {
    e.user_message()
}

struct Account {
    email: String,
    /// `None` khi không có refresh token trong keyring.
    client: Option<Arc<Client>>,
}

/// Trạng thái dùng chung của app.
///
/// Danh sách email lưu tạm trong `accounts.json`; sẽ chuyển sang SQLite ở giai đoạn 2.
pub struct AppState {
    oauth: Option<OAuth>,
    file: PathBuf,
    accounts: Mutex<Vec<Account>>,
}

fn make_client(oauth: &OAuth, refresh_token: String) -> Arc<Client> {
    Arc::new(Client::new(Arc::new(Authenticator::new(
        oauth.clone(),
        refresh_token,
    ))))
}

impl AppState {
    pub fn load(file: PathBuf) -> Self {
        let oauth = OAuth::from_build_env();
        let emails: Vec<String> = std::fs::read_to_string(&file)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let accounts = emails
            .into_iter()
            .map(|email| {
                let client = match (&oauth, auth::load_refresh_token(&email)) {
                    (Some(o), Ok(Some(rt))) => Some(make_client(o, rt)),
                    _ => None,
                };
                Account { email, client }
            })
            .collect();
        Self {
            oauth,
            file,
            accounts: Mutex::new(accounts),
        }
    }

    fn save(&self, accounts: &[Account]) -> CmdResult<()> {
        let emails: Vec<&str> = accounts.iter().map(|a| a.email.as_str()).collect();
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&self.file, serde_json::to_string_pretty(&emails).unwrap())
            .map_err(|e| format!("Không lưu được danh sách tài khoản: {e}"))
    }

    async fn client(&self, email: &str) -> CmdResult<Arc<Client>> {
        let accounts = self.accounts.lock().await;
        accounts
            .iter()
            .find(|a| a.email == email)
            .and_then(|a| a.client.clone())
            .ok_or_else(|| format!("Tài khoản {email} chưa đăng nhập"))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountView {
    email: String,
    display_name: String,
    photo_link: Option<String>,
    usage: u64,
    limit: Option<u64>,
    /// Lỗi token/kết nối; `None` = hoạt động bình thường.
    error: Option<String>,
}

async fn view(email: String, client: Option<Arc<Client>>) -> AccountView {
    let mut v = AccountView {
        email,
        display_name: String::new(),
        photo_link: None,
        usage: 0,
        limit: None,
        error: None,
    };
    match client {
        None => v.error = Some("Chưa đăng nhập, cần thêm lại tài khoản".into()),
        Some(c) => match c.about().await {
            Ok(a) => {
                v.display_name = a.display_name;
                v.photo_link = a.photo_link;
                v.usage = a.usage;
                v.limit = a.limit;
            }
            Err(e) => v.error = Some(e.user_message()),
        },
    }
    v
}

#[tauri::command]
pub async fn account_list(state: State<'_, AppState>) -> CmdResult<Vec<AccountView>> {
    let items: Vec<(String, Option<Arc<Client>>)> = state
        .accounts
        .lock()
        .await
        .iter()
        .map(|a| (a.email.clone(), a.client.clone()))
        .collect();
    Ok(futures_util::future::join_all(items.into_iter().map(|(e, c)| view(e, c))).await)
}

#[tauri::command]
pub async fn account_add(app: AppHandle, state: State<'_, AppState>) -> CmdResult<AccountView> {
    let oauth = state.oauth.clone().ok_or(
        "Bản build chưa có Client ID: đặt biến môi trường DRIVE_CLIENT_ID và DRIVE_CLIENT_SECRET rồi build lại",
    )?;
    let tokens = oauth
        .sign_in(|url| {
            let _ = app.opener().open_url(url, None::<&str>);
        })
        .await
        .map_err(msg)?;
    let refresh_token = tokens.refresh_token.clone();
    let client = Arc::new(Client::new(Arc::new(Authenticator::from_tokens(
        oauth, tokens,
    ))));
    let about = client.about().await.map_err(msg)?;
    auth::save_refresh_token(&about.email, &refresh_token).map_err(msg)?;

    let mut accounts = state.accounts.lock().await;
    match accounts.iter_mut().find(|a| a.email == about.email) {
        Some(a) => a.client = Some(client.clone()),
        None => accounts.push(Account {
            email: about.email.clone(),
            client: Some(client.clone()),
        }),
    }
    state.save(&accounts)?;
    drop(accounts);
    Ok(view(about.email, Some(client)).await)
}

#[tauri::command]
pub async fn account_remove(state: State<'_, AppState>, email: String) -> CmdResult<()> {
    if let (Some(o), Ok(Some(rt))) = (&state.oauth, auth::load_refresh_token(&email)) {
        // Thu hồi thất bại (mất mạng...) vẫn xoá khỏi máy.
        let _ = o.revoke(&rt).await;
    }
    auth::delete_refresh_token(&email).map_err(msg)?;
    let mut accounts = state.accounts.lock().await;
    accounts.retain(|a| a.email != email);
    state.save(&accounts)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderView {
    id: String,
    name: String,
    drive_id: Option<String>,
    resource_key: Option<String>,
}

impl From<File> for FolderView {
    fn from(f: File) -> Self {
        Self {
            id: f.id,
            name: f.name,
            drive_id: f.drive_id,
            resource_key: f.resource_key,
        }
    }
}

fn folders_sorted(files: Vec<File>) -> Vec<FolderView> {
    let mut v: Vec<FolderView> = files
        .into_iter()
        .filter(|f| f.is_folder())
        .map(Into::into)
        .collect();
    v.sort_by_key(|f| f.name.to_lowercase());
    v
}

#[derive(Serialize)]
pub struct SharedDriveView {
    id: String,
    name: String,
}

#[tauri::command]
pub async fn shared_drives(
    state: State<'_, AppState>,
    email: String,
) -> CmdResult<Vec<SharedDriveView>> {
    let c = state.client(&email).await?;
    let mut v: Vec<SharedDriveView> = c
        .shared_drives()
        .await
        .map_err(msg)?
        .into_iter()
        .map(|d| SharedDriveView {
            id: d.id,
            name: d.name,
        })
        .collect();
    v.sort_by_key(|d| d.name.to_lowercase());
    Ok(v)
}

/// Thư mục con. `folder_id = "root"` là gốc "Drive của tôi"; gốc Drive dùng chung là ID của drive.
#[tauri::command]
pub async fn folder_children(
    state: State<'_, AppState>,
    email: String,
    folder_id: String,
    drive_id: Option<String>,
    resource_key: Option<String>,
) -> CmdResult<Vec<FolderView>> {
    let c = state.client(&email).await?;
    let files = c
        .list_folder(&folder_id, drive_id.as_deref(), resource_key.as_deref())
        .await
        .map_err(msg)?;
    Ok(folders_sorted(files))
}

#[tauri::command]
pub async fn folder_shared_with_me(
    state: State<'_, AppState>,
    email: String,
) -> CmdResult<Vec<FolderView>> {
    let c = state.client(&email).await?;
    Ok(folders_sorted(c.list_shared_with_me().await.map_err(msg)?))
}

/// Đọc link thư mục người dùng dán vào.
#[tauri::command]
pub async fn folder_resolve_link(
    state: State<'_, AppState>,
    email: String,
    link: String,
) -> CmdResult<FolderView> {
    let l = link::parse(&link).ok_or("Link Google Drive không hợp lệ")?;
    let c = state.client(&email).await?;
    let mut f = c
        .get_file(&l.id, l.resource_key.as_deref())
        .await
        .map_err(msg)?;
    if f.mime_type == SHORTCUT_MIME {
        if let Some(sd) = f.shortcut_details.clone() {
            f = c
                .get_file(&sd.target_id, sd.target_resource_key.as_deref())
                .await
                .map_err(msg)?;
        }
    }
    if f.mime_type != FOLDER_MIME {
        return Err("Link này không phải thư mục".into());
    }
    Ok(f.into())
}

#[tauri::command]
pub async fn folder_create(
    state: State<'_, AppState>,
    email: String,
    parent_id: String,
    name: String,
) -> CmdResult<FolderView> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Tên thư mục không được để trống".into());
    }
    let c = state.client(&email).await?;
    Ok(c.create_folder(&parent_id, name).await.map_err(msg)?.into())
}
