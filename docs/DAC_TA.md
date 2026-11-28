# Đặc tả phần mềm quản lý Google Drive (tên tạm: Drive Manager)

Phiên bản đặc tả: 0.1 — 19/11/2026
Phạm vi: dùng nội bộ, Windows + macOS (Intel và Apple Silicon), giao diện tiếng Việt, có chế độ sáng/tối.

---

## 1. Các quyết định đã chốt

| Mục | Quyết định |
|---|---|
| Công nghệ | Tauri 2 (lõi Rust) + giao diện web (Svelte + TypeScript) |
| Truy cập Drive | Gọi **Google Drive API v3 trực tiếp** bằng Rust. Logic được port từ backend `drive` của rclone (giấy phép MIT, ghi công trong `NOTICE`). Không đóng gói file chạy rclone |
| Tài khoản | Gmail cá nhân + Google Workspace, hỗ trợ Drive dùng chung (Shared Drives) |
| Phát hành | Không ký số. macOS: System Settings → Privacy & Security → "Open Anyway". Windows: SmartScreen → "More info" → "Run anyway" |
| OAuth | Project Google Cloud riêng, User type **External**, trạng thái **In production, không xin xét duyệt** (tránh token hết hạn sau 7 ngày) |
| Google Docs/Sheets/Slides khi tải về | Người dùng tích chọn: Office (docx/xlsx/pptx) và/hoặc PDF |
| File trùng tên trong cùng folder Drive | Đổi tên: `ten (1).ext`, `ten (2).ext` |
| Shortcut | Tải nội dung file gốc |
| Nguồn sao chép Drive → Drive | Chỉ link folder |
| Tài khoản đích không có quyền đọc nguồn | Báo lỗi, không tải vòng qua máy |
| "Gồm thư mục con" | Có tích: sao chép toàn bộ, giữ cấu trúc. Bỏ tích: chỉ file ở cấp đầu |
| Tải lên bỏ "giữ cấu trúc" | Mọi file vào một folder, trùng tên thì đổi tên |
| ZIP | Tên theo tên thư mục, chế độ chỉ đóng gói (không nén), ZIP64 khi > 4GB, xoá file tạm sau khi tải lên |
| Đồng bộ | **2 chiều**, chạy ngầm ở khay hệ thống, khởi động cùng máy |
| Hàng đợi | Tuần tự từng tác vụ, không phân biệt tài khoản. Đồng bộ chạy làn riêng, song song với hàng đợi |
| Link chia sẻ | Hiện trong lịch sử. Bị chặn chia sẻ thì báo lỗi |

---

## 2. Kiến trúc

```
┌──────────────────── Giao diện (Svelte, WebView) ────────────────────┐
│ Trang chủ │ Tải về │ Sao chép │ Tải lên │ Đồng bộ │ Tài khoản │ Cài đặt │
└───────────────────────────── IPC (Tauri) ───────────────────────────┘
┌─────────────────────────────── Lõi Rust ────────────────────────────┐
│ auth      OAuth loopback + PKCE, lưu refresh token trong keyring    │
│ drive     Client Drive API v3 (port từ rclone)                      │
│   ├ pacer      giới hạn tốc độ + backoff (pacer.GoogleDrive)        │
│   ├ retry      phân loại lỗi (shouldRetry)                          │
│   ├ list       liệt kê, đệ quy song song (list / ListR)             │
│   ├ download   tải thường + đa luồng theo Range                     │
│   ├ export     xuất Google Docs (exportFormats)                     │
│   ├ upload     một lần (< 8MB) + resumable theo khối                │
│   ├ copy       sao chép trên máy chủ (files.copy)                   │
│   ├ share      tạo quyền anyone/reader                              │
│   ├ changes    Changes API (startPageToken / changes.list)          │
│   └ encoding   mã hoá ký tự cấm trên Windows                        │
│ engine    hàng đợi, bộ lập lịch luồng, thống kê tốc độ              │
│ tasks     download / copy / upload / zip                            │
│ sync      theo dõi máy (notify) + Changes API + CSDL trạng thái     │
│ store     SQLite: tài khoản, hàng đợi, lịch sử, thống kê, lỗi        │
└─────────────────────────────────────────────────────────────────────┘
```

