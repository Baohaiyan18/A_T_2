//! Đăng nhập Google: OAuth 2.0 loopback + PKCE, refresh token lưu trong keyring.
//!
//! Client ID/Secret nhúng lúc build qua biến môi trường `DRIVE_CLIENT_ID`,
//! `DRIVE_CLIENT_SECRET` (không ghi vào mã nguồn).

use std::future::Future;
use std::pin::Pin;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::Rng;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

use crate::drive::client::TokenSource;
use crate::drive::error::DriveError;

pub const SCOPE: &str = "https://www.googleapis.com/auth/drive";
const KEYRING_SERVICE: &str = "drive-manager";
/// Thời gian tối đa chờ người dùng đăng nhập trên trình duyệt.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(300);
/// Làm mới access token khi còn ít hơn chừng này thời gian.
const REFRESH_MARGIN: Duration = Duration::from_secs(60);

#[derive(Clone)]
pub struct OAuth {
    pub client_id: String,
    pub client_secret: String,
    pub auth_url: String,
    pub token_url: String,
    pub revoke_url: String,
    http: reqwest::Client,
}

/// Kết quả đăng nhập.
#[derive(Debug, Clone)]
pub struct Tokens {
    pub access_token: String,
    pub expires_at: Instant,
    pub refresh_token: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct TokenError {
    error: String,
    #[serde(default)]
    error_description: String,
}

impl OAuth {
    pub fn new(client_id: &str, client_secret: &str) -> Self {
        Self {
            client_id: client_id.into(),
            client_secret: client_secret.into(),
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".into(),
            token_url: "https://oauth2.googleapis.com/token".into(),
            revoke_url: "https://oauth2.googleapis.com/revoke".into(),
            http: reqwest::Client::new(),
        }
    }

    /// Cấu hình nhúng lúc build. `None` nếu chưa đặt biến môi trường.
    pub fn from_build_env() -> Option<Self> {
        match (option_env!("DRIVE_CLIENT_ID"), option_env!("DRIVE_CLIENT_SECRET")) {
            (Some(id), Some(secret)) if !id.is_empty() => Some(Self::new(id, secret)),
            _ => None,
        }
    }

    fn authorize_url(&self, redirect: &str, challenge: &str, state: &str) -> String {
        let mut url = reqwest::Url::parse(&self.auth_url).expect("auth_url hợp lệ");
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", redirect)
            .append_pair("response_type", "code")
            .append_pair("scope", SCOPE)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", state)
            // Cần refresh token mỗi lần đăng nhập.
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent");
        url.into()
    }

    /// Đăng nhập: gọi `open` với URL cần mở trên trình duyệt, chờ Google chuyển hướng về.
    pub async fn sign_in(&self, open: impl FnOnce(&str)) -> Result<Tokens, DriveError> {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(io_err)?;
        let redirect = format!("http://127.0.0.1:{}", listener.local_addr().map_err(io_err)?.port());
        let (verifier, challenge) = pkce();
        let state = random_string(32);
        open(&self.authorize_url(&redirect, &challenge, &state));

        let code = tokio::time::timeout(SIGN_IN_TIMEOUT, wait_for_code(&listener, &state))
            .await
            .map_err(|_| DriveError::Other("Hết thời gian chờ đăng nhập".into()))??;

        let resp: TokenResponse = self
            .token_request(&[
                ("grant_type", "authorization_code"),
                ("code", &code),
                ("redirect_uri", &redirect),
                ("code_verifier", &verifier),
            ])
            .await?;
        let refresh_token = resp
            .refresh_token
            .ok_or_else(|| DriveError::Other("Google không trả về refresh token".into()))?;
        Ok(Tokens {
            access_token: resp.access_token,
            expires_at: Instant::now() + Duration::from_secs(resp.expires_in),
            refresh_token,
        })
    }

