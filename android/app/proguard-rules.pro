-dontobfuscate
# JNI 入口的类名与方法名由 AGP 默认规则 `native <methods>` 保留；
# Kotlin 侧未被引用（如仅诊断/测试用）的方法随死代码移除，
# 原生库不通过 JNI 反射回调 Kotlin，因此移除它们不会影响运行时。
-keepclassmembers class * {
    @dagger.hilt.android.lifecycle.HiltViewModel <init>(...);
}
-keepattributes *Annotation*, RuntimeVisibleAnnotations, RuntimeInvisibleAnnotations, RuntimeVisibleParameterAnnotations, RuntimeInvisibleParameterAnnotations, DefaultAnnotation, AnnotationDefault, Retention
-keepattributes Signature
-keepattributes InnerClasses
-keepattributes EnclosingMethod

# Release 构建剥离调试级日志代码（`logcat-hygiene` 规范「Release 构建必须剥离调试级
# 日志代码」）：调试级的调用点连同其消息构造一起移除，故 release 的 APK 里既没有这些
# 日志，也没有它们的字符串拼接开销。
# `assumenosideeffects` 要求被移除的调用没有副作用——本仓的 `LogUtil.debug`
# 只做「拼消息 → 写 logcat」，无副作用；发布构建的等级集合封顶到信息级
# （见 `LogLevel.availableLevels`），调试级在发布构建里永远不会放行，
# 故这条假设成立。
# 成员名必须与编译产物一致：`LogUtil` 是 Kotlin `object`，`debug` 是**实例**
# 方法，`debug$default` 才是编译器为默认参数生成的静态桥接方法。写错
# `static`/`instance` 会让规则匹配不到任何成员，调用点原样留在发布 APK 里；
# 发布构建有门禁断言剥离真的发生（`verifyReleaseDebugLogsStripped`）。
# 信息、警告与错误保留：它们是排障时真正需要的信息。
-assumenosideeffects class terminal.emulator.runtime.LogUtil {
    public void debug(...);
    public static void debug$default(...);
}
