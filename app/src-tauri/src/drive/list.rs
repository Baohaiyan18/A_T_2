//! Liệt kê file/thư mục, đệ quy song song.
//!
//! Port từ `(*Fs).list` và `(*Fs).ListR` trong rclone/backend/drive/drive.go (MIT):
//! gộp nhiều thư mục vào một truy vấn `'a' in parents or 'b' in parents`.

use std::collections::HashMap;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use reqwest::Method;
use serde::Deserialize;

use super::client::Client;
use super::error::{DriveError, ErrorClass};
use super::{FOLDER_MIME, LIST_GROUPING, LIST_PAGE_SIZE, PARTIAL_FIELDS, SHORTCUT_MIME};

/// Số truy vấn liệt kê chạy song song (`--checkers` mặc định của rclone).
const LIST_CONCURRENCY: usize = 8;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct File {
    pub id: String,
    pub name: String,
    pub mime_type: String,
    /// Google trả int64 dạng chuỗi; Google Docs và thư mục không có.
    pub size: Option<String>,
    pub md5_checksum: Option<String>,
    pub modified_time: Option<String>,
    #[serde(default)]
    pub parents: Vec<String>,
    pub shortcut_details: Option<ShortcutDetails>,
    #[serde(default)]
    pub export_links: HashMap<String, String>,
    pub resource_key: Option<String>,
    pub web_view_link: Option<String>,
    pub drive_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShortcutDetails {
    pub target_id: String,
    pub target_mime_type: Option<String>,
    pub target_resource_key: Option<String>,
}

impl File {
    pub fn size(&self) -> Option<u64> {
        self.size.as_deref().and_then(|s| s.parse().ok())
    }

    pub fn is_folder(&self) -> bool {
        self.mime_type == FOLDER_MIME
    }
}

/// Một mục trong kết quả liệt kê đệ quy.
#[derive(Debug, Clone)]
pub struct Entry {
    /// Đường dẫn tương đối từ thư mục gốc, phân cách bằng `/`.
    pub path: String,
    pub file: File,
}

#[derive(Debug, Default)]
pub struct Listing {
    /// Gồm cả thư mục con (để tạo lại cấu trúc) và file.
    pub entries: Vec<Entry>,
    /// Shortcut hỏng, vòng lặp shortcut...
    pub warnings: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileList {
    #[serde(default)]
    files: Vec<File>,
    next_page_token: Option<String>,
}

/// Thư mục đang chờ liệt kê.
#[derive(Debug, Clone)]
struct Node {
    id: String,
    path: String,
    drive_id: Option<String>,
    resource_key: Option<String>,
    /// Các thư mục tổ tiên, để phát hiện vòng lặp shortcut.
    ancestors: Vec<String>,
}

#[derive(Default)]
struct BatchResult {
    entries: Vec<Entry>,
    folders: Vec<Node>,
    warnings: Vec<String>,
}

fn fields() -> String {
    format!("{PARTIAL_FIELDS},driveId")
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent}/{name}")
    }
}

/// Giá trị header `X-Goog-Drive-Resource-Keys`.
fn resource_keys_header<'a>(keys: impl Iterator<Item = (&'a str, &'a str)>) -> Option<String> {
    let v: Vec<String> = keys.map(|(id, k)| format!("{id}/{k}")).collect();
    (!v.is_empty()).then(|| v.join(","))
}

/// Lấy ra tối đa `LIST_GROUPING` thư mục cùng `drive_id` để gộp một truy vấn.
fn take_batch(pending: &mut Vec<Node>) -> Vec<Node> {
    let drive = pending.last().map(|n| n.drive_id.clone()).unwrap_or_default();
    let mut batch = Vec::new();
    let mut i = pending.len();
    while i > 0 && batch.len() < LIST_GROUPING {
        i -= 1;
        if pending[i].drive_id == drive {
            batch.push(pending.swap_remove(i));
        }
    }
    batch
}

impl Client {
    /// `files.get` với đủ trường cần dùng.
    pub async fn get_file(&self, id: &str, resource_key: Option<&str>) -> Result<File, DriveError> {
        let header = resource_key.and_then(|k| resource_keys_header(std::iter::once((id, k))));
        let headers: Vec<(&str, &str)> = header
            .iter()
            .map(|h| ("X-Goog-Drive-Resource-Keys", h.as_str()))
            .collect();
        self.call_json(
            Method::GET,
            &format!("/files/{id}"),
            &[("supportsAllDrives", "true"), ("fields", &fields())],
            &headers,
            None,
        )
        .await
    }

