//! OSC 7501 程序状态记录的宿主侧维护：全量快照、子树清除与失效规则。
//!
//! 上游回调逐条报告（每 id 一条、整条替换），本层维护当前记录集并在变化时
//! 标记待上报快照；宿主每帧取走全量快照（空表即清除）。规则与上游
//! `ProgramStatus` 文档一致：`clear` 删该 id 及子树（空 id 删全部）、
//! `idle` 视为无状态、最多 256 条且超限淘汰最久未更新、无 app 的记录从
//! 最近祖先继承 app、`working`/`blocked` 在新提示符或进程退出时失效而
//! `done`/`error` 保留。

use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::event::ProgramStatusRecord;

/// 记录上限：上游要求宿主至少容纳 64 条、至多保留 256 条。
const MAX_PROGRAM_STATUS_RECORDS: usize = 256;
/// id 字节上限：id 是程序给出的任意字节，超限截断会让父子关系错位，
/// 故超限整条拒绝（见 [`ProgramStatusState::record`]）。
const MAX_ID_BYTES: usize = 256;
/// app 名节上限（按字符边界截断）。
const MAX_APP_BYTES: usize = 128;
/// title 字节上限（按字符边界截断）。
const MAX_TITLE_BYTES: usize = 512;
/// message 字节上限（按字符边界截断）。
const MAX_MESSAGE_BYTES: usize = 1024;

/// 任一会话的程序状态自上次收割后是否变化（全局脏标志）。
///
/// 收割方（`pollEvent`/`pollNotificationEvent`）每帧每取一条事件都会
/// 收割一次：无变化时仍要克隆全部会话句柄并逐个 try_lock。脏标志为假
/// 时整段跳过。置位点是本模块内全部 `dirty` 置位处与会话退出（退出使
/// working/blocked 失效的判定在收割时才做，须先置位才不会漏，见
/// `mark_program_status_dirty` 的调用方）。
static PROGRAM_STATUS_DIRTY: AtomicBool = AtomicBool::new(false);

/// 标记程序状态可能已变化，下次收割不得跳过。
pub(crate) fn mark_program_status_dirty() {
    PROGRAM_STATUS_DIRTY.store(true, Ordering::Release);
}

/// 取走脏标志：为真表示本轮必须收割。收割未完成（会话锁忙）时调用方
/// 须重新 [`mark_program_status_dirty`]，否则快照会被跳过且无下次触发。
pub(crate) fn take_program_status_dirty() -> bool {
    PROGRAM_STATUS_DIRTY.swap(false, Ordering::AcqRel)
}

/// 一条上游报告（已从回调借用字节复制并校验状态名）。
pub(crate) struct ProgramStatusReport {
    /// 稳定状态名，或 `clear`。
    pub(crate) state: &'static str,
    /// 阻塞种类稳定名；无种类为 `None`。
    pub(crate) kind: Option<&'static str>,
    /// 0..=100 进度。
    pub(crate) progress: Option<u8>,
    /// 记录 id（空串为根）。
    pub(crate) id: String,
    /// 程序名（空串视为未报告）。
    pub(crate) app: String,
    /// 标题（空串视为未报告）。
    pub(crate) title: String,
    /// 消息（空串视为未报告）。
    pub(crate) message: String,
}

#[derive(Default)]
struct ProgramStatusInner {
    /// 当前记录，按最近更新顺序排列（队尾最新）：淘汰从队首取。
    records: VecDeque<ProgramStatusRecord>,
    /// 自上次取走快照后是否有变化。
    dirty: bool,
}

/// 程序状态共享状态：VT 线程回调写入，宿主收割快照。
#[derive(Default)]
pub(crate) struct ProgramStatusState {
    inner: Mutex<ProgramStatusInner>,
}