    /// Lấy access token mới từ refresh token. Trả về (token, thời điểm hết hạn).
    pub async fn refresh(&self, refresh_token: &str) -> Result<(String, Instant), DriveError> {
        let resp: TokenResponse = self
            .token_request(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token),
            ])
            .await?;
        Ok((
            resp.access_token,
            Instant::now() + Duration::from_secs(resp.expires_in),
        ))
    }

    /// Thu hồi token trên Google.
    pub async fn revoke(&self, token: &str) -> Result<(), DriveError> {
        let resp = self
            .http
            .post(&self.revoke_url)
            .form(&[("token", token)])
            .send()
            .await
            .map_err(|e| DriveError::Network(e.to_string()))?;
        // 400 = token đã không còn hiệu lực, coi như đã thu hồi.
        if resp.status().is_success() || resp.status().as_u16() == 400 {
            Ok(())
        } else {
            Err(token_error(resp).await)
        }
    }

    async fn token_request(&self, params: &[(&str, &str)]) -> Result<TokenResponse, DriveError> {
        let mut form = vec![
            ("client_id", self.client_id.as_str()),
            ("client_secret", self.client_secret.as_str()),
        ];
        form.extend_from_slice(params);
        let resp = self
            .http
            .post(&self.token_url)
            .form(&form)
            .send()
            .await
            .map_err(|e| DriveError::Network(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(token_error(resp).await);
        }
        resp.json()
            .await
            .map_err(|e| DriveError::Other(format!("Phản hồi token không hợp lệ: {e}")))
    }
}

async fn token_error(resp: reqwest::Response) -> DriveError {
    let code = resp.status().as_u16();
    let text = resp.text().await.unwrap_or_default();
    let (reason, message) = match serde_json::from_str::<TokenError>(&text) {
        Ok(e) => (e.error, e.error_description),
        Err(_) => (String::new(), text),
    };
    DriveError::Api {
        code,
        reason,
        message,
        retry_after: None,
    }
}

fn io_err(e: std::io::Error) -> DriveError {
    DriveError::Other(format!("Không mở được cổng nhận đăng nhập: {e}"))
}

fn random_string(len: usize) -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    let mut rng = rand::rng();
    (0..len)
        .map(|_| CHARS[rng.random_range(0..CHARS.len())] as char)
        .collect()
}

