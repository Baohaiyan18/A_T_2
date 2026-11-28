//! Client Google Drive API v3.
//!
//! Phần lớn logic được port từ backend `drive` của rclone
//! (https://github.com/rclone/rclone, giấy phép MIT). Xem `NOTICE` ở thư mục gốc.

pub mod about;
pub mod client;
pub mod encoding;
pub mod error;
pub mod link;
pub mod list;
pub mod pacer;

/// MIME type của thư mục trên Drive.
pub const FOLDER_MIME: &str = "application/vnd.google-apps.folder";
/// MIME type của shortcut.
pub const SHORTCUT_MIME: &str = "application/vnd.google-apps.shortcut";
/// Trường lấy về khi liệt kê (`partialFields` trong rclone).
pub const PARTIAL_FIELDS: &str = "id,name,size,md5Checksum,trashed,modifiedTime,createdTime,mimeType,parents,webViewLink,shortcutDetails,exportLinks,resourceKey";
/// Dưới ngưỡng này upload một lần, từ ngưỡng này trở lên upload resumable.
pub const UPLOAD_CUTOFF: u64 = 8 * 1024 * 1024;
/// Kích thước khối upload mặc định.
pub const DEFAULT_CHUNK_SIZE: u64 = 8 * 1024 * 1024;
/// Số mục mỗi trang khi liệt kê.
pub const LIST_PAGE_SIZE: u32 = 1000;
/// Số thư mục gộp trong một truy vấn khi liệt kê đệ quy.
pub const LIST_GROUPING: usize = 50;
/// Tải đa luồng cho file từ ngưỡng này.
pub const MULTI_THREAD_CUTOFF: u64 = 256 * 1024 * 1024;
/// Số luồng cho một file lớn.
pub const MULTI_THREAD_STREAMS: usize = 4;
/// Kích thước mỗi khối khi tải đa luồng.
pub const MULTI_THREAD_CHUNK: u64 = 64 * 1024 * 1024;
