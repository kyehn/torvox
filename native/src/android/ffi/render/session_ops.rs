use super::super::query::{session_title_inputs, u64_vec_to_long_array};
use super::super::registry::session_ids;
use super::super::{
    Env, EnvUnowned, JClass, JLongArray, JObject, ThrowRuntimeExAndFailure, jlong, jlongArray,
    jni_str, jobjectArray, jsize, jstring, throw_session_missing,
};

// ── 会话枚举与标题 ──────────────────────────────────────────────────
/// 返回活跃会话 id 的数组（长整型，非 JSON）。
///
/// 注：由 `NativeBridgeSmokeTest` 覆盖（会话枚举的 JVM 边界）；生产 Kotlin 侧
/// 在 `TerminalRuntime.sessionIds` 中跟踪 id。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_listSessions<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class: JClass<'local>,
) -> jlongArray {
    jni_export_guard!(&mut unowned_env, std::ptr::null_mut(), |env| {
        list_sessions_inner(env)
    })
}

/// 按传入顺序返回各会话的终端标题；未知会话对应元素为 null。
///
/// 会话列表刷新原本逐会话各发一次 `getTitle`，N 个会话就是 N 次同步往返。标题查询
/// 与列表刷新同批发生，故一次取回。未知会话不抛：调用方此时正在按自己的会话表回填，
/// 竞态下少一个会话是正常状态，空标题即可表达。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_getSessionTitles<
    'local,
>(
    mut unowned_env: EnvUnowned<'local>,
    _class: JClass<'local>,
    session_ids: jlongArray,
) -> jobjectArray {
    jni_export_guard!(&mut unowned_env, std::ptr::null_mut(), |env| {
        get_session_titles_inner(env, session_ids)
    })
}

pub(super) fn get_session_titles_inner(env: &mut Env<'_>, session_ids: jlongArray) -> jobjectArray {
    collect_session_strings(env, session_ids, "getSessionTitles", session_title)
}

/// 批量取字符串的公共实现：按传入顺序为每个会话取一项，取不到的留 `null`。
///
/// 各写一遍意味着要维护「读数组 → 建 `String[]` → 逐元素填充 → 任一步失败返回 null」
/// 这套 JNI 序列，而其中任何一步写错都表现为「某些项为空」，极难定位。
fn collect_session_strings(
    env: &mut Env<'_>,
    session_ids: jlongArray,
    what: &str,
    fetch: impl Fn(u64) -> Option<String>,
) -> jobjectArray {
    // SAFETY: `session_ids` 是本次 JNI 调用的实参，生命周期覆盖本函数。
    let ids = unsafe { JLongArray::from_raw(env, session_ids) };
    let Ok(length) = ids.len(env) else {
        log::error!("{what}: cannot read session id array length");
        return std::ptr::null_mut();
    };
    let mut session_id_values = vec![0 as jlong; length];
    if ids.get_region(env, 0, &mut session_id_values).is_err() {
        log::error!("{what}: cannot read session ids");
        return std::ptr::null_mut();
    }
    let Ok(string_class) = env.find_class(jni_str!("java/lang/String")) else {
        log::error!("{what}: find_class java/lang/String failed");
        return std::ptr::null_mut();
    };
    let Ok(array) = env.new_object_array(
        session_id_values.len() as jsize,
        &string_class,
        JObject::null(),
    ) else {
        log::error!("{what}: new_object_array failed");
        env.delete_local_ref(string_class);
        return std::ptr::null_mut();
    };
    env.delete_local_ref(string_class);
    for (index, id) in session_id_values.iter().enumerate() {
        // 未知会话留 null：调用方按「无此项」处理，不抛异常——批量查询发生在
        // 列表刷新途中，竞态下少一个会话是正常状态。
        let element: JObject<'_> = match fetch(*id as u64) {
            Some(text) => match env.new_string(text) {
                Ok(text) => text.into(),
                Err(error) => {
                    log::error!("{what}: cannot encode string for {id}: {error}");
                    return std::ptr::null_mut();
                }
            },
            None => JObject::null(),
        };
        let stored = array.set_element(env, index, &element);
        env.delete_local_ref(element);
        if let Err(error) = stored {
            log::error!("{what}: cannot store element {index}: {error}");
            return std::ptr::null_mut();
        }
    }
    array.into_raw()
}

/// Rust 字符串 → JNI `jstring`：编码失败返回 null，不抛异常、不吞错（调用方按 null 处理）。
pub(crate) fn string_to_jstring(env: &mut Env<'_>, text: &str) -> jstring {
    match env.new_string(text) {
        Ok(string) => string.into_raw(),
        Err(_) => std::ptr::null_mut(),
    }
}

/// 会话标识列表 → JNI `LongArray`；注册表为空时返回空数组。
pub(super) fn list_sessions_inner(env: &mut Env<'_>) -> jlongArray {
    let ids: Vec<u64> = session_ids();
    u64_vec_to_long_array(env, &ids)
}

/// 字体管线默认的图集单元尺寸（像素）。
pub(crate) const DEFAULT_FONT_CELL_SIZE: f32 = 14.0;

/// 字形管线初始化用的图集尺寸。UV 归一化的尺寸由管线自身持有并对外提供，
/// 渲染侧不再并传第二份，故此处是唯一声明点。
///
/// 取 2048²（原为 1024²）：真机约 3x 显示密度下 14sp 字形光栅化后约 40px，
/// 原图集只能容纳约 700 个字形——几百个不同字符的滚动日志屏会持续冲刷 LRU，
/// 逐帧淘汰并重新光栅化同一批字形（CPU 密集）。2048² 使容量翻两番（约 2800 个字形），
/// 且内存代价有界（设备 16MB + 暂存位图 16MB）。
pub(crate) const ATLAS_SIZE: u32 = 2048;

