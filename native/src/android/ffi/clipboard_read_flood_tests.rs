use super::flood_shed_warn_throttled;

/// 洪泛削减的告警必须按窗口输出，且把窗口内累计的削减条数一并交出。
#[test]
fn flood_shed_warning_reports_the_window_count() {
    let flood_shed_log = crate::slow_log::CountedLogThrottle::new();
    assert_eq!(
        flood_shed_warn_throttled(4201, 64, &flood_shed_log),
        Some(1),
        "首条必须可见，且带上窗口内累计的削减条数"
    );
    assert_eq!(
        flood_shed_warn_throttled(4201, 65, &flood_shed_log),
        None,
        "窗口内的后续告警不得逐条输出"
    );
    assert_eq!(
        flood_shed_log.pending_count(),
        1,
        "窗口内被压住的那条告警不得丢失计数"
    );
}