impl ProgramStatusState {
    /// 应用一条上游报告。
    ///
    /// `clear` 删子树；`idle` 使该 id 无状态（删除其记录，子记录保留）；
    /// 其余状态整条替换同 id 记录并刷新其更新顺序。id 超限整条拒绝并
    /// 记日志：截断 id 会把记录挂到错误父级下，比丢弃更糟。
    pub(crate) fn record(&self, report: ProgramStatusReport) {
        if report.id.len() > MAX_ID_BYTES {
            log::warn!(
                "program_status: id over {MAX_ID_BYTES} bytes rejected ({} bytes)",
                report.id.len()
            );
            return;
        }
        let mut guard = self.inner.lock();
        match report.state {
            "clear" => {
                let before = guard.records.len();
                if report.id.is_empty() {
                    guard.records.clear();
                } else {
                    let prefix = format!("{}/", report.id);
                    guard
                        .records
                        .retain(|record| record.id != report.id && !record.id.starts_with(&prefix));
                }
                guard.dirty |= guard.records.len() != before;
            }
            "idle" => {
                let before = guard.records.len();
                guard.records.retain(|record| record.id != report.id);
                guard.dirty |= guard.records.len() != before;
            }
            state => {
                guard.records.retain(|record| record.id != report.id);
                guard.records.push_back(ProgramStatusRecord {
                    id: report.id,
                    state,
                    kind: report.kind,
                    progress: report.progress.filter(|progress| *progress <= 100),
                    app: non_empty_truncated(&sanitize_status_text(&report.app), MAX_APP_BYTES),
                    title: non_empty_truncated(
                        &scrub_secrets(&sanitize_status_text(&report.title)),
                        MAX_TITLE_BYTES,
                    ),
                    message: non_empty_truncated(
                        &scrub_secrets(&sanitize_status_text(&report.message)),
                        MAX_MESSAGE_BYTES,
                    ),
                });
                while guard.records.len() > MAX_PROGRAM_STATUS_RECORDS {
                    guard.records.pop_front();
                }
                guard.dirty = true;
            }
        }
        if guard.dirty {
            mark_program_status_dirty();
        }
    }

    /// 全部清除（RIS / 会话重置）：有记录时标记待上报空快照。
    pub(crate) fn clear_all(&self) {
        let mut guard = self.inner.lock();
        if !guard.records.is_empty() {
            guard.records.clear();
            guard.dirty = true;
            mark_program_status_dirty();
        }
    }

    /// `working`/`blocked` 失效（新提示符 / 进程退出）：`done`/`error` 保留。
    pub(crate) fn expire_transient(&self) {
        let mut guard = self.inner.lock();
        let before = guard.records.len();
        guard
            .records
            .retain(|record| !matches!(record.state, "working" | "blocked"));
        guard.dirty |= guard.records.len() != before;
        if guard.dirty {
            mark_program_status_dirty();
        }
    }

    /// 取走待上报的全量快照；无变化时 `None`。空表是有效快照（清除），
    /// 不得当作无变化丢弃。无 app 的记录在此从最近祖先继承 app。
    pub(crate) fn take_snapshot(&self) -> Option<Vec<ProgramStatusRecord>> {
        let mut guard = self.inner.lock();
        if !guard.dirty {
            return None;
        }
        guard.dirty = false;
        let mut snapshot: Vec<ProgramStatusRecord> = guard.records.iter().cloned().collect();
        for index in 0..snapshot.len() {
            if snapshot[index].app.is_none() {
                snapshot[index].app = inherited_app(&snapshot, &snapshot[index].id);
            }
        }
        Some(snapshot)
    }
}

/// 最近祖先的 app：沿 `a/b/c` → `a/b` → `a` → `` 逐级找带 app 的记录。
fn inherited_app(records: &[ProgramStatusRecord], id: &str) -> Option<String> {
    let mut ancestor = id;
    loop {
        ancestor = match ancestor.rfind('/') {
            Some(slash) => &ancestor[..slash],
            None if !ancestor.is_empty() => "",
            None => return None,
        };
        if let Some(record) = records.iter().find(|record| record.id == ancestor)
            && record.app.is_some()
        {
            return record.app.clone();
        }
        if ancestor.is_empty() {
            return None;
        }
    }
}

/// 去武装程序给出的状态文本：剥离双向控制、不可见与控制字符。
///
/// title/msg 会进会话列表胶囊与信息弹窗，也可能被通知/日志转述。
/// BiDi 覆盖/隔离（U+202A–202E、U+2066–2069）、方向标记
/// （U+200E/200F/061C）能把显示顺序与逻辑顺序拆开，伪造状态文案；
/// 零宽与不可见字符（U+200B/200C、U+2060、U+FEFF、软连字符）能藏
/// 内容、绕过肉眼核对；C0/C1 控制字符（保留换行/制表）能污染日志与
/// 通知。ZWJ（U+200D）保留：emoji 组合序列靠它成形，且它单独不改变
/// 方向。规范的「信息保持原始格式」让位于不被伪造——剥离只动这些
/// 无可见字形的字符，可见内容原样保留。
fn sanitize_status_text(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            !matches!(
                ch,
                '\u{202a}'..='\u{202e}'
                    | '\u{2066}'..='\u{2069}'
                    | '\u{200e}' | '\u{200f}' | '\u{061c}'
                    | '\u{200b}' | '\u{200c}' | '\u{2060}' | '\u{feff}' | '\u{00ad}'
            ) && (!ch.is_control() || matches!(ch, '\n' | '\t'))
        })
        .collect()
}