/// 返回某会话的终端标题（OSC 0/2），无则 null。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_getTitle<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class: JClass<'local>,
    session_id: jlong,
) -> jstring {
    jni_export_guard!(&mut unowned_env, std::ptr::null_mut(), |env| {
        // 单会话查询保持严格契约：会话未知即抛，不返回空标题——调用方要能区分
        // 「没有标题」与「会话没了」。
        let Some(title) = session_title(session_id as u64) else {
            throw_session_missing(env, "getTitle");
            return Ok(std::ptr::null_mut());
        };
        string_to_jstring(env, &title)
    })
}

/// 会话标题的查询通道外置（理由同 `wideCharTailCols`：标题随每次状态更新拉取）。
/// 会话未知返回 `None`，与 `getTitle` 的抛错契约区分开。
pub(super) fn session_title(session_id: u64) -> Option<String> {
    let (query_tx, home) = session_title_inputs(session_id)?;
    let (title, pwd) =
        crate::terminal::ghostty_terminal::GhosttyTerminal::title_and_pwd_on(&query_tx);
    Some(session_display_title(&title, &pwd, &home))
}

/// 会话显示标题：OSC 0/2 标题优先；缺失时用 OSC 7 的 `file://` pwd 回退，
/// 并把会话 home 前缀折叠为 `~`。两者都不可用时为空串。
///
/// title 非空时原样返回（不 trim）：空白标题是程序自己的选择。pwd 不是
/// `file://` 形式（裸路径与其他 scheme）时不回退——「未上报 OSC 7」是正常
/// 状态，不编造标题也不刷日志。
fn session_display_title(title: &str, pwd: &str, home: &str) -> String {
    if !title.is_empty() {
        return title.to_string();
    }
    osc7_path(pwd).map_or_else(String::new, |path| tilde_home(&path, home).unwrap_or(path))
}

/// OSC 7 `file://` URI → 本地路径；非 `file` scheme（大小写不敏感）或无路径
/// （authority 后没有 `/`）时返回 `None`。
///
/// 路径取 authority 结束后的第一个 `/` 起：`file:///p`（空 authority）、
/// `file://localhost/p` 与带主机名的形式共用同一条规则。
fn osc7_path(pwd: &str) -> Option<String> {
    let (scheme, rest) = pwd.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("file") {
        return None;
    }
    let authority_and_path = rest.strip_prefix("//")?;
    let path = authority_and_path.get(authority_and_path.find('/')?..)?;
    Some(
        percent_encoding::percent_decode_str(path)
            .decode_utf8_lossy()
            .into_owned(),
    )
}

/// 会话 home 前缀 → `~`（home 本身）或 `~/…`（子目录）；不在 home 下时原样返回。
///
/// 用 [`std::path::Path::strip_prefix`] 做组件级匹配：仅字符串前缀相同但不是
/// 同一目录的路径（`/home/user` 与 `/home/userx`）不会误替换。home 为空或
/// `/`（failsafe 默认，无真实 home）时不折叠。
fn tilde_home(path: &str, home: &str) -> Option<String> {
    if home.is_empty() || home == "/" {
        return None;
    }
    let relative = std::path::Path::new(path).strip_prefix(home).ok()?;
    if relative.as_os_str().is_empty() {
        Some("~".to_string())
    } else {
        Some(format!("~/{}", relative.to_string_lossy()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_title_falls_back_to_osc7_home() {
        assert_eq!(
            session_display_title(
                "",
                "file:///data/data/app/files/home",
                "/data/data/app/files/home"
            ),
            "~"
        );
    }

    #[test]
    fn osc7_subdirectory_tilde() {
        assert_eq!(
            session_display_title("", "file:///data/home/projects", "/data/home"),
            "~/projects"
        );
    }

    #[test]
    fn osc7_percent_decoding() {
        assert_eq!(
            session_display_title("", "file:///home/u/my%20docs", "/home/u"),
            "~/my docs"
        );
    }

    #[test]
    fn prefix_collision_does_not_tilde() {
        assert_eq!(
            session_display_title("", "file:///home/userx/docs", "/home/user"),
            "/home/userx/docs"
        );
    }

    #[test]
    fn non_file_scheme_and_bare_path_are_ignored() {
        assert_eq!(session_display_title("", "ssh://host/path", "/home/u"), "");
        assert_eq!(session_display_title("", "/bare/osc9/path", "/home/u"), "");
    }

    #[test]
    fn uri_without_path_is_ignored() {
        assert_eq!(session_display_title("", "file://localhost", "/home/u"), "");
    }

    #[test]
    fn host_authority_path_is_extracted() {
        assert_eq!(
            session_display_title("", "file://localhost/home/u/docs", "/home/u"),
            "~/docs"
        );
    }

    #[test]
    fn osc0_title_wins_over_pwd() {
        assert_eq!(
            session_display_title("vim", "file:///home/u/x", "/home/u"),
            "vim"
        );
    }

    #[test]
    fn outside_home_stays_absolute() {
        assert_eq!(session_display_title("", "file:///etc", "/home/u"), "/etc");
    }

    #[test]
    fn root_home_is_not_tilde() {
        assert_eq!(
            session_display_title("", "file:///usr/bin", "/"),
            "/usr/bin"
        );
    }
}
