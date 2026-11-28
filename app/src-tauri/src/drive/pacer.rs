//! Giới hạn tốc độ request và thử lại với backoff cho Google Drive.
//!
//! Port từ rclone (MIT):
//! - `lib/pacer/pacer.go`: vòng `call` / `beginCall` / `endCall`
//! - `lib/pacer/pacers.go`: bộ tính `GoogleDrive`
//!
//! Mỗi tài khoản dùng một `Pacer` riêng, chia sẻ giữa mọi tác vụ của tài khoản đó.

use std::future::Future;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use rand::Rng;

use super::error::{DriveError, ErrorClass};

/// Mặc định của backend drive trong rclone.
pub const DEFAULT_MIN_SLEEP: Duration = Duration::from_millis(100);
pub const DEFAULT_BURST: u32 = 100;
/// `--low-level-retries` mặc định.
pub const DEFAULT_RETRIES: u32 = 10;

/// Token bucket tương đương `rate.NewLimiter(rate.Every(minSleep), burst)` của Go.
#[derive(Debug)]
struct TokenBucket {
    interval: Duration,
    burst: f64,
    tokens: f64,
    last: Instant,
}

impl TokenBucket {
    fn new(interval: Duration, burst: u32, now: Instant) -> Self {
        let burst = burst.max(1) as f64;
        Self {
            interval,
            burst,
            tokens: burst,
            last: now,
        }
    }

    /// Lấy một token và trả về thời gian phải đợi (`Reserve().Delay()`).
    fn reserve(&mut self, now: Instant) -> Duration {
        if self.interval.is_zero() {
            return Duration::ZERO;
        }
        let elapsed = now.saturating_duration_since(self.last);
        self.last = now;
        self.tokens =
            (self.tokens + elapsed.as_secs_f64() / self.interval.as_secs_f64()).min(self.burst);
        self.tokens -= 1.0;
        if self.tokens >= 0.0 {
            Duration::ZERO
        } else {
            self.interval.mul_f64(-self.tokens)
        }
    }
}

#[derive(Debug)]
struct State {
    /// Thời gian chờ trước lần gọi kế tiếp.
    sleep_time: Duration,
    consecutive_retries: u32,
    /// Thời điểm sớm nhất được phép gọi tiếp (thay cho kênh token của Go).
    next_slot: Instant,
    limiter: TokenBucket,
}

#[derive(Debug)]
pub struct Pacer {
    min_sleep: Duration,
    retries: u32,
    state: Mutex<State>,
}

impl Default for Pacer {
    fn default() -> Self {
        Self::new(DEFAULT_MIN_SLEEP, DEFAULT_BURST, DEFAULT_RETRIES)
    }
}

impl Pacer {
    pub fn new(min_sleep: Duration, burst: u32, retries: u32) -> Self {
        let now = Instant::now();
        Self {
            min_sleep,
            retries: retries.max(1),
            state: Mutex::new(State {
                sleep_time: Duration::ZERO,
                consecutive_retries: 0,
                next_slot: now,
                limiter: TokenBucket::new(min_sleep, burst, now),
            }),
        }
    }

    /// Bộ tính `GoogleDrive.Calculate`.
    fn calculate(&self, st: &mut State, last_error: Option<&DriveError>, now: Instant) -> Duration {
        if let Some(t) = last_error.and_then(|e| e.retry_after()) {
            return t.max(self.min_sleep);
        }
        if st.consecutive_retries == 0 {
            return st.limiter.reserve(now);
        }
        // consecutiveRetries bắt đầu từ 1: 1,2,3,4,5,5 => 1,2,4,8,16,16 giây
        let n = st.consecutive_retries.min(5);
        let jitter = rand::rng().random_range(0..1000u64);
        Duration::from_secs(1 << (n - 1)) + Duration::from_millis(jitter)
    }

    /// `beginCall`: đợi đến lượt.
    async fn begin_call(&self) {
        let wait = {
            let mut st = self.state.lock().unwrap();
            if st.sleep_time.is_zero() {
                Duration::ZERO
            } else {
                let now = Instant::now();
                let slot = st.next_slot.max(now);
                st.next_slot = slot + st.sleep_time;
                slot - now
            }
        };
        if !wait.is_zero() {
            tokio::time::sleep(wait).await;
        }
    }

    /// `endCall`: cập nhật trạng thái sau một lần gọi.
    fn end_call(&self, retry: bool, err: Option<&DriveError>) {
        let mut st = self.state.lock().unwrap();
        if retry {
            st.consecutive_retries += 1;
        } else {
            st.consecutive_retries = 0;
        }
        let now = Instant::now();
        st.sleep_time = self.calculate(&mut st, err, now);
    }

