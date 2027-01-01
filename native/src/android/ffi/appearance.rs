//! 会话外观类 JNI 导出：主题目录、主题应用与光标样式。
//!
//! 这几个导出此前寄居在字体模块里，于是 logcat 的 tag 是
//! `native::android::ffi::font`——把主题与光标记成字体事件，按 tag 过滤必然漏掉。
//! 日志 tag 取自 `log` 宏的模块路径（`native/src/android/logging.rs` 用
//! `record.target()` 作 tag），故归位到外观模块即可让 tag 与语义一致，无需任何
//! 过滤或降级。

use super::registry::session_handle;
use super::session::read_jni_string;
use super::{
    Env, EnvUnowned, JClass, JNIString, JString, Mutex, Session, ThrowRuntimeExAndFailure,
    apply_or_defer_render_config, jbyteArray, jint, jintArray, jlong, jni_str, theme,
    throw_session_missing,
};

// ── 主题 ──────────────────────────────────────────────────────────
/// 主题目录与全部调色板的一次性打包（布局见 [`crate::terminal::theme::pack_catalog`]）。
///
/// 一次同步调用取代「逐个标识取调色板」的 `1 + N` 次往返：目录在构建期即固定，
/// 进程内不变，而设置页要一次显示全部主题。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_getThemeCatalog(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
) -> jbyteArray {
    jni_export_guard!(&mut unowned_env, std::ptr::null_mut(), |env| {
        let packed = crate::terminal::theme::pack_catalog();
        match env.byte_array_from_slice(&packed) {
            Ok(array) => array.into_raw(),
            Err(error) => {
                log::error!("getThemeCatalog: byte_array_from_slice failed: {error}");
                std::ptr::null_mut()
            }
        }
    })
}

/// 按标识应用主题：终端默认色与调色板进 VT 线程，光标色与搜索高亮色供渲染态取用。
/// 标识未知即抛异常——主题真源在 [`crate::terminal::theme`]，Kotlin 无从构造清单外的主题。
///
/// `overrides` 是 `colors.properties` 的覆盖通道：19 个槽位（背景、前景、光标、16 个
/// ANSI 色），负值表示该槽沿用主题原色。合并只在此处做一次，故终端默认色、ANSI 调色板、
/// 光标色与搜索高亮色全都取自同一份合并后的调色板。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_setTheme(
    mut unowned_env: EnvUnowned<'_>,
    _class: JClass<'_>,
    session_id: jlong,
    theme_name: JString<'_>,
    overrides: jintArray,
) {
    jni_export_guard!(&mut unowned_env, (), |env| {
        let id = session_id as u64;
        let Some(name) = read_jni_string(env, &theme_name, "setTheme", "theme name") else {
            return Ok(());
        };
        let Some(entry) = theme::by_name(&name) else {
            if !env.exception_check() {
                let _ = env.throw_new(
                    jni_str!("java/lang/IllegalArgumentException"),
                    JNIString::from(format!("setTheme: unknown theme {name}")),
                );
            }
            return Ok(());
        };
        // SAFETY: `overrides` 是 JNI 方法参数，JVM 运行时保证其在本次调用期间有效。
        let Some(slots) = (unsafe { read_int_array(env, overrides, "setTheme") }) else {
            return Ok(());
        };
        let palette_override = match theme::PaletteOverride::from_slots(&slots) {
            Ok(palette_override) => palette_override,
            Err(message) => {
                throw_illegal_argument(env, &format!("setTheme: {message}"));
                return Ok(());
            }
        };
        let palette = entry.palette.with_overrides(&palette_override);
        let background = palette.background;
        // 会话句柄在注册表读锁内取、锁外用：等 VT 线程排空（上限 5s）不得按住
        // 注册表读锁——读锁挡住写锁，销毁/切换会话都要写锁，一次主题切换会把
        // 整台终端冻住 5s（`feedPty`/`focusEvent` 同款理由：锁不跨阻塞等待）。
        let Some(session) = session_handle(id) else {
            throw_session_missing(env, "setTheme");
            return Ok(());
        };
        apply_theme_to_session(&session, entry.name, palette.clone());
        // 全局锁序：注册表读锁 → 会话锁 → RENDER_STATE。`render_inner` 在阶段 3
        // 持 RENDER_STATE 反向取注册表与会话锁，若此处嵌套持有即构成环形等待
        // （parking_lot 互斥锁不可重入），渲染线程与设置应用线程将同时冻结。
        //
        // 单元格着色器的 Fix F 判定会把每个单元格的背景与 `uniforms.default_background`
        // 比对，后者取自 `Renderer::background`。不同步时终端主题与渲染器默认值不一致，
        // `is_default_background` 恒为 false，背景色判定失效。
        // 渲染状态尚不存在时只登记待回放调色板：为存一份颜色提前创建
        // 渲染器与字体管线，等于让设置下发付出 GPU 初始化的代价。
        let deferred_palette = palette.clone();
        apply_or_defer_render_config(
            |render_state| {
                render_state.palette = palette;
                render_state.renderer.set_background_color(background);
                // 主题色存于实例缓存，闲时无新 CellData 则颜色过期；VT 线程已推送换主题
                // 后的单元数据，故标记脏并整幅重绘。
                render_state.invalidate_glyph_instances();
                render_state.full_repaint = true;
            },
            |pending| pending.palette = Some(deferred_palette),
        );
        log::info!("setTheme: session {id} theme={name}");
    });
}

