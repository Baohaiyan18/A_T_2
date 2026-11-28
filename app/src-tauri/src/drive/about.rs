//! Thông tin tài khoản (`about.get`) và danh sách Drive dùng chung (`drives.list`).

use reqwest::Method;
use serde::Deserialize;

use super::client::Client;
use super::error::DriveError;

#[derive(Debug, Clone, PartialEq)]
pub struct About {
    pub email: String,
    pub display_name: String,
    pub photo_link: Option<String>,
    /// Dung lượng đã dùng (byte).
    pub usage: u64,
    /// Tổng dung lượng (byte). `None` = không giới hạn.
    pub limit: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SharedDrive {
    pub id: String,
    pub name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AboutResp {
    user: User,
    #[serde(default)]
    storage_quota: Quota,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct User {
    #[serde(default)]
    display_name: String,
    email_address: String,
    photo_link: Option<String>,
}

/// Google trả các số int64 dưới dạng chuỗi.
#[derive(Deserialize, Default)]
struct Quota {
    limit: Option<String>,
    usage: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveList {
    #[serde(default)]
    drives: Vec<SharedDrive>,
    next_page_token: Option<String>,
}

fn parse_num(s: Option<String>) -> Option<u64> {
    s.and_then(|v| v.parse().ok())
}

impl Client {
    pub async fn about(&self) -> Result<About, DriveError> {
        let r: AboutResp = self
            .call_json(
                Method::GET,
                "/about",
                &[(
                    "fields",
                    "user(displayName,emailAddress,photoLink),storageQuota(limit,usage)",
                )],
                &[],
                None,
            )
            .await?;
        Ok(About {
            email: r.user.email_address,
            display_name: r.user.display_name,
            photo_link: r.user.photo_link,
            usage: parse_num(r.storage_quota.usage).unwrap_or(0),
            limit: parse_num(r.storage_quota.limit),
        })
    }

    /// Mọi Drive dùng chung mà tài khoản là thành viên.
    pub async fn shared_drives(&self) -> Result<Vec<SharedDrive>, DriveError> {
        let mut out = Vec::new();
        let mut page: Option<String> = None;
        loop {
            let mut query = vec![
                ("pageSize", "100"),
                ("fields", "nextPageToken,drives(id,name)"),
            ];
            if let Some(p) = &page {
                query.push(("pageToken", p.as_str()));
            }
            let r: DriveList = self
                .call_json(Method::GET, "/drives", &query, &[], None)
                .await?;
            out.extend(r.drives);
            match r.next_page_token {
                Some(p) if !p.is_empty() => page = Some(p),
                _ => return Ok(out),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drive::client::tests::client;
    use wiremock::matchers::{path, query_param, query_param_is_missing};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn about_parses_quota() {
        let server = MockServer::start().await;
        Mock::given(path("/about"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "user": {"displayName": "An", "emailAddress": "an@example.com",
                         "photoLink": "https://p"},
                "storageQuota": {"limit": "16106127360", "usage": "1024"}
            })))
            .mount(&server)
            .await;
        let a = client(&server).about().await.unwrap();
        assert_eq!(a.email, "an@example.com");
        assert_eq!(a.usage, 1024);
        assert_eq!(a.limit, Some(16106127360));
    }

    #[tokio::test]
    async fn about_unlimited_storage() {
        let server = MockServer::start().await;
        Mock::given(path("/about"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "user": {"emailAddress": "x@corp.vn"},
                "storageQuota": {"usage": "5"}
            })))
            .mount(&server)
            .await;
        let a = client(&server).about().await.unwrap();
        assert_eq!(a.limit, None);
        assert_eq!(a.photo_link, None);
    }

    #[tokio::test]
    async fn shared_drives_follows_pages() {
        let server = MockServer::start().await;
        Mock::given(path("/drives"))
            .and(query_param_is_missing("pageToken"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "drives": [{"id": "d1", "name": "Kế toán"}], "nextPageToken": "p2"
            })))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(path("/drives"))
            .and(query_param("pageToken", "p2"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "drives": [{"id": "d2", "name": "Kho"}]
            })))
            .expect(1)
            .mount(&server)
            .await;
        let d = client(&server).shared_drives().await.unwrap();
        assert_eq!(d.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["d1", "d2"]);
    }
}
