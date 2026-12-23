//! 桌面通知队列：VT 线程写入，收割方取走。

use std::collections::VecDeque;

use parking_lot::Mutex;

use super::types::NOTIFICATION_QUEUE_CAPACITY;
use crate::slow_log::CountedLogThrottle;

/// 通知队列满时的告警间隔（毫秒）。通知可被程序洪泛，逐条告警会淹没 logcat。
const OVERFLOW_WARN_INTERVAL_MS: u64 = 1_000;

/// 单条通知标题与正文的 UTF-8 字节上限：程序可发出任意大的 OSC 9/777 负载，
/// 不封顶则单条通知就能长期占住内存。截断只按字符边界切，不产生非法 UTF-8。
const MAX_TITLE_BYTES: usize = 1_024;
const MAX_BODY_BYTES: usize = 4_096;

fn truncate_utf8(value: &mut String, max_bytes: usize) {
    if value.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value.truncate(end);
}

/// 桌面通知队列：有界，满时丢最旧的一条。
///
/// 与剪贴板通道（flume，满时丢最新）刻意不同：通知是「刚刚发生的事」，丢最新的
/// 那条会让用户错过关键通知（如「构建完成」）；而通知没有协议级应答，丢旧的只是
/// 少看一条历史。故通知丢旧、剪贴板丢新。
pub(crate) struct NotificationQueue {
    entries: Mutex<VecDeque<(String, String)>>,
    /// 溢出告警限频：洪泛时逐条告警会把 logcat 刷满，真正的错误反而看不见。
    ///
    /// 带计数：窗口内丢弃了多少条通知 MUST 随那一行交出。
    overflow_warn: CountedLogThrottle,
}

impl NotificationQueue {
    pub(crate) fn new() -> Self {
        Self {
            entries: Mutex::new(VecDeque::new()),
            overflow_warn: CountedLogThrottle::with_interval(OVERFLOW_WARN_INTERVAL_MS),
        }
    }

    /// 推入一条通知；队列满时丢最旧的一条并告警。
    pub(crate) fn push(&self, notification: (String, String)) {
        let (mut title, mut body) = notification;
        truncate_utf8(&mut title, MAX_TITLE_BYTES);
        truncate_utf8(&mut body, MAX_BODY_BYTES);
        let notification = (title, body);
        let mut entries = self.entries.lock();
        if entries.len() >= NOTIFICATION_QUEUE_CAPACITY {
            entries.pop_front();
            if let Some(dropped_in_window) = self.overflow_warn.record_events(1) {
                log::warn!(
                    "desktop notification queue full: dropped the oldest notification \
                     (capacity {NOTIFICATION_QUEUE_CAPACITY}); dropped {dropped_in_window} \
                     notifications in window"
                );
            }
        }
        entries.push_back(notification);
    }

    /// 取走最旧的一条通知；无通知时为 `None`。
    pub(crate) fn pop(&self) -> Option<(String, String)> {
        self.entries.lock().pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 队列满时丢最旧：通知是「刚刚发生的事」，丢最新的那条会让用户错过关键通知。
    #[test]
    fn push_beyond_capacity_drops_the_oldest() {
        let queue = NotificationQueue::new();
        for index in 0..NOTIFICATION_QUEUE_CAPACITY {
            queue.push((String::new(), index.to_string()));
        }
        queue.push((String::new(), "newest".to_string()));
        assert_eq!(queue.pop(), Some((String::new(), "1".to_string())));
    }

    /// 洪泛时的丢弃必须被计数：限频吞掉的是条数，不是次数。
    #[test]
    fn overflow_drops_are_counted_for_the_next_window() {
        let queue = NotificationQueue::new();
        for index in 0..NOTIFICATION_QUEUE_CAPACITY {
            queue.push((String::new(), index.to_string()));
        }
        queue.push((String::new(), "first".to_string()));
        queue.push((String::new(), "second".to_string()));
        // 首条丢弃即放行，窗口计数 1 已随那一行交出；其后一次攒在窗口里。
        assert_eq!(queue.overflow_warn.pending_count(), 1);
    }

    /// 超长负载按字符边界截断，不产生非法 UTF-8。
    #[test]
    fn oversized_payloads_are_truncated_on_a_char_boundary() {
        let queue = NotificationQueue::new();
        let body = "汉".repeat(MAX_BODY_BYTES);
        queue.push(("t".repeat(MAX_TITLE_BYTES + 10), body));
        let (title, body) = queue.pop().expect("通知应入队");
        assert_eq!(title.len(), MAX_TITLE_BYTES);
        assert!(body.len() <= MAX_BODY_BYTES);
        assert!(body.chars().all(|ch| ch == '汉'));
    }

    /// 先进先出：收割方按发生顺序取走通知。
    #[test]
    fn pop_returns_the_oldest_first() {
        let queue = NotificationQueue::new();
        queue.push((String::new(), "first".to_string()));
        queue.push((String::new(), "second".to_string()));
        assert_eq!(queue.pop(), Some((String::new(), "first".to_string())));
        assert_eq!(queue.pop(), Some((String::new(), "second".to_string())));
        assert_eq!(queue.pop(), None);
    }
}
