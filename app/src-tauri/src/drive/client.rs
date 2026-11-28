//! Client HTTP cho Google Drive API v3.
//!
//! Mọi request đi qua `Pacer` của tài khoản; lỗi JSON của Google được đổi thành
//! `DriveError` để `classify` quyết định có thử lại hay không.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use reqwest::{Method, Response};
use serde::de::DeserializeOwned;
use serde::Deserialize;

use super::error::DriveError;
use super::pacer::Pacer;

pub const API_BASE: &str = "https://www.googleapis.com/drive/v3";

/// Nguồn access token của một tài khoản (OAuth nối vào đây).
pub trait TokenSource: Send + Sync {
    fn access_token(&self) -> Pin<Box<dyn Future<Output = Result<String, DriveError>> + Send + '_>>;
}

/// Client của một tài khoản.
pub struct Client {
    http: reqwest::Client,
    pacer: Pacer,
    base: String,
    tokens: Arc<dyn TokenSource>,
}

impl Client {
    pub fn new(tokens: Arc<dyn TokenSource>) -> Self {
        Self::with_options(tokens, Pacer::default(), API_BASE)
    }

    pub fn with_options(tokens: Arc<dyn TokenSource>, pacer: Pacer, base: &str) -> Self {
        Self {
            http: reqwest::Client::new(),
            pacer,
            base: base.trim_end_matches('/').to_string(),
            tokens,
        }
    }

    /// Gọi một endpoint JSON, có giới hạn tốc độ và thử lại.
    ///
    /// `path` tính từ gốc API, ví dụ `"/files"`.
    pub async fn call_json<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
        body: Option<&serde_json::Value>,
    ) -> Result<T, DriveError> {
        let url = format!("{}{}", self.base, path);
        self.pacer
            .call(|| async {
                let token = self.tokens.access_token().await?;
                let mut req = self
                    .http
                    .request(method.clone(), &url)
                    .bearer_auth(token)
                    .query(query);
                for (k, v) in headers {
                    req = req.header(*k, *v);
                }
                if let Some(b) = body {
                    req = req.json(b);
                }
                let resp = check(req.send().await.map_err(net_err)?).await?;
                resp.json::<T>().await.map_err(net_err)
            })
            .await
    }
}

fn net_err(e: reqwest::Error) -> DriveError {
    if e.is_decode() {
        DriveError::Other(format!("Phản hồi không hợp lệ: {e}"))
    } else {
        DriveError::Network(e.to_string())
    }
}

#[derive(Deserialize)]
struct ErrorBody {
    error: ErrorInner,
}

#[derive(Deserialize)]
struct ErrorInner {
    #[serde(default)]
    message: String,
    #[serde(default)]
    errors: Vec<ErrorItem>,
}

#[derive(Deserialize)]
struct ErrorItem {
    #[serde(default)]
    reason: String,
    #[serde(default)]
    message: String,
}

/// Trả về response nếu mã 2xx, ngược lại đổi thành `DriveError::Api`.
pub(crate) async fn check(resp: Response) -> Result<Response, DriveError> {
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let text = resp.text().await.unwrap_or_default();
    let (reason, message) = match serde_json::from_str::<ErrorBody>(&text) {
        Ok(b) => match b.error.errors.into_iter().next() {
            Some(it) => (it.reason, it.message),
            None => (String::new(), b.error.message),
        },
        Err(_) => (String::new(), text),
    };
    Err(DriveError::Api {
        code: status.as_u16(),
        reason,
        message,
        retry_after,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::drive::error::ErrorClass;
    use wiremock::matchers::{header, method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    struct Fixed;
    impl TokenSource for Fixed {
        fn access_token(
            &self,
        ) -> Pin<Box<dyn Future<Output = Result<String, DriveError>> + Send + '_>> {
            Box::pin(async { Ok("tok".to_string()) })
        }
    }

    pub(crate) fn client(server: &MockServer) -> Client {
        let pacer = Pacer::new(Duration::from_millis(1), 100, 10);
        Client::with_options(Arc::new(Fixed), pacer, &server.uri())
    }

    fn google_err(code: u16, reason: &str, message: &str) -> ResponseTemplate {
        ResponseTemplate::new(code).set_body_json(serde_json::json!({
            "error": {"code": code, "message": message,
                      "errors": [{"reason": reason, "message": message}]}
        }))
    }

    async fn get(c: &Client) -> Result<serde_json::Value, DriveError> {
        c.call_json(Method::GET, "/about", &[("fields", "user")], &[], None)
            .await
    }

    #[tokio::test]
    async fn sends_token_and_parses_json() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/about"))
            .and(query_param("fields", "user"))
            .and(header("authorization", "Bearer tok"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"a": 1})))
            .expect(1)
            .mount(&server)
            .await;
        assert_eq!(get(&client(&server)).await.unwrap()["a"], 1);
    }

    #[tokio::test]
    async fn retries_rate_limit_then_succeeds() {
        let server = MockServer::start().await;
        Mock::given(path("/about"))
            .respond_with(
                google_err(429, "rateLimitExceeded", "Rate Limit Exceeded")
                    .insert_header("retry-after", "0"),
            )
            .up_to_n_times(2)
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(path("/about"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
            .expect(1)
            .mount(&server)
            .await;
        assert!(get(&client(&server)).await.is_ok());
    }

    #[tokio::test]
    async fn upload_quota_stops_immediately() {
        let server = MockServer::start().await;
        Mock::given(path("/about"))
            .respond_with(google_err(
                403,
                "userRateLimitExceeded",
                "User rate limit exceeded.",
            ))
            .expect(1)
            .mount(&server)
            .await;
        let err = get(&client(&server)).await.unwrap_err();
        assert_eq!(err.classify(), ErrorClass::UploadQuota);
    }

    #[tokio::test]
    async fn non_json_error_body() {
        let server = MockServer::start().await;
        Mock::given(path("/about"))
            .respond_with(ResponseTemplate::new(404).set_body_string("Not Found"))
            .mount(&server)
            .await;
        match get(&client(&server)).await.unwrap_err() {
            DriveError::Api { code, message, .. } => {
                assert_eq!(code, 404);
                assert_eq!(message, "Not Found");
            }
            e => panic!("sai loại lỗi: {e:?}"),
        }
    }
}