/// 擦洗状态文本里的疑似密钥：`key=value` 形态、Bearer 令牌与常见
/// 令牌前缀（`sk-`、`ghp_` 等）的值换成 `***`。
///
/// 程序状态常由 agent/脚本上报，title/msg 里带上 API key、令牌并不
/// 罕见；它会进通知、会话列表与可能的日志/截图。擦洗只认高置信形态，
/// 普通文案（`token count: 42` 一类无 `=`/`:` 紧贴值的）不动。
fn scrub_secrets(text: &str) -> String {
    const SECRET_KEYS: &[&str] = &[
        "api_key",
        "apikey",
        "api-key",
        "access_token",
        "auth_token",
        "token",
        "secret",
        "password",
        "passwd",
        "private_key",
        "client_secret",
        "authorization",
    ];
    const TOKEN_PREFIXES: &[&str] = &[
        "sk-",
        "ghp_",
        "gho_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "AKIA",
        "AIza",
        "glpat-",
    ];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    'outer: while !rest.is_empty() {
        // Bearer <令牌>
        if let Some(tail) = strip_prefix_ignore_case(rest, "bearer ") {
            let token_len = tail
                .find(|ch: char| ch.is_whitespace() || matches!(ch, '"' | '\'' | ',' | ';'))
                .unwrap_or(tail.len());
            if token_len >= 8 {
                out.push_str("Bearer ***");
                rest = &tail[token_len..];
                continue 'outer;
            }
        }
        // key=value / key: value
        for key in SECRET_KEYS {
            if let Some(tail) = strip_prefix_ignore_case(rest, key) {
                let tail = tail.trim_start_matches([' ', '\t']);
                if let Some(value) = tail.strip_prefix(['=', ':']) {
                    let value = value.trim_start_matches([' ', '\t', '"', '\'']);
                    // `Authorization: Bearer <令牌>`：值含空格，只擦到
                    // Bearer 会把令牌本身留下，须整段一起擦。
                    let value_len = match strip_prefix_ignore_case(value, "bearer ") {
                        Some(token) => {
                            value.len() - token.len()
                                + token
                                    .find(|ch: char| {
                                        ch.is_whitespace()
                                            || matches!(ch, '"' | '\'' | ',' | ';' | ')' | ']')
                                    })
                                    .unwrap_or(token.len())
                        }
                        None => value
                            .find(|ch: char| {
                                ch.is_whitespace()
                                    || matches!(ch, '"' | '\'' | ',' | ';' | ')' | ']')
                            })
                            .unwrap_or(value.len()),
                    };
                    if value_len >= 4 {
                        out.push_str(&rest[..rest.len() - value.len()]);
                        out.push_str("***");
                        rest = &value[value_len..];
                        continue 'outer;
                    }
                }
            }
        }
        // 已知令牌前缀 + 足够长的令牌体
        for prefix in TOKEN_PREFIXES {
            if rest.starts_with(prefix) {
                let token_len = rest
                    .find(|ch: char| !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.')))
                    .unwrap_or(rest.len());
                if token_len >= prefix.len() + 8 {
                    out.push_str(prefix);
                    out.push_str("***");
                    rest = &rest[token_len..];
                    continue 'outer;
                }
            }
        }
        let mut chars = rest.chars();
        let ch = chars.next().expect("rest 非空");
        out.push(ch);
        rest = chars.as_str();
    }
    out
}

/// 大小写不敏感地剥离 ASCII 前缀；不匹配返回 `None`。
fn strip_prefix_ignore_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let head = text.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &text[prefix.len()..])
}

