package terminal.emulator.runtime

import android.annotation.SuppressLint
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import android.os.PersistableBundle
import terminal.emulator.util.runCatchingCancellable

/**
 * 全应用唯一的剪贴板访问点，封装 ClipboardManager 查找、可空处理
 * 与「剪贴板服务不可用」的日志，使调用方只需一对
 * `clipboardText()` / `setClipboardText()`。
 */
class ClipboardAccess(private val context: Context, private val tag: String = "ClipboardAccess") {
    private fun manager(): ClipboardManager? {
        val manager = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
        if (manager == null) {
            LogUtil.warn(tag, "Clipboard service not available")
        }
        return manager
    }

    /**
     * 当前主剪贴板文本：无文本内容为 `Ok(null)`（空剪贴板是合法状态）。
     *
     * 剪贴板服务不可用或读取抛异常为失败——必须与空剪贴板可区分：
     * OSC 52 读取应答把两者都写成空串会让远端 tmux/ssh 粘出空白，
     * 且看上去像是用户清空了剪贴板。
     */
    @SuppressLint("DeprecatedCall", "InlinedApi")
    fun clipboardText(): Result<String?> = runCatchingCancellable {
        val clipboard = manager() ?: error("clipboard service unavailable")
        // hasPrimaryClip()/primaryClip：无替代方案的弃用 API（API 36），
        // 平台未提供其他同步存在性查询。slack-lint 在此也标记 getPrimaryClip，
        // 尽管它在 API 37 中没有 @Deprecated 注解（规则数据滞后）——保留同样的调用，
        // 以注释说明意图。
        if (!clipboard.hasPrimaryClip()) {
            null
        } else {
            clipboard.primaryClip
                ?.getItemAt(0)
                ?.text
                ?.toString()
        }
    }.onFailure { failure ->
        // 只记异常类名：异常消息可能嵌入剪贴板文本。
        LogUtil.error(tag, "剪贴板读取失败: ${failure.javaClass.simpleName}")
    }

    @SuppressLint("DeprecatedCall", "InlinedApi")
    fun setClipboardText(text: String, label: String = "terminal clipboard") {
        val clipboard = manager() ?: return
        // setPrimaryClip()：无替代方案的弃用 API（API 36）。
        // Android 10+ 应用失焦时系统拒绝写剪贴板（SecurityException），而 OSC 52 的写入
        // 恰恰常发生在后台（远端程序输出时用户已切走）。失败必须就地记日志消化：
        // 若向上抛，渲染循环的外层 catch 会把它记成「pollAll failed」并把同帧
        // 后续的剪贴板读取应答一并丢弃——那才是真损失。
        try {
            val clip = ClipData.newPlainText(label, text)
            // 终端内容可能含口令、令牌等敏感信息：标记敏感使 Android 13+ 的剪贴板浮层
            // 不显示明文预览。旧版系统忽略该 extra，无副作用。
            clip.description.extras =
                PersistableBundle().apply {
                    putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
                }
            clipboard.setPrimaryClip(clip)
        } catch (exception: SecurityException) {
            // 只记异常类名：异常消息可能嵌入剪贴板文本。
            LogUtil.error(tag, "剪贴板写入失败: ${exception.javaClass.simpleName}")
        }
    }

    /**
     * 剪贴板里是否有可粘贴的文本；无主剪贴板、空文本剪贴、非文本项（URI/Intent 剪贴）
     * 或读取失败均为 false。非文本剪贴只读描述即排除，避免菜单反复显隐时调用
     * `getPrimaryClip()` 读取不可能粘贴的内容并触发系统剪贴板读取提示。文本剪贴仍复用
     * [clipboardText]，使空文本与真正粘贴出去的口径一致。
     */
    @SuppressLint("DeprecatedCall", "InlinedApi")
    fun hasClipboardText(): Boolean {
        val hasText = runCatchingCancellable {
            manager()?.primaryClipDescription?.hasMimeType(ClipDescription.MIMETYPE_TEXT_PLAIN) == true
        }.onFailure { failure ->
            LogUtil.error(tag, "剪贴板描述读取失败: ${failure.javaClass.simpleName}")
        }.getOrDefault(false)
        return hasText && !clipboardText().getOrNull().isNullOrEmpty()
    }

    /**
     * 剪贴板里的图片 URI；仅在用户明确执行粘贴后读取。
     *
     * 逐项按内容解析器判类型：剪贴板可同时持有文本与图片项，只有图片项能转成
     * 输入路径，读描述里的 MIME 不足以定位具体是哪一项。
     */
    @SuppressLint("DeprecatedCall", "InlinedApi")
    fun clipboardImageUri(): Uri? {
        val clipboard = manager() ?: return null
        val clip =
            runCatchingCancellable { clipboard.primaryClip }
                .onFailure { failure -> LogUtil.error(tag, "剪贴板读取失败: ${failure.javaClass.simpleName}") }
                .getOrNull() ?: return null
        for (index in 0 until clip.itemCount) {
            val uri = clip.getItemAt(index).uri ?: continue
            val mime =
                runCatchingCancellable { context.contentResolver.getType(uri) }
                    .onFailure { failure ->
                        LogUtil.error(tag, "剪贴板图片类型读取失败: ${failure.javaClass.simpleName}")
                    }.getOrNull()
            if (mime != null && mime.startsWith("image/")) return uri
        }
        return null
    }
}
