//! 待宿主作答的 OSC 52 读取请求登记表。
//!
//! 表按 (会话 id, 请求 id) 存放槽位，请求 id 由表自己发放；槽位记录选择器名与登记
//! 时刻。宿主不应答时（渲染暂停即必然如此）槽位须在 [`CLIPBOARD_ANSWER_TIMEOUT`]
//! 后消失，否则远端反复请求会让本表无界增长，且驻留槽位持续占用该会话的「未作答」
//! 额度。
//!
//! 时刻由调用方注入：登记与清扫都接收 `Instant`，用例可推进时间而不必睡等真实时钟。

use std::collections::HashMap;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

/// 宿主应答的等待上限：登记时刻早于 `now - 本期限` 的槽位在清扫时被移除。
pub(super) const CLIPBOARD_ANSWER_TIMEOUT: Duration = Duration::from_secs(2);

/// 一条待宿主作答的 OSC 52 读取请求：选择器名与登记时刻。
pub(super) struct ClipboardRequestSlot {
    pub(super) selection: String,
    registered_at: Instant,
}

/// 待宿主应用作答的 OSC 52 读取请求登记表。
pub(super) struct ClipboardRequestRegistry {
    slots: Mutex<HashMap<(u64, u64), ClipboardRequestSlot>>,
    next_request_id: AtomicU64,
}

impl ClipboardRequestRegistry {
    pub(super) fn new() -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            next_request_id: AtomicU64::new(1),
        }
    }

    /// 登记一条待宿主作答的读取请求，返回请求 id。
    pub(super) fn register(&self, session_id: u64, selection: String, now: Instant) -> u64 {
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        self.slots.lock().insert(
            (session_id, request_id),
            ClipboardRequestSlot {
                selection,
                registered_at: now,
            },
        );
        request_id
    }

    /// 取走一条待答请求（宿主答复时调用）：槽位在即移除并交出，重复答复即无操作。
    pub(super) fn take(&self, session_id: u64, request_id: u64) -> Option<ClipboardRequestSlot> {
        self.slots.lock().remove(&(session_id, request_id))
    }

    /// 移除待处理的请求而不作答（会话在请求登记后消失时调用）。
    pub(super) fn cancel(&self, session_id: u64, request_id: u64) {
        self.slots.lock().remove(&(session_id, request_id));
    }

    /// 单会话当前未作答的读请求数（洪泛削减的判据）。
    pub(super) fn unanswered(&self, session_id: u64) -> usize {
        self.slots
            .lock()
            .keys()
            .filter(|key| key.0 == session_id)
            .count()
    }

    /// 清掉登记时刻不晚于 `now - CLIPBOARD_ANSWER_TIMEOUT` 的槽位，返回清掉的条数。
    pub(super) fn expire_stale(&self, now: Instant) -> usize {
        // 开机不足 `CLIPBOARD_ANSWER_TIMEOUT` 的设备上 `now - 期限` 会下溢：
        // 此时还没有任何槽位可能超期，直接跳过即可。
        let Some(cutoff) = now.checked_sub(CLIPBOARD_ANSWER_TIMEOUT) else {
            return 0;
        };
        let mut expired = 0usize;
        self.slots.lock().retain(|_, slot| {
            let pending = slot.registered_at > cutoff;
            if !pending {
                expired += 1;
            }
            pending
        });
        expired
    }
}

/// 进程级登记表：宿主答复、逐帧收割与清扫线程共用。
pub(super) static CLIPBOARD_REQUESTS: LazyLock<ClipboardRequestRegistry> =
    LazyLock::new(ClipboardRequestRegistry::new);

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{CLIPBOARD_ANSWER_TIMEOUT, ClipboardRequestRegistry};

    /// 未作答计数按会话隔离，且只计入驻留槽位：取走与取消都须释放该会话的额度。
    #[test]
    fn unanswered_counts_are_isolated_per_session() {
        let registry = ClipboardRequestRegistry::new();
        let now = Instant::now();
        let first_a = registry.register(4101, "c".to_string(), now);
        let second_a = registry.register(4101, "c".to_string(), now);
        let only_b = registry.register(4102, "c".to_string(), now);
        assert_eq!(registry.unanswered(4101), 2);
        assert_eq!(registry.unanswered(4102), 1);
        assert_eq!(registry.unanswered(4103), 0);

        registry.take(4101, first_a).expect("槽位在即取走");
        assert_eq!(registry.unanswered(4101), 1, "取走槽位即释放额度");
        registry.cancel(4101, second_a);
        registry.cancel(4102, only_b);
        assert_eq!(registry.unanswered(4101), 0);
        assert_eq!(registry.unanswered(4102), 0);
    }

    /// 请求 id 由登记表单调发放，跨会话不重复：宿主答复按 (会话 id, 请求 id) 定位。
    #[test]
    fn request_ids_are_allocated_monotonically() {
        let registry = ClipboardRequestRegistry::new();
        let now = Instant::now();
        let first = registry.register(4105, "c".to_string(), now);
        let second = registry.register(4106, "c".to_string(), now);
        assert!(second > first, "请求 id 须单调递增");
    }

    /// 清扫只移除超过等待上限的槽位，未超期的槽位原样保留。
    #[test]
    fn expiry_removes_only_slots_older_than_the_timeout() {
        let registry = ClipboardRequestRegistry::new();
        let now = Instant::now();
        let old = registry.register(4107, "c".to_string(), now);
        let fresh = registry.register(
            4108,
            "c".to_string(),
            now + CLIPBOARD_ANSWER_TIMEOUT + Duration::from_secs(1),
        );

        let expired =
            registry.expire_stale(now + CLIPBOARD_ANSWER_TIMEOUT + Duration::from_secs(2));
        assert_eq!(expired, 1, "只有超过等待上限的槽位被清掉");
        assert!(registry.take(4107, old).is_none(), "超期槽位不得复活");
        assert!(
            registry.take(4108, fresh).is_some(),
            "未超期槽位必须原样保留"
        );
    }

    /// 未到等待上限时清扫不动任何槽位，且回报清掉的条数为 0。
    #[test]
    fn expiry_keeps_everything_before_the_timeout() {
        let registry = ClipboardRequestRegistry::new();
        let now = Instant::now();
        let request_id = registry.register(4109, "c".to_string(), now);

        let expired = registry.expire_stale(now + CLIPBOARD_ANSWER_TIMEOUT / 2);
        assert_eq!(expired, 0, "未超期时不得清掉槽位");
        assert_eq!(registry.unanswered(4109), 1);
        assert!(registry.take(4109, request_id).is_some());
    }

    /// 超期槽位消失后，迟到的答复是无操作，不得复活请求。
    #[test]
    fn a_late_answer_after_expiry_is_a_no_op() {
        let registry = ClipboardRequestRegistry::new();
        let now = Instant::now();
        let request_id = registry.register(4110, "c".to_string(), now);
        assert_eq!(
            registry.expire_stale(now + CLIPBOARD_ANSWER_TIMEOUT + Duration::from_secs(1)),
            1
        );
        assert!(
            registry.take(4110, request_id).is_none(),
            "槽位消失后迟到的答复不得复活请求"
        );
    }
}
