//! Lỗi Google Drive API và phân loại thử lại.
//!
//! Port từ `(*Fs).shouldRetry` trong rclone/backend/drive/drive.go (MIT).

use std::time::Duration;

/// Lỗi trả về từ Drive API hoặc tầng mạng.
#[derive(Debug, Clone, thiserror::Error)]
pub enum DriveError {
    /// Lỗi mạng: không kết nối được, timeout, đứt kết nối giữa chừng.
    #[error("Lỗi mạng: {0}")]
    Network(String),

    /// Lỗi do Google trả về (theo định dạng `googleapi.Error`).
    #[error("Google Drive trả lỗi {code} ({reason}): {message}")]
    Api {
        code: u16,
        /// `errors[0].reason`, ví dụ `userRateLimitExceeded`.
        reason: String,
        /// `errors[0].message`.
        message: String,
        /// Header `Retry-After` nếu có.
        retry_after: Option<Duration>,
    },

    /// Upload resumable chưa hoàn tất, cần thử lại cả file.
    #[error("Tải lên chưa hoàn tất, mã cuối {0}")]
    IncompleteUpload(u16),

    /// Tác vụ bị huỷ.
    #[error("Đã huỷ")]
    Cancelled,

    #[error("{0}")]
    Other(String),
}

/// Kết quả phân loại một lỗi.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorClass {
    /// Lỗi tạm thời, thử lại với backoff.
    Retry,
    /// Hết hạn mức tải lên 750GB/ngày của tài khoản. Tác vụ phải chờ.
    UploadQuota,
    /// Hết hạn mức tải về (của file hoặc tài khoản). Tác vụ phải chờ.
    DownloadQuota,
    /// Drive đích hết dung lượng lưu trữ.
    StorageFull,
    /// Drive dùng chung vượt giới hạn số file.
    SharedDriveFileLimit,
    /// Lỗi không thử lại được.
    Fatal,
}

impl ErrorClass {
    /// Lỗi hạn mức: tác vụ được đưa về cuối hàng đợi kèm thời điểm chờ.
    pub fn is_quota(self) -> bool {
        matches!(self, ErrorClass::UploadQuota | ErrorClass::DownloadQuota)
    }
}