    /// Mọi trang kết quả của một truy vấn `files.list`.
    async fn list_query(
        &self,
        q: &str,
        drive_id: Option<&str>,
        resource_keys: Option<&str>,
    ) -> Result<Vec<File>, DriveError> {
        let fields = format!("nextPageToken,files({})", fields());
        let page_size = LIST_PAGE_SIZE.to_string();
        let headers: Vec<(&str, &str)> = resource_keys
            .map(|h| ("X-Goog-Drive-Resource-Keys", h))
            .into_iter()
            .collect();
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut query = vec![
                ("q", q),
                ("fields", fields.as_str()),
                ("pageSize", page_size.as_str()),
                ("supportsAllDrives", "true"),
                ("includeItemsFromAllDrives", "true"),
            ];
            if let Some(d) = drive_id {
                query.push(("corpora", "drive"));
                query.push(("driveId", d));
            }
            if let Some(p) = &page {
                query.push(("pageToken", p.as_str()));
            }
            let r: FileList = self
                .call_json(Method::GET, "/files", &query, &headers, None)
                .await?;
            out.extend(r.files);
            match r.next_page_token {
                Some(p) if !p.is_empty() => page = Some(p),
                _ => return Ok(out),
            }
        }
    }

    /// Con trực tiếp của một thư mục (dùng cho bộ chọn thư mục).
    pub async fn list_folder(
        &self,
        folder_id: &str,
        drive_id: Option<&str>,
        resource_key: Option<&str>,
    ) -> Result<Vec<File>, DriveError> {
        let q = format!("trashed=false and '{folder_id}' in parents");
        let rk = resource_key.and_then(|k| resource_keys_header(std::iter::once((folder_id, k))));
        self.list_query(&q, drive_id, rk.as_deref()).await
    }

    /// Thư mục trong mục "Được chia sẻ với tôi".
    pub async fn list_shared_with_me(&self) -> Result<Vec<File>, DriveError> {
        let q = format!("trashed=false and sharedWithMe=true and mimeType='{FOLDER_MIME}'");
        self.list_query(&q, None, None).await
    }

    /// Tạo thư mục mới trong `parent_id`.
    pub async fn create_folder(&self, parent_id: &str, name: &str) -> Result<File, DriveError> {
        let body = serde_json::json!({"name": name, "mimeType": FOLDER_MIME, "parents": [parent_id]});
        self.call_json(
            Method::POST,
            "/files",
            &[("supportsAllDrives", "true"), ("fields", &fields())],
            &[],
            Some(&body),
        )
        .await
    }

    /// Liệt kê toàn bộ cây dưới `root` (không gồm chính `root`).
    pub async fn list_recursive(&self, root: &File) -> Result<Listing, DriveError> {
        let mut out = Listing::default();
        let mut pending = vec![Node {
            id: root.id.clone(),
            path: String::new(),
            drive_id: root.drive_id.clone(),
            resource_key: root.resource_key.clone(),
            ancestors: Vec::new(),
        }];
        let mut running = FuturesUnordered::new();
        loop {
            while running.len() < LIST_CONCURRENCY && !pending.is_empty() {
                running.push(self.list_batch(take_batch(&mut pending)));
            }
            match running.next().await {
                None => return Ok(out),
                Some(r) => {
                    let r = r?;
                    out.entries.extend(r.entries);
                    out.warnings.extend(r.warnings);
                    pending.extend(r.folders);
                }
            }
        }
    }

    async fn list_batch(&self, batch: Vec<Node>) -> Result<BatchResult, DriveError> {
        // Một thư mục có thể xuất hiện nhiều lần (nhiều shortcut cùng trỏ tới).
        let mut by_id: HashMap<&str, Vec<&Node>> = HashMap::new();
        for n in &batch {
            by_id.entry(n.id.as_str()).or_default().push(n);
        }
        let mut ids: Vec<&str> = by_id.keys().copied().collect();
        ids.sort_unstable();
        let parents = ids
            .iter()
            .map(|id| format!("'{id}' in parents"))
            .collect::<Vec<_>>()
            .join(" or ");
        let q = format!("trashed=false and ({parents})");
        let rk = resource_keys_header(batch.iter().filter_map(|n| {
            n.resource_key.as_deref().map(|k| (n.id.as_str(), k))
        }));
        let drive_id = batch[0].drive_id.as_deref();
        let files = self.list_query(&q, drive_id, rk.as_deref()).await?;

        let mut res = BatchResult::default();
        for f in files {
            let owners: Vec<&Node> = f
                .parents
                .iter()
                .filter_map(|p| by_id.get(p.as_str()))
                .flatten()
                .copied()
                .collect();
            if owners.is_empty() {
                continue;
            }
            let name = f.name.clone();
            let item = if f.mime_type == SHORTCUT_MIME {
                match self.resolve_shortcut(&f).await? {
                    Ok(mut target) => {
                        target.name = name.clone();
                        target
                    }
                    Err(why) => {
                        for o in &owners {
                            res.warnings.push(format!("Bỏ qua shortcut \"{}\": {why}", join(&o.path, &name)));
                        }
                        continue;
                    }
                }
            } else {
                f
            };
            for o in owners {
                let path = join(&o.path, &name);
                if item.is_folder() {
                    if item.id == o.id || o.ancestors.contains(&item.id) {
                        res.warnings
                            .push(format!("Bỏ qua shortcut \"{path}\": tạo vòng lặp thư mục"));
                        continue;
                    }
                    let mut ancestors = o.ancestors.clone();
                    ancestors.push(o.id.clone());
                    res.folders.push(Node {
                        id: item.id.clone(),
                        path: path.clone(),
                        drive_id: item.drive_id.clone(),
                        resource_key: item.resource_key.clone(),
                        ancestors,
                    });
                }
                res.entries.push(Entry {
                    path,
                    file: item.clone(),
                });
            }
        }
        Ok(res)
    }

    /// Lấy file gốc của shortcut. Lỗi trong `Ok(Err(..))` là shortcut hỏng (bỏ qua);
    /// `Err(..)` là lỗi tạm thời/hạn mức, dừng liệt kê.
    async fn resolve_shortcut(&self, f: &File) -> Result<Result<File, String>, DriveError> {
        let Some(sd) = &f.shortcut_details else {
            return Ok(Err("thiếu thông tin file gốc".into()));
        };
        match self
            .get_file(&sd.target_id, sd.target_resource_key.as_deref())
            .await
        {
            Ok(t) => Ok(Ok(t)),
            Err(e) if e.classify() == ErrorClass::Fatal => Ok(Err(e.user_message())),
            Err(e) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::client::tests::client;
    use serde_json::{Value, json};
    use wiremock::matchers::{header, method, path, query_param, query_param_is_missing};
    use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

    /// Drive giả: trả về con của các thư mục có trong `q`, và `files/{id}`.
    struct FakeDrive {
        files: Vec<Value>,
    }

    fn folder(id: &str, name: &str, parent: &str) -> Value {
        json!({"id": id, "name": name, "mimeType": FOLDER_MIME, "parents": [parent]})
    }
    fn file(id: &str, name: &str, parent: &str, size: u64) -> Value {
        json!({"id": id, "name": name, "mimeType": "text/plain",
               "size": size.to_string(), "parents": [parent]})
    }
    fn shortcut(id: &str, name: &str, parent: &str, target: &str, tmime: &str) -> Value {
        json!({"id": id, "name": name, "mimeType": SHORTCUT_MIME, "parents": [parent],
               "shortcutDetails": {"targetId": target, "targetMimeType": tmime}})
    }

    impl Respond for FakeDrive {
        fn respond(&self, req: &Request) -> ResponseTemplate {
            let p = req.url.path();
            if let Some(id) = p.strip_prefix("/files/") {
                return match self.files.iter().find(|f| f["id"] == id) {
                    Some(f) => ResponseTemplate::new(200).set_body_json(f),
                    None => ResponseTemplate::new(404).set_body_json(json!({
                        "error": {"errors": [{"reason": "notFound", "message": "File not found"}]}
                    })),
                };
            }
            let q = req
                .url
                .query_pairs()
                .find(|(k, _)| k == "q")
                .map(|(_, v)| v.into_owned())
                .unwrap_or_default();
            // Các id nằm giữa cặp dấu nháy đơn.
            let ids: Vec<&str> = q.split('\'').skip(1).step_by(2).collect();
            let files: Vec<&Value> = self
                .files
                .iter()
                .filter(|f| {
                    f["parents"]
                        .as_array()
                        .is_some_and(|ps| ps.iter().any(|p| ids.contains(&p.as_str().unwrap())))
                })
                .collect();
            ResponseTemplate::new(200).set_body_json(json!({"files": files}))
        }
    }

    async fn fake(files: Vec<Value>) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(FakeDrive { files })
            .mount(&server)
            .await;
        server
    }

    fn root(id: &str) -> File {
        serde_json::from_value(json!({"id": id, "name": "root", "mimeType": FOLDER_MIME})).unwrap()
    }

    fn paths(l: &Listing) -> Vec<String> {
        let mut v: Vec<String> = l.entries.iter().map(|e| e.path.clone()).collect();
        v.sort();
        v
    }

    #[tokio::test]
    async fn recursive_builds_paths() {
        let server = fake(vec![
            folder("A", "Ảnh", "R"),
            file("f1", "a.txt", "R", 10),
            file("f2", "b.txt", "A", 20),
            folder("B", "Rỗng", "A"),
        ])
        .await;
        let l = client(&server).list_recursive(&root("R")).await.unwrap();
        assert_eq!(paths(&l), ["a.txt", "Ảnh", "Ảnh/Rỗng", "Ảnh/b.txt"]);
        let b = l.entries.iter().find(|e| e.path == "Ảnh/b.txt").unwrap();
        assert_eq!(b.file.size(), Some(20));
        assert!(l.warnings.is_empty());
    }

    #[tokio::test]
    async fn groups_up_to_50_folders_per_query() {
        let mut files: Vec<Value> = (0..60)
            .map(|i| folder(&format!("F{i}"), &format!("d{i}"), "R"))
            .collect();
        files.push(file("x", "x.bin", "F59", 1));
        let server = fake(files).await;
        let l = client(&server).list_recursive(&root("R")).await.unwrap();
        assert_eq!(l.entries.len(), 61);
        assert!(paths(&l).contains(&"d59/x.bin".to_string()));
        // 1 truy vấn cho R + 2 truy vấn cho 60 thư mục con (50 + 10).
        let n = server.received_requests().await.unwrap().len();
        assert_eq!(n, 3);
    }

    #[tokio::test]
    async fn shortcuts_resolve_skip_broken_and_detect_loops() {
        let server = fake(vec![
            folder("A", "A", "R"),
            file("T", "goc.pdf", "OTHER", 99),
            shortcut("s1", "lối tắt.pdf", "R", "T", "application/pdf"),
            shortcut("s2", "hỏng", "R", "MISSING", "application/pdf"),
            shortcut("s3", "vòng", "A", "R", FOLDER_MIME),
            json!({"id": "R", "name": "root", "mimeType": FOLDER_MIME}),
        ])
        .await;
        let l = client(&server).list_recursive(&root("R")).await.unwrap();
        assert_eq!(paths(&l), ["A", "lối tắt.pdf"]);
        let s = l.entries.iter().find(|e| e.path == "lối tắt.pdf").unwrap();
        assert_eq!(s.file.id, "T");
        assert_eq!(s.file.size(), Some(99));
        assert_eq!(l.warnings.len(), 2, "{:?}", l.warnings);
        assert!(l.warnings.iter().any(|w| w.contains("hỏng")));
        assert!(l.warnings.iter().any(|w| w.contains("vòng lặp")));
    }

    #[tokio::test]
    async fn shared_drive_and_resource_key_params() {
        let server = MockServer::start().await;
        Mock::given(path("/files"))
            .and(query_param("q", "trashed=false and 'F' in parents"))
            .and(query_param("corpora", "drive"))
            .and(query_param("driveId", "D"))
            .and(query_param("supportsAllDrives", "true"))
            .and(query_param("includeItemsFromAllDrives", "true"))
            .and(header("x-goog-drive-resource-keys", "F/key1"))
            .and(query_param_is_missing("pageToken"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "files": [file("a", "a", "F", 1)], "nextPageToken": "p2"
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/files"))
            .and(query_param("pageToken", "p2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "files": [file("b", "b", "F", 2)]
            })))
            .expect(1)
            .mount(&server)
            .await;
        let f = client(&server)
            .list_folder("F", Some("D"), Some("key1"))
            .await
            .unwrap();
        assert_eq!(f.len(), 2);
    }
}