---

## 3. Phần port từ rclone (bám theo mã nguồn)

Tham chiếu: `rclone/backend/drive/drive.go`, `upload.go`, `lib/pacer/pacers.go`, `lib/pacer/pacer.go`, `fs/operations/multithread.go`, `lib/encoder`.

### 3.1 Hằng số mặc định

| Tên | Giá trị | Nguồn rclone |
|---|---|---|
| Pacer min sleep | 100ms | `defaultMinSleep` |
| Pacer burst | 100 | `defaultBurst` |
| Số lần thử lại thấp tầng | 10 | `--low-level-retries` |
| Upload cutoff (dưới mức này upload một lần) | 8MB | `upload_cutoff` |
| Upload chunk size | 8MB (đề xuất cho người dùng nâng lên 64–256MB, phải là luỹ thừa của 2, tối thiểu 256KB) | `chunk_size` |
| List page size | 1000 | `list_chunk` |
| Số folder gộp mỗi truy vấn đệ quy | 50 | `listRGrouping` |
| Đa luồng tải về: ngưỡng | 256MB | `--multi-thread-cutoff` |
| Đa luồng tải về: số luồng/file | 4 | `--multi-thread-streams` |
| Đa luồng tải về: khối | 64MB | `--multi-thread-chunk-size` |
| Trường lấy về khi liệt kê | `id,name,size,md5Checksum,trashed,modifiedTime,createdTime,mimeType,parents,webViewLink,shortcutDetails,exportLinks,resourceKey` | `partialFields` |

### 3.2 Pacer (giới hạn tốc độ request)
- Bình thường: token bucket, mỗi `minSleep` thêm 1 token, tối đa `burst` token.
- Khi lỗi cần thử lại lần thứ n: chờ `2^(min(n,5)-1)` giây + ngẫu nhiên 0–1000ms (1, 2, 4, 8, 16, 16 giây).
- Nếu máy chủ trả `Retry-After`: chờ đúng thời gian đó (không ít hơn `minSleep`).
- Thử lại tối đa 10 lần.
- **Mỗi tài khoản một pacer riêng**, dùng chung cho mọi tác vụ của tài khoản đó.

### 3.3 Phân loại lỗi (`shouldRetry`)
| Lỗi | Xử lý |
|---|---|
| Lỗi mạng, timeout, 5xx | Thử lại |
| 403/429 `rateLimitExceeded`, `userRateLimitExceeded` | Thử lại với backoff |
| 403 `userRateLimitExceeded` + message `User rate limit exceeded.` khi upload | **Hết hạn mức 750GB/ngày** → dừng tác vụ, chuyển cuối hàng đợi, gắn "chờ đến" |
| `downloadQuotaExceeded` | Hết hạn mức tải về của file/tài khoản → giống trên |
| `storageQuotaExceeded`, `quotaExceeded` | Drive đích hết dung lượng → lỗi, không thử lại |
| `teamDriveFileLimitExceeded` | Drive dùng chung vượt 400.000 file → lỗi |
| `cannotDownloadAbusiveFile` | Thử lại với `acknowledgeAbuse=true` (tuỳ chọn trong Cài đặt) |
| 404 trong lúc upload resumable | Bắt đầu upload lại từ đầu |

### 3.4 Liệt kê
- Truy vấn: `trashed=false and ('ID1' in parents or 'ID2' in parents …)`, `supportsAllDrives=true`, `includeItemsFromAllDrives=true`; với Drive dùng chung thêm `corpora=drive&driveId=…`.
- Đệ quy song song: gộp tối đa 50 folder mỗi truy vấn.
- Folder chia sẻ qua link có `resourceKey` → gửi header `X-Goog-Drive-Resource-Keys: id/key`.
- Shortcut: đọc `shortcutDetails.targetId`, lấy thông tin file gốc; shortcut hỏng thì bỏ qua và ghi cảnh báo; phát hiện vòng lặp shortcut folder.