/// 空串视为未报告；超限按字符边界截断。
fn non_empty_truncated(text: &str, max_bytes: usize) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    if text.len() <= max_bytes {
        return Some(text.to_string());
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    Some(text[..end].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(state: &'static str, id: &str) -> ProgramStatusReport {
        ProgramStatusReport {
            state,
            kind: None,
            progress: None,
            id: id.to_string(),
            app: String::new(),
            title: String::new(),
            message: String::new(),
        }
    }

    fn snapshot_ids(state: &ProgramStatusState) -> Vec<String> {
        state
            .take_snapshot()
            .expect("变化后须有快照")
            .into_iter()
            .map(|record| record.id)
            .collect()
    }

    #[test]
    fn clear_removes_subtree_but_not_sibling_prefix() {
        let state = ProgramStatusState::default();
        state.record(report("working", "build"));
        state.record(report("working", "build/test"));
        state.record(report("done", "buildx"));
        state.record(report("error", ""));
        assert_eq!(snapshot_ids(&state).len(), 4);
        state.record(report("clear", "build"));
        assert_eq!(snapshot_ids(&state), vec!["buildx", ""]);
        state.record(report("clear", ""));
        assert_eq!(snapshot_ids(&state), Vec::<String>::new());
        // 无变化不再产出快照。
        assert_eq!(state.take_snapshot(), None);
    }

    #[test]
    fn idle_removes_record_and_expire_keeps_done_and_error() {
        let state = ProgramStatusState::default();
        state.record(report("working", "a"));
        state.record(report("blocked", "b"));
        state.record(report("done", "c"));
        state.record(report("error", "d"));
        state.record(report("idle", "a"));
        assert_eq!(snapshot_ids(&state), vec!["b", "c", "d"]);
        state.expire_transient();
        assert_eq!(snapshot_ids(&state), vec!["c", "d"]);
    }

    #[test]
    fn replacement_refreshes_eviction_order_and_caps_at_256() {
        let state = ProgramStatusState::default();
        for index in 0..MAX_PROGRAM_STATUS_RECORDS {
            state.record(report("working", &format!("r{index}")));
        }
        // 更新最旧一条后它成为最新；再加一条应淘汰次旧的 r1 而非 r0。
        state.record(report("blocked", "r0"));
        state.record(report("working", "new"));
        let ids = snapshot_ids(&state);
        assert_eq!(ids.len(), MAX_PROGRAM_STATUS_RECORDS);
        assert!(ids.contains(&"r0".to_string()), "刚更新的记录不得被淘汰");
        assert!(!ids.contains(&"r1".to_string()), "最久未更新的记录被淘汰");
        assert!(ids.contains(&"new".to_string()));
    }

    #[test]
    fn app_is_inherited_from_nearest_ancestor() {
        let state = ProgramStatusState::default();
        let mut root = report("working", "");
        root.app = "agent".to_string();
        state.record(root);
        let mut child = report("working", "build");
        child.app = "cargo".to_string();
        state.record(child);
        state.record(report("blocked", "build/test"));
        state.record(report("done", "other"));
        let snapshot = state.take_snapshot().expect("快照");
        let app_of = |id: &str| {
            snapshot
                .iter()
                .find(|record| record.id == id)
                .and_then(|record| record.app.clone())
        };
        assert_eq!(app_of("build/test").as_deref(), Some("cargo"));
        assert_eq!(app_of("other").as_deref(), Some("agent"));
    }

    #[test]
    fn fields_are_truncated_and_empty_becomes_none() {
        let state = ProgramStatusState::default();
        let mut long = report("working", "a");
        long.title = "题".repeat(400);
        long.progress = Some(40);
        state.record(long);
        let snapshot = state.take_snapshot().expect("快照");
        assert_eq!(snapshot[0].title.as_deref().map(str::len), Some(510));
        assert_eq!(snapshot[0].app, None);
        assert_eq!(snapshot[0].progress, Some(40));
    }

    /// BiDi/不可见/控制字符被剥离，可见内容与换行保留；ZWJ 不动。
    #[test]
    fn title_and_message_are_disarmed() {
        let state = ProgramStatusState::default();
        let mut report = report("blocked", "a");
        report.title = "ok\u{202e}evil\u{2066}x\u{200b}y\u{0007}z".to_string();
        report.message = "line1\nline2\u{feff}\u{061c}end".to_string();
        state.record(report);
        let snapshot = state.take_snapshot().expect("快照");
        assert_eq!(snapshot[0].title.as_deref(), Some("okevilxyz"));
        assert_eq!(snapshot[0].message.as_deref(), Some("line1\nline2end"));
    }

    /// 疑似密钥被擦洗，普通文案不动。
    #[test]
    fn secrets_in_title_and_message_are_scrubbed() {
        let state = ProgramStatusState::default();
        let mut report = report("error", "a");
        report.title = "failed api_key=sk-1234567890abcdef retry".to_string();
        report.message =
            "Authorization: Bearer abcdefgh12345678 token count: 42 ghp_1234567890abcd".to_string();
        state.record(report);
        let snapshot = state.take_snapshot().expect("快照");
        let title = snapshot[0].title.as_deref().expect("title");
        assert!(!title.contains("1234567890"), "密钥不得残留: {title}");
        assert!(title.contains("api_key=***"), "擦洗形态: {title}");
        let message = snapshot[0].message.as_deref().expect("message");
        assert!(
            !message.contains("abcdefgh12345678"),
            "Bearer 令牌不得残留: {message}"
        );
        assert!(
            !message.contains("ghp_1234567890"),
            "ghp 令牌不得残留: {message}"
        );
        assert!(
            message.contains("token count: 42"),
            "普通文案不动: {message}"
        );
    }

    /// 全局脏标志：记录变化后收割门控必须放行，取走后复位。
    /// 先取走一次清掉其他用例可能留下的置位；本用例的记录必然重新置位，
    /// 故断言不依赖用例执行顺序。
    #[test]
    fn record_marks_global_dirty_for_harvest_gate() {
        let _ = take_program_status_dirty();
        let state = ProgramStatusState::default();
        state.record(report("working", "build"));
        assert!(take_program_status_dirty(), "记录变化后收割门控必须放行");
    }
}
