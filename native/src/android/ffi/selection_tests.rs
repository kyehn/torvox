use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use super::state::{SelectionWrite, write_selection};
use super::{RenderWake, SessionEntry};
use crate::terminal::session::Session;

/// VT 线程排空期限：整套测试并行跑时，5s 会把 CPU 调度延迟误判成 VT 线程卡死。
const VT_DRAIN_BUDGET: Duration = Duration::from_secs(30);

/// 登记一个 mock 会话并返回其句柄。
fn register_mock_session(session_id: u64) -> Arc<Mutex<Session>> {
    let (session, _handle) = crate::terminal::mock_pty::mock_arc_session();
    super::registry::with_registry_mut(|registry| {
        registry.insert(
            session_id,
            SessionEntry::new(Arc::clone(&session), Arc::new(RenderWake::default())),
        );
    });
    session
}

/// 摘除登记：注册表是进程级全局量，遗留的条目会被别的用例一起泵到。
fn unregister_session(session_id: u64) {
    super::registry::with_registry_mut(|registry| {
        registry.remove(&session_id);
    });
}

/// 把一段输出写进网格并排空：选区高亮按行烘焙，没有内容就无从判别。
fn write_grid_content(session: &Arc<Mutex<Session>>, content: &[u8]) {
    {
        let mut guard = session.lock();
        guard.inject_output_for_test(content);
        // 投递可能被 VT 命令通道容量挡回（留在 pending 里），故排几轮直到送进去。
        for _ in 0..4 {
            guard.process_output();
        }
    }
    assert!(
        session
            .lock()
            .terminal()
            .flush_with_timeout(VT_DRAIN_BUDGET),
        "VT 线程须在期限内排空"
    );
}

/// 取某格的前景/背景色：取最新一帧的单元数据。
fn cell_colors(session: &Arc<Mutex<Session>>, row: u32, col: u32) -> ([f32; 4], [f32; 4]) {
    let (cells, _) = session
        .lock()
        .terminal()
        .receive_cell_data()
        .expect("VT 线程须已推帧：内容写入与选区写入都要重推帧");
    let cell = cells
        .iter()
        .find(|cell| cell.row == row && cell.col == col)
        .expect("该格须在帧内");
    (cell.foreground, cell.background)
}

/// 选区写入必须真的落到终端：选中行的前景背景互换（经典反白）。
///
/// 判别力：只看返回值「已写入」不够——命令入队成功不等于 VT 线程装上了选区。
/// 此处断言的是**画出来的那一格**：装上选区后前景背景互换，清除后复原。
#[test]
fn selection_write_is_baked_into_the_cell_data() {
    const SESSION_ID: u64 = 0x5E1E_C710;

    let session = register_mock_session(SESSION_ID);
    write_grid_content(&session, b"hello");
    let (foreground, background) = cell_colors(&session, 0, 0);
    assert_ne!(
        foreground, background,
        "默认主题下前景与背景必须不同，否则反白无从判别"
    );

    assert_eq!(
        write_selection(SESSION_ID, (0, 0), (0, 4), true),
        SelectionWrite::Written
    );
    assert!(
        session
            .lock()
            .terminal()
            .flush_with_timeout(VT_DRAIN_BUDGET),
        "VT 线程须在期限内排空"
    );
    assert_eq!(
        cell_colors(&session, 0, 0),
        (background, foreground),
        "选区内的单元必须反白（前景背景互换）"
    );

    // 清除选区：反白必须随之退去，否则画面上留着已经取消的高亮。
    assert_eq!(
        write_selection(SESSION_ID, (0, 0), (0, 4), false),
        SelectionWrite::Written
    );
    assert!(
        session
            .lock()
            .terminal()
            .flush_with_timeout(VT_DRAIN_BUDGET),
        "VT 线程须在期限内排空"
    );
    assert_eq!(
        cell_colors(&session, 0, 0),
        (foreground, background),
        "清除选区必须去掉反白"
    );

    unregister_session(SESSION_ID);
}

/// 会话锁被占住时必须立刻回「未设置」，不得排队。
///
/// 拖动选区逐帧调用本路径：排队等于把每帧拖到 PTY 输出的时长（真机实测单帧
/// 100ms+）。锁释放后必须能写进去——「未设置」不是终态，下一帧还要重试。
#[test]
fn selection_write_reports_the_locked_session_without_queueing() {
    const SESSION_ID: u64 = 0x5E1E_C711;

    let session = register_mock_session(SESSION_ID);
    let guard = session.lock();
    let started = std::time::Instant::now();
    assert_eq!(
        write_selection(SESSION_ID, (0, 0), (0, 4), true),
        SelectionWrite::SessionLocked
    );
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "取会话锁不得排队：拖动选区逐帧调用，排队等于把每帧拖到 PTY 输出的时长"
    );
    drop(guard);

    assert_eq!(
        write_selection(SESSION_ID, (0, 0), (0, 4), true),
        SelectionWrite::Written,
        "会话锁释放后必须能写进去：上一次「未设置」只是本帧未生效"
    );

    unregister_session(SESSION_ID);
}

/// 会话未知：无从写入，按「无需写入」处理，不当作失败。
///
/// 判别力：把「会话没了」与「写进去了」并成同一个返回值时，调用方分不清
/// 「选区没设上」与「这个会话根本不存在」——前者该重试，后者该收场。
#[test]
fn selection_write_to_an_unknown_session_is_a_no_op() {
    assert_eq!(
        write_selection(0x5E1E_C7FF, (0, 0), (0, 4), true),
        SelectionWrite::UnknownSession
    );
}
