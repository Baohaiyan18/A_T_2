//! Đọc ID (và resourceKey) từ link Google Drive người dùng dán vào.

/// Kết quả đọc một link Drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveLink {
    pub id: String,
    /// `resourcekey` của các file chia sẻ qua link cũ (trước 2021).
    pub resource_key: Option<String>,
}

fn is_id_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_'
}

fn valid_id(s: &str) -> bool {
    // ID Drive thường dài 19–44 ký tự; "root" là ID đặc biệt.
    s == "root" || (s.len() >= 10 && s.chars().all(is_id_char))
}

fn take_id(s: &str) -> &str {
    let end = s.find(|c: char| !is_id_char(c)).unwrap_or(s.len());
    &s[..end]
}

fn query_param<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    let q = url.split_once('?')?.1;
    let q = q.split('#').next().unwrap_or(q);
    q.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=')?;
        (k.eq_ignore_ascii_case(name) && !v.is_empty()).then_some(v)
    })
}

/// Đọc link Drive. Hỗ trợ:
/// - `https://drive.google.com/drive/folders/<id>` (kể cả `/drive/u/1/folders/<id>`)
/// - `https://drive.google.com/file/d/<id>/view`
/// - `https://drive.google.com/open?id=<id>`, `.../uc?id=<id>`
/// - `https://docs.google.com/document/d/<id>/edit` (và spreadsheets, presentation)
/// - ID trần
pub fn parse(input: &str) -> Option<DriveLink> {
    let s = input.trim();
    if s.is_empty() {
        return None;
    }
    let resource_key = query_param(s, "resourcekey").map(str::to_string);

    if !s.contains('/') && !s.contains('?') {
        return valid_id(s).then(|| DriveLink {
            id: s.to_string(),
            resource_key,
        });
    }

    for marker in ["/folders/", "/d/"] {
        if let Some(pos) = s.find(marker) {
            let id = take_id(&s[pos + marker.len()..]);
            if valid_id(id) {
                return Some(DriveLink {
                    id: id.to_string(),
                    resource_key,
                });
            }
        }
    }

    if let Some(id) = query_param(s, "id").map(take_id) {
        if valid_id(id) {
            return Some(DriveLink {
                id: id.to_string(),
                resource_key,
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "1AbCdEfGhIjKlMnOpQrStUvWxYz_-123";

    fn id(s: &str) -> Option<String> {
        parse(s).map(|l| l.id)
    }

    #[test]
    fn folder_links() {
        assert_eq!(id(&format!("https://drive.google.com/drive/folders/{ID}")).as_deref(), Some(ID));
        assert_eq!(
            id(&format!("https://drive.google.com/drive/u/2/folders/{ID}?usp=sharing")).as_deref(),
            Some(ID)
        );
    }

    #[test]
    fn file_and_doc_links() {
        assert_eq!(id(&format!("https://drive.google.com/file/d/{ID}/view?usp=drive_link")).as_deref(), Some(ID));
        assert_eq!(id(&format!("https://docs.google.com/spreadsheets/d/{ID}/edit#gid=0")).as_deref(), Some(ID));
        assert_eq!(id(&format!("https://drive.google.com/open?id={ID}")).as_deref(), Some(ID));
        assert_eq!(id(&format!("https://drive.google.com/uc?export=download&id={ID}")).as_deref(), Some(ID));
    }

    #[test]
    fn resource_key_and_bare_id() {
        let l = parse(&format!("https://drive.google.com/drive/folders/{ID}?resourcekey=0-abc")).unwrap();
        assert_eq!(l.resource_key.as_deref(), Some("0-abc"));
        assert_eq!(id(ID).as_deref(), Some(ID));
        assert_eq!(id("  root "), Some("root".into()));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse(""), None);
        assert_eq!(parse("https://example.com/abc"), None);
        assert_eq!(parse("short"), None);
    }
}