/// 换主题的会话侧动作：投递调色板并等 VT 线程排空。
///
/// **不取注册表锁**：等排空（上限 `FLUSH_TIMEOUT_SECS` = 5s）期间若持注册表读锁，
/// 销毁/切换会话（注册表写锁）要等满这 5s——一次主题切换把整台终端冻住。
/// 会话句柄由调用方在注册表读锁内取得、在此传入（`feedPty`/`focusEvent` 同款理由：
/// 锁不跨阻塞等待）。
///
/// 会话锁仍在锁内持有：换主题到渲染器换背景之间不容许渲染线程取走新帧，
/// 否则新单元数据会配旧背景色重绘一帧，造成新旧底色混屏。
pub(super) fn apply_theme_to_session(
    session: &Mutex<Session>,
    name: &'static str,
    palette: theme::Palette,
) {
    let session = session.lock();
    session.terminal().set_theme_palette(name, palette);
    // 先让 VT 线程把换主题后的单元数据推出来，再标记渲染脏：
    // 否则渲染线程可能先用旧单元数据 + 新背景色重绘一帧，造成新旧底色混屏。
    session.terminal().flush();
}

/// 读取 JNI `int[]`（调色板覆盖通道）。
///
/// # Safety
/// `data` 须是本次 JNI 调用期间有效的 `jintArray`（JNI 方法参数即满足）。
unsafe fn read_int_array(env: &mut Env<'_>, data: jintArray, label: &str) -> Option<Vec<i32>> {
    // SAFETY: 调用方保证 `data` 在本次调用期间有效；`from_raw` 只包装指针而不
    // 取得所有权，局部引用由 JVM 在本 native 方法返回时释放。
    let array = unsafe { jni::objects::JIntArray::from_raw(env, data) };
    let length = match array.len(env) {
        Ok(length) => length,
        Err(error) => {
            let message = jni::strings::JNIString::from(format!(
                "{label}: failed to read the override array length: {error}"
            ));
            if !env.exception_check() {
                let _ = env.throw_new(jni_str!("java/lang/RuntimeException"), &message);
            }
            return None;
        }
    };
    let mut values = vec![0i32; length];
    if let Err(error) = array.get_region(env, 0, &mut values) {
        let message = jni::strings::JNIString::from(format!(
            "{label}: failed to read the override array: {error}"
        ));
        if !env.exception_check() {
            let _ = env.throw_new(jni_str!("java/lang/RuntimeException"), &message);
        }
        return None;
    }
    Some(values)
}

// ── 光标样式 ──────────────────────────────────────────────────────
/// 设置会话的默认光标样式（`termux.properties` 的 `terminal-cursor-style`）。
///
/// `style` 取值与 Kotlin `TerminalCursorStyle` 的 `nativeValue` 对应：0 方块、1 竖线、
/// 2 下划线。越界即抛——静默回落成方块会让用户在配置文件里写的值无声失效。
///
/// 只是默认值：程序用 DECSCUSR 指定过样式时以程序为准。
#[unsafe(no_mangle)]
pub(super) extern "system" fn Java_terminal_emulator_bridge_NativeBridge_setCursorStyle<'local>(
    mut unowned_env: EnvUnowned<'local>,
    _class: JClass<'local>,
    session_id: jlong,
    style: jint,
) {
    jni_export_guard!(&mut unowned_env, (), |env| {
        let Some(cursor_style) = (match style {
            0 => Some(crate::terminal::ghostty_terminal::CursorStyle::Block),
            1 => Some(crate::terminal::ghostty_terminal::CursorStyle::Bar),
            2 => Some(crate::terminal::ghostty_terminal::CursorStyle::Underline),
            _ => None,
        }) else {
            throw_illegal_argument(
                env,
                &format!("setCursorStyle: unknown cursor style {style} (expected 0..2)"),
            );
            return Ok(());
        };
        let id = session_id as u64;
        // 会话句柄在注册表读锁内取、锁外用：抛 JNI 异常可能触发 JVM GC safepoint，
        // 持注册表锁抛异常会把整台终端冻在 safepoint 上。
        let Some(session) = session_handle(id) else {
            throw_session_missing(env, "setCursorStyle");
            return Ok(());
        };
        session.lock().terminal().set_cursor_style(cursor_style);
        log::info!("setCursorStyle: session {id} style={cursor_style:?}");
    });
}

/// 抛 `IllegalArgumentException`。错误路径可能已在 JNI 上挂起异常，重复抛会
/// 覆盖首个原因；故仅在无挂起异常时使用。
fn throw_illegal_argument(env: &mut Env<'_>, message: &str) {
    if !env.exception_check() {
        let _ = env.throw_new(
            jni_str!("java/lang/IllegalArgumentException"),
            JNIString::from(message.to_string()),
        );
    }
}
