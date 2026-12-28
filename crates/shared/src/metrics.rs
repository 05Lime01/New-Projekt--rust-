//! Lightweight in-process runtime metrics (Phase 7 monitoring).
//!
//! The bot and the HTTP API live in the same process, so a couple of atomics
//! are enough to publish bot availability and process uptime to the
//! dashboard without any external dependency.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Epoch seconds when the Discord bot finished connecting (0 = not yet).
static BOT_CONNECTED_AT: AtomicU64 = AtomicU64::new(0);

/// Epoch seconds of the first metric access (approximates process start).
static FIRST_SEEN_AT: AtomicU64 = AtomicU64::new(0);

fn now_epoch_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Marks the bot as connected (called from the bot setup closure).
pub fn set_bot_connected() {
    BOT_CONNECTED_AT.store(now_epoch_s(), Ordering::Relaxed);
    // First observation pins the approximate process start time.
    let _ = FIRST_SEEN_AT.compare_exchange(0, now_epoch_s(), Ordering::Relaxed, Ordering::Relaxed);
}

/// Returns the epoch seconds of the bot connection, or `None` before the
/// bot finished connecting.
pub fn bot_connected_at() -> Option<u64> {
    let value = BOT_CONNECTED_AT.load(Ordering::Relaxed);
    (value > 0).then_some(value)
}

/// Approximate process uptime in whole seconds (0 before first observation).
pub fn process_uptime_s() -> u64 {
    let start = FIRST_SEEN_AT.load(Ordering::Relaxed);
    if start == 0 {
        0
    } else {
        now_epoch_s().saturating_sub(start)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn bot_connection_state_is_published() {
        // Vor dem Verbinden: nichts gemeldet.
        // (Atomik ist prozessglobal; dieser Test ist der einzige Nutzer
        // der Shared-Static innerhalb dieses Test-Binaries.)
        set_bot_connected();
        assert!(bot_connected_at().is_some());
        assert!(process_uptime_s() <= 5);
    }
}