fn challenge_of(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

/// Sinh cặp (code_verifier, code_challenge) theo RFC 7636, phương thức S256.
fn pkce() -> (String, String) {
    let verifier = random_string(64);
    let challenge = challenge_of(&verifier);
    (verifier, challenge)
}

/// Kết quả đọc một request gửi về địa chỉ loopback.
#[derive(Debug, PartialEq)]
enum Callback {
    Code(String),
    Denied(String),
    /// Request không liên quan (ví dụ favicon) hoặc sai `state`.
    Ignore,
}

/// Đọc request line `GET /?code=..&state=.. HTTP/1.1`.
fn parse_callback(request: &str, state: &str) -> Callback {
    let Some(target) = request.lines().next().and_then(|l| l.split(' ').nth(1)) else {
        return Callback::Ignore;
    };
    let Ok(url) = reqwest::Url::parse(&format!("http://127.0.0.1{target}")) else {
        return Callback::Ignore;
    };
    let get = |k: &str| {
        url.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    if get("state").as_deref() != Some(state) {
        return Callback::Ignore;
    }
    match (get("code"), get("error")) {
        (Some(code), _) => Callback::Code(code),
        (None, Some(err)) => Callback::Denied(err),
        _ => Callback::Ignore,
    }
}

async fn wait_for_code(listener: &TcpListener, state: &str) -> Result<String, DriveError> {
    loop {
        let (mut sock, _) = listener.accept().await.map_err(io_err)?;
        let mut buf = vec![0u8; 8192];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let result = parse_callback(&String::from_utf8_lossy(&buf[..n]), state);
        let (status, msg) = match &result {
            Callback::Code(_) => ("200 OK", "Đăng nhập thành công. Bạn có thể đóng tab này và quay lại Drive Manager."),
            Callback::Denied(_) => ("200 OK", "Đăng nhập đã bị huỷ. Bạn có thể đóng tab này."),
            Callback::Ignore => ("404 Not Found", ""),
        };
        let body = format!("<!doctype html><meta charset=\"utf-8\"><p>{msg}</p>");
        let resp = format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let _ = sock.write_all(resp.as_bytes()).await;
        let _ = sock.shutdown().await;
        match result {
            Callback::Code(c) => return Ok(c),
            Callback::Denied(e) => {
                return Err(DriveError::Other(format!("Người dùng từ chối đăng nhập ({e})")));
            }
            Callback::Ignore => continue,
        }
    }
}

// ---- Keyring ----

fn entry(account: &str) -> Result<keyring::Entry, DriveError> {
    keyring::Entry::new(KEYRING_SERVICE, account)
        .map_err(|e| DriveError::Other(format!("Lỗi keyring: {e}")))
}

pub fn save_refresh_token(account: &str, token: &str) -> Result<(), DriveError> {
    entry(account)?
        .set_password(token)
        .map_err(|e| DriveError::Other(format!("Không lưu được token vào keyring: {e}")))
}

pub fn load_refresh_token(account: &str) -> Result<Option<String>, DriveError> {
    match entry(account)?.get_password() {
        Ok(t) => Ok(Some(t)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(DriveError::Other(format!("Không đọc được token từ keyring: {e}"))),
    }
}

pub fn delete_refresh_token(account: &str) -> Result<(), DriveError> {
    match entry(account)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(DriveError::Other(format!("Không xoá được token khỏi keyring: {e}"))),
    }
}

// ---- TokenSource ----

/// Cấp access token cho `drive::Client`, tự làm mới khi gần hết hạn.
pub struct Authenticator {
    oauth: OAuth,
    refresh_token: String,
    cached: tokio::sync::Mutex<Option<(String, Instant)>>,
}

impl Authenticator {
    pub fn new(oauth: OAuth, refresh_token: String) -> Self {
        Self {
            oauth,
            refresh_token,
            cached: tokio::sync::Mutex::new(None),
        }
    }

    /// Dùng luôn access token vừa nhận khi đăng nhập.
    pub fn from_tokens(oauth: OAuth, t: Tokens) -> Self {
        Self {
            oauth,
            refresh_token: t.refresh_token,
            cached: tokio::sync::Mutex::new(Some((t.access_token, t.expires_at))),
        }
    }

    async fn get(&self) -> Result<String, DriveError> {
        // Giữ khoá trong lúc làm mới để các request song song không cùng làm mới.
        let mut cached = self.cached.lock().await;
        if let Some((tok, exp)) = cached.as_ref() {
            if Instant::now() + REFRESH_MARGIN < *exp {
                return Ok(tok.clone());
            }
        }
        let (tok, exp) = self.oauth.refresh(&self.refresh_token).await?;
        *cached = Some((tok.clone(), exp));
        Ok(tok)
    }
}

impl TokenSource for Authenticator {
    fn access_token(&self) -> Pin<Box<dyn Future<Output = Result<String, DriveError>> + Send + '_>> {
        Box::pin(self.get())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_string_contains, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn oauth(server: &MockServer) -> OAuth {
        let mut o = OAuth::new("cid", "secret");
        o.auth_url = format!("{}/auth", server.uri());
        o.token_url = format!("{}/token", server.uri());
        o.revoke_url = format!("{}/revoke", server.uri());
        o
    }

    #[test]
    fn pkce_rfc7636_vector() {
        assert_eq!(
            challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let (v, c) = pkce();
        assert_eq!(v.len(), 64);
        assert_eq!(c, challenge_of(&v));
    }

    #[test]
    fn parses_callback() {
        let req = "GET /?state=s1&code=4%2F0Ab&scope=x HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert_eq!(parse_callback(req, "s1"), Callback::Code("4/0Ab".into()));
        assert_eq!(parse_callback(req, "khac"), Callback::Ignore);
        assert_eq!(
            parse_callback("GET /?error=access_denied&state=s1 HTTP/1.1", "s1"),
            Callback::Denied("access_denied".into())
        );
        assert_eq!(parse_callback("GET /favicon.ico HTTP/1.1", "s1"), Callback::Ignore);
    }

    /// Giả lập trình duyệt: đọc URL đăng nhập rồi gọi về địa chỉ loopback.
    fn fake_browser(state_override: Option<&'static str>) -> impl FnOnce(&str) {
        move |url: &str| {
            let url = reqwest::Url::parse(url).unwrap();
            let q = |k: &str| url.query_pairs().find(|(n, _)| n == k).unwrap().1.into_owned();
            assert_eq!(q("code_challenge_method"), "S256");
            assert_eq!(q("scope"), SCOPE);
            let redirect = q("redirect_uri");
            let state = state_override.map(String::from).unwrap_or_else(|| q("state"));
            tokio::spawn(async move {
                let c = reqwest::Client::new();
                let _ = c.get(format!("{redirect}/favicon.ico")).send().await;
                let _ = c
                    .get(format!("{redirect}/?state={state}&code=thecode"))
                    .send()
                    .await;
            });
        }
    }

    #[tokio::test]
    async fn sign_in_exchanges_code_with_verifier() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .and(body_string_contains("grant_type=authorization_code"))
            .and(body_string_contains("code=thecode"))
            .and(body_string_contains("code_verifier="))
            .and(body_string_contains("client_secret=secret"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "at", "expires_in": 3599, "refresh_token": "rt",
                "token_type": "Bearer"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let t = oauth(&server).sign_in(fake_browser(None)).await.unwrap();
        assert_eq!(t.access_token, "at");
        assert_eq!(t.refresh_token, "rt");
    }

    #[tokio::test]
    async fn wrong_state_is_ignored() {
        let server = MockServer::start().await;
        let o = oauth(&server);
        let r = tokio::time::timeout(
            Duration::from_millis(500),
            o.sign_in(fake_browser(Some("gia-mao"))),
        )
        .await;
        assert!(r.is_err(), "không được nhận mã khi sai state");
    }

    #[tokio::test]
    async fn authenticator_caches_and_refreshes() {
        let server = MockServer::start().await;
        Mock::given(path("/token"))
            .and(body_string_contains("grant_type=refresh_token"))
            .and(body_string_contains("refresh_token=rt"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "new", "expires_in": 3599
            })))
            .expect(1)
            .mount(&server)
            .await;
        let a = Authenticator::new(oauth(&server), "rt".into());
        assert_eq!(a.access_token().await.unwrap(), "new");
        assert_eq!(a.access_token().await.unwrap(), "new");
    }

    #[tokio::test]
    async fn expired_refresh_token_is_reported() {
        let server = MockServer::start().await;
        Mock::given(path("/token"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": "invalid_grant", "error_description": "Token has been expired or revoked."
            })))
            .mount(&server)
            .await;
        let err = Authenticator::new(oauth(&server), "rt".into())
            .access_token()
            .await
            .unwrap_err();
        assert_eq!(err.reason(), Some("invalid_grant"));
        assert!(err.user_message().contains("đăng nhập lại"));
    }

    /// Chạm vào keyring thật của hệ điều hành: `cargo test -- --ignored keyring`.
    #[test]
    #[ignore]
    fn keyring_round_trip() {
        let acc = "test@drive-manager.invalid";
        save_refresh_token(acc, "rt-123").unwrap();
        assert_eq!(load_refresh_token(acc).unwrap().as_deref(), Some("rt-123"));
        delete_refresh_token(acc).unwrap();
        assert_eq!(load_refresh_token(acc).unwrap(), None);
    }
}