### 3.5 Tải về
- File thường: `GET files/{id}?alt=media`.
- File ≥ 256MB: chia khối 64MB, tải 4 luồng bằng header `Range`, ghi thẳng vào đúng vị trí trong file.
- Google Docs: dùng `exportLinks[mime]`. Không hỗ trợ Range, dung lượng chỉ biết sau khi tải xong.
- Kiểm tra MD5 sau khi tải (tuỳ chọn).

### 3.6 Tải lên
- < 8MB: `files.create` dạng multipart một lần.
- ≥ 8MB: resumable: `POST /upload/drive/v3/files?uploadType=resumable` → lấy `Location` → gửi từng khối `Content-Range: bytes a-b/total`; mã 308 = tiếp tục; 200/201 = xong.
- Cập nhật phiên bản mới của file đã có (đồng bộ): `PATCH /upload/drive/v3/files/{id}`.
- Đặt `modifiedTime` theo thời gian sửa đổi của file trên máy.

### 3.7 Sao chép Drive → Drive
- `files.copy` từng file vào folder đích (chạy trên máy chủ Google). Folder phải tự tạo lại theo cấu trúc.
- Tài khoản đích phải đọc được nguồn. Kiểm tra trước bằng `files.get` folder nguồn bằng tài khoản đích; lỗi 404/403 → báo "Tài khoản đích không có quyền đọc thư mục nguồn".
- Google Docs sao chép giữ nguyên dạng Google Docs.

### 3.8 Link chia sẻ công khai
- `permissions.create {role: reader, type: anyone, allowFileDiscovery: false}`.
- Link: `https://drive.google.com/drive/folders/{id}` (folder) hoặc `https://drive.google.com/file/d/{id}/view` (file).

### 3.9 Ký tự tên file
- Windows: `: ? " * < > |`, ký tự điều khiển, dấu chấm/khoảng trắng cuối tên → đổi sang ký tự full-width tương ứng (theo `lib/encoder`, `EncodeWin`).
- Khi tải lên, đổi ngược full-width → ký tự gốc để tên trên Drive đúng như ban đầu.
- Đường dẫn > 260 ký tự trên Windows: dùng tiền tố `\\?\`.

---

## 4. Tính năng

### 4.1 Quản lý tài khoản
- Thêm tài khoản: mở trình duyệt hệ thống → đăng nhập Google → app nhận mã qua `http://127.0.0.1:<cổng ngẫu nhiên>` (PKCE).
- Hiển thị: email, ảnh đại diện, dung lượng đã dùng/tổng, hạn mức tải lên hôm nay (ước tính theo số byte app đã tải lên trong 24 giờ gần nhất), trạng thái token.
- Danh sách Drive dùng chung của từng tài khoản.
- Xoá tài khoản: thu hồi token và xoá khỏi keyring.

### 4.2 Bộ chọn thư mục trên Drive (dùng chung)
- Cây thư mục: Drive của tôi, Drive dùng chung, Được chia sẻ với tôi.
- Ô dán link: nhận `drive.google.com/drive/folders/<id>`, `?id=<id>`, `/u/N/folders/<id>`, kèm `resourcekey`.
- Nút tạo thư mục mới.

### 4.3 Tải về
Tuỳ chọn: tài khoản; folder nguồn (link hoặc chọn); thư mục lưu trên máy; ☐ bỏ qua file đã có cùng tên và cùng dung lượng; Google Docs xuất sang ☐ Office ☐ PDF; số luồng tối đa (mặc định 32, tối đa 32).

Quy trình:
1. Quét toàn bộ cây thư mục → màn xem trước: số file, tổng dung lượng, số file bỏ qua, số Google Docs, số file không xuất được (Forms, Sites, My Maps).
2. Chia luồng tự động trong tổng ngân sách N luồng:
   - File < 256MB: mỗi file 1 luồng, nhiều file song song.
   - File ≥ 256MB: mỗi file 4 luồng.
   - Giữ tổng số kết nối ≤ N.