impl DriveError {
    pub fn reason(&self) -> Option<&str> {
        match self {
            DriveError::Api { reason, .. } => Some(reason.as_str()),
            _ => None,
        }
    }

    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            DriveError::Api { retry_after, .. } => *retry_after,
            _ => None,
        }
    }

    /// Phân loại lỗi, bám theo `shouldRetry` của rclone.
    ///
    /// Khác rclone: rclone chỉ dừng ở lỗi hạn mức khi bật `--drive-stop-on-upload-limit`,
    /// còn ở đây luôn tách riêng để hàng đợi chuyển tác vụ về cuối hàng.
    pub fn classify(&self) -> ErrorClass {
        match self {
            DriveError::Network(_) | DriveError::IncompleteUpload(_) => ErrorClass::Retry,
            DriveError::Cancelled | DriveError::Other(_) => ErrorClass::Fatal,
            DriveError::Api {
                code,
                reason,
                message,
                ..
            } => {
                // Mọi lỗi 5xx đều thử lại.
                if (500..600).contains(code) {
                    return ErrorClass::Retry;
                }
                match reason.as_str() {
                    "rateLimitExceeded" | "userRateLimitExceeded" => {
                        // rclone nhận diện hết hạn mức upload qua đúng chuỗi message này.
                        if message == "User rate limit exceeded." {
                            ErrorClass::UploadQuota
                        } else {
                            ErrorClass::Retry
                        }
                    }
                    "downloadQuotaExceeded" => ErrorClass::DownloadQuota,
                    "quotaExceeded" | "storageQuotaExceeded" => ErrorClass::StorageFull,
                    "teamDriveFileLimitExceeded" => ErrorClass::SharedDriveFileLimit,
                    _ if *code == 429 => ErrorClass::Retry,
                    _ => ErrorClass::Fatal,
                }
            }
        }
    }

    /// Thông báo tiếng Việt dễ hiểu để hiện trong danh sách file lỗi.
    pub fn user_message(&self) -> String {
        match self.classify() {
            ErrorClass::UploadQuota => {
                "Tài khoản đã hết hạn mức tải lên 750GB trong 24 giờ".to_string()
            }
            ErrorClass::DownloadQuota => {
                "Đã vượt hạn mức tải về của Google cho file hoặc tài khoản này".to_string()
            }
            ErrorClass::StorageFull => "Drive đích đã hết dung lượng lưu trữ".to_string(),
            ErrorClass::SharedDriveFileLimit => {
                "Drive dùng chung đã vượt giới hạn số file".to_string()
            }
            _ => match self {
                DriveError::Api { code: 404, .. } => {
                    "Không tìm thấy file/thư mục hoặc tài khoản không có quyền truy cập"
                        .to_string()
                }
                DriveError::Api { code: 403, reason, .. }
                    if reason == "insufficientFilePermissions" || reason == "forbidden" =>
                {
                    "Tài khoản không đủ quyền thực hiện thao tác này".to_string()
                }
                DriveError::Api { code: 401, .. } => {
                    "Phiên đăng nhập đã hết hạn, cần đăng nhập lại tài khoản".to_string()
                }
                // Refresh token bị thu hồi hoặc hết hạn.
                DriveError::Api { reason, .. } if reason == "invalid_grant" => {
                    "Phiên đăng nhập đã hết hạn, cần đăng nhập lại tài khoản".to_string()
                }
                DriveError::Api {
                    reason, ..
                } if reason == "cannotDownloadAbusiveFile" => {
                    "Google gắn cờ file này là có hại; bật xác nhận tải trong Cài đặt để tải".to_string()
                }
                other => other.to_string(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn api(code: u16, reason: &str, message: &str) -> DriveError {
        DriveError::Api {
            code,
            reason: reason.into(),
            message: message.into(),
            retry_after: None,
        }
    }

    #[test]
    fn server_errors_retry() {
        assert_eq!(api(500, "backendError", "x").classify(), ErrorClass::Retry);
        assert_eq!(api(503, "", "").classify(), ErrorClass::Retry);
    }

    #[test]
    fn rate_limit_vs_upload_quota() {
        assert_eq!(
            api(403, "userRateLimitExceeded", "Rate Limit Exceeded").classify(),
            ErrorClass::Retry
        );
        assert_eq!(
            api(403, "userRateLimitExceeded", "User rate limit exceeded.").classify(),
            ErrorClass::UploadQuota
        );
        assert_eq!(
            api(403, "rateLimitExceeded", "Rate Limit Exceeded").classify(),
            ErrorClass::Retry
        );
    }

    #[test]
    fn quota_errors() {
        assert_eq!(
            api(403, "downloadQuotaExceeded", "").classify(),
            ErrorClass::DownloadQuota
        );
        assert_eq!(
            api(403, "storageQuotaExceeded", "").classify(),
            ErrorClass::StorageFull
        );
        assert_eq!(
            api(403, "teamDriveFileLimitExceeded", "").classify(),
            ErrorClass::SharedDriveFileLimit
        );
        assert!(ErrorClass::UploadQuota.is_quota());
        assert!(!ErrorClass::StorageFull.is_quota());
    }

    #[test]
    fn others() {
        assert_eq!(api(404, "notFound", "").classify(), ErrorClass::Fatal);
        assert_eq!(api(429, "", "").classify(), ErrorClass::Retry);
        assert_eq!(DriveError::Network("x".into()).classify(), ErrorClass::Retry);
        assert_eq!(DriveError::Cancelled.classify(), ErrorClass::Fatal);
    }
}
