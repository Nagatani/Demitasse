//! 現在時刻。ブラウザでは標準ライブラリの時計が使えないので、呼び出し側から渡してもらう
use std::sync::OnceLock;

static HOST_CLOCK: OnceLock<fn() -> f64> = OnceLock::new();

/// 1970-01-01T00:00:00Z からのミリ秒（小数を含む）を返す関数を登録する
pub fn set_host_clock(now_ms: fn() -> f64) {
    let _ = HOST_CLOCK.set(now_ms);
}

pub(crate) fn now_nanos() -> i64 {
    if let Some(now_ms) = HOST_CLOCK.get() {
        return (now_ms() * 1_000_000.0) as i64;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64)
    }
    #[cfg(target_arch = "wasm32")]
    {
        // 時計が登録されていないとき（2025-01-01T00:00:00Z）
        1_735_689_600_000_000_000
    }
}

pub(crate) fn now_millis() -> i64 {
    now_nanos().div_euclid(1_000_000)
}