3. Tải vào file tạm `.partial`, xong mới đổi tên. Tải lại sẽ tiếp tục từ phần đã có.
4. Google Docs: không so dung lượng; so `modifiedTime` với thời gian sửa đổi file trên máy.

### 4.4 Sao chép Drive → Drive
Tuỳ chọn: danh sách link folder nguồn (nhiều link, mỗi link chọn tài khoản đọc); ☑ gồm thư mục con; tài khoản đích; folder đích (link hoặc chọn); ☐ tạo thư mục mang tên thư mục nguồn; ☐ bỏ qua file đã có ở đích (cùng tên + cùng dung lượng, hoặc cùng MD5); ☐ tạo link chia sẻ công khai khi xong.

- Mỗi link nguồn là một tác vụ con trong cùng một tác vụ hàng đợi.
- Số lệnh copy song song: mặc định 8 (giới hạn bởi pacer).

### 4.5 Tải lên
Tuỳ chọn: kéo thả file/thư mục; ☑ giữ cấu trúc thư mục; tài khoản; folder đích; ☐ bỏ qua file trùng tên và dung lượng; ☐ tạo link chia sẻ công khai khi xong; ☐ tạo thêm file ZIP trọn bộ.

- Số file tải lên song song: mặc định 4 (1–8).
- ZIP: kiểm tra dung lượng trống → đóng gói (không nén) vào thư mục tạm → tải lên **sau** khi file gốc xong → xoá file tạm. ZIP đặt cùng cấp với thư mục được tạo trên Drive. Có link chia sẻ thì tạo cho cả folder lẫn file ZIP.

### 4.6 Đồng bộ 2 chiều
Mỗi cặp đồng bộ gồm: thư mục trên máy; tài khoản; folder trên Drive (link hoặc chọn); ☐ tạo thư mục mang tên thư mục trên máy; ☐ tạo link chia sẻ công khai ngay; chu kỳ quét toàn bộ dự phòng (mặc định 30 phút); chu kỳ hỏi Drive (mặc định 60 giây, 30 giây–30 phút); số file tải lên cùng lúc (mặc định 4).

Phát hiện thay đổi:
- Trên máy: sự kiện hệ điều hành (`notify`) → đợi file ổn định (dung lượng không đổi trong 10 giây, có thể chỉnh) → xử lý.
- Trên Drive: Changes API với `pageToken` lưu trong CSDL; chỉ xử lý thay đổi thuộc cây folder đồng bộ.
- Quét toàn bộ cả hai bên theo chu kỳ dự phòng.

CSDL trạng thái lưu mỗi file: đường dẫn tương đối, kích thước + thời gian sửa trên máy, `fileId` + `md5` + `modifiedTime` + kích thước trên Drive, thời điểm đồng bộ cuối.

Bảng quyết định (so với trạng thái lần đồng bộ cuối):

| Trên máy | Trên Drive | Hành động |
|---|---|---|
| Mới | Không có | Tải lên |
| Không có | Mới | Tải về |
| Sửa | Không đổi | Tải lên thành **phiên bản mới** của cùng file |
| Không đổi | Sửa | Tải về, ghi đè |
| Sửa | Sửa | **Xung đột**: tải bản Drive về đúng tên; bản trên máy đổi tên `ten (xung đột - máy tính - dd-mm-yyyy).ext` rồi tải lên |
| Xoá | Không đổi | Chuyển file Drive vào **thùng rác Drive** |
| Không đổi | Xoá/vào thùng rác | Chuyển file trên máy vào **Thùng rác hệ điều hành** |
| Xoá | Sửa | Tải bản Drive về (giữ dữ liệu) |
| Sửa | Xoá | Tải bản máy lên lại (giữ dữ liệu) |