    /// Gọi `f`, tự giới hạn tốc độ và thử lại với lỗi tạm thời (`Pacer.Call`).
    ///
    /// Lỗi hạn mức và lỗi không thử lại được trả về ngay để tầng trên xử lý.
    pub async fn call<T, F, Fut>(&self, f: F) -> Result<T, DriveError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, DriveError>>,
    {
        self.call_n(self.retries, f).await
    }

    /// Gọi một lần, không thử lại (`Pacer.CallNoRetry`).
    pub async fn call_no_retry<T, F, Fut>(&self, f: F) -> Result<T, DriveError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, DriveError>>,
    {
        self.call_n(1, f).await
    }

    async fn call_n<T, F, Fut>(&self, retries: u32, mut f: F) -> Result<T, DriveError>
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<T, DriveError>>,
    {
        let mut last_err = None;
        for _ in 0..retries {
            self.begin_call().await;
            match f().await {
                Ok(v) => {
                    self.end_call(false, None);
                    return Ok(v);
                }
                Err(e) => {
                    let retry = e.classify() == ErrorClass::Retry;
                    self.end_call(retry, Some(&e));
                    if !retry {
                        return Err(e);
                    }
                    last_err = Some(e);
                }
            }
        }
        Err(last_err.unwrap_or_else(|| DriveError::Other("hết số lần thử lại".into())))
    }

    #[cfg(test)]
    fn sleep_time(&self) -> Duration {
        self.state.lock().unwrap().sleep_time
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn token_bucket_allows_burst_then_paces() {
        let t0 = Instant::now();
        let mut b = TokenBucket::new(Duration::from_millis(100), 3, t0);
        assert_eq!(b.reserve(t0), Duration::ZERO);
        assert_eq!(b.reserve(t0), Duration::ZERO);
        assert_eq!(b.reserve(t0), Duration::ZERO);
        assert_eq!(b.reserve(t0), Duration::from_millis(100));
        assert_eq!(b.reserve(t0), Duration::from_millis(200));
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let p = Pacer::new(Duration::from_millis(10), 100, 10);
        let err = DriveError::Network("x".into());
        let expected = [1u64, 2, 4, 8, 16, 16];
        for secs in expected {
            p.end_call(true, Some(&err));
            let s = p.sleep_time();
            assert!(s >= Duration::from_secs(secs), "{s:?} < {secs}s");
            assert!(s < Duration::from_secs(secs + 1), "{s:?} >= {}s", secs + 1);
        }
        p.end_call(false, None);
        assert!(p.sleep_time() < Duration::from_secs(1));
    }

    #[test]
    fn retry_after_wins() {
        let p = Pacer::new(Duration::from_millis(10), 100, 10);
        let err = DriveError::Api {
            code: 429,
            reason: String::new(),
            message: String::new(),
            retry_after: Some(Duration::from_secs(7)),
        };
        p.end_call(true, Some(&err));
        assert_eq!(p.sleep_time(), Duration::from_secs(7));
    }

    #[tokio::test(start_paused = true)]
    async fn retries_transient_then_succeeds() {
        let p = Pacer::default();
        let calls = AtomicU32::new(0);
        let r = p
            .call(|| async {
                if calls.fetch_add(1, Ordering::SeqCst) < 2 {
                    Err(DriveError::Network("tạm".into()))
                } else {
                    Ok(42)
                }
            })
            .await;
        assert_eq!(r.unwrap(), 42);
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn quota_error_is_not_retried() {
        let p = Pacer::default();
        let calls = AtomicU32::new(0);
        let r: Result<(), _> = p
            .call(|| async {
                calls.fetch_add(1, Ordering::SeqCst);
                Err(DriveError::Api {
                    code: 403,
                    reason: "userRateLimitExceeded".into(),
                    message: "User rate limit exceeded.".into(),
                    retry_after: None,
                })
            })
            .await;
        assert_eq!(r.unwrap_err().classify(), ErrorClass::UploadQuota);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn gives_up_after_retries() {
        let p = Pacer::new(Duration::from_millis(10), 100, 3);
        let calls = AtomicU32::new(0);
        let r: Result<(), _> = p
            .call(|| async {
                calls.fetch_add(1, Ordering::SeqCst);
                Err(DriveError::Network("mất mạng".into()))
            })
            .await;
        assert!(r.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }
}