- Lần đầu: **gộp** hai bên, không xoá gì. Cùng tên khác nội dung → xử lý như xung đột.
- Google Docs/Sheets/Slides trong folder đồng bộ: **bỏ qua**.
- Đổi tên/di chuyển: xem như xoá + tạo mới (giai đoạn sau có thể nhận diện đổi tên trên Drive qua `fileId`).
- Bỏ qua mặc định: `.DS_Store`, `Thumbs.db`, `desktop.ini`, `~$*`, `*.tmp`, `*.partial`.
- Chạy ngầm ở khay hệ thống, khởi động cùng máy; đóng cửa sổ chỉ ẩn app.

### 4.7 Hàng đợi
- Làn chính: chạy **lần lượt từng tác vụ** (tải về, sao chép, tải lên).
- Làn đồng bộ: chạy song song với làn chính.
- Thao tác: kéo thả đổi thứ tự, đưa lên đầu, tạm dừng/tiếp tục, huỷ, thử lại riêng file lỗi.
- Hết hạn mức: tác vụ chuyển về cuối hàng, gắn nhãn "Chờ đến HH:mm" (mặc định 60 phút sau, có thể chỉnh). Đến lượt mà chưa đến giờ thì bỏ qua sang tác vụ kế tiếp. Nếu chỉ còn tác vụ đang chờ thì đứng chờ. Khi chạy lại vẫn bị chặn thì gia hạn thêm.
- Hàng đợi được lưu trong SQLite. Mở lại app vẫn còn; tác vụ đang chạy dở sẽ tiếp tục.

### 4.8 Trang chủ
- Biểu đồ tốc độ tải lên/tải xuống theo thời gian thực (khung 1 phút / 1 giờ / 24 giờ).
- Ô số liệu: tốc độ hiện tại ↑/↓; dung lượng đã tải lên/tải xuống (hôm nay / 7 ngày / tổng); số file đã đồng bộ; số file lỗi.
- Thẻ tài khoản: dung lượng Drive, hạn mức tải lên hôm nay, trạng thái token.
- Hàng đợi: tác vụ đang chạy (%, tốc độ, ETA, file hiện tại) và các tác vụ chờ.
- Trạng thái các cặp đồng bộ.
- File lỗi: lý do bằng tiếng Việt, "Thử lại tất cả", xuất log.
- Lịch sử: tác vụ đã xong kèm link chia sẻ (nút copy).

### 4.9 Cài đặt chung
Giới hạn băng thông theo khung giờ; chống máy ngủ khi đang chạy; thông báo hệ điều hành; khởi động cùng máy; chế độ sáng/tối/theo hệ thống; kích thước khối upload; xác nhận tải file bị Google gắn cờ (acknowledgeAbuse).

---

## 5. Lộ trình

| Giai đoạn | Nội dung |
|---|---|
| 1 | Khung dự án Tauri; lõi `drive` (pacer, retry, list, about); OAuth + keyring; quản lý tài khoản; bộ chọn thư mục |
| 2 | Hàng đợi + SQLite + thống kê; tác vụ **Tải về** (đa luồng, export, bỏ qua file trùng); trang chủ bản đầu |
| 3 | **Sao chép Drive → Drive**; link chia sẻ; lịch sử |
| 4 | **Tải lên** (resumable, kéo thả, ZIP) |
| 5 | **Đồng bộ 2 chiều** + chạy ngầm, khay hệ thống, khởi động cùng máy |
| 6 | Hoàn thiện: giới hạn băng thông, thông báo, build Windows (NSIS) + macOS universal (DMG), tài liệu hướng dẫn cài |

---

## 6. Chuẩn bị Google Cloud (người dùng thực hiện)
1. console.cloud.google.com → tạo Project.
2. APIs & Services → Library → bật **Google Drive API**.
3. Google Auth Platform → Audience: **External**; Branding: tên app, email hỗ trợ; Data Access: thêm scope `https://www.googleapis.com/auth/drive`.
4. Clients → Create → **Desktop app** → lấy Client ID, Client Secret.
5. Audience → **Publish app** (In production), không gửi xét duyệt.
6. Tài khoản Workspace bị chặn: admin vào Admin Console → Security → API controls → Manage Third-Party App Access → thêm Client ID → **Trusted**.
