//! JNI 契约防漂移：Kotlin `external fun` 集合必须与 Rust 导出集合一致。
//!
//! 两边靠名字对接，改一侧漏另一侧只会在运行时以 `UnsatisfiedLinkError`
//! 暴露。此测试把 Kotlin 声明与硬编码期望集比对：新增/删除任一侧时
//! 必须同步另一侧并更新下表，否则测试先红。

/// 期望的导出名集合（Kotlin 方法名，Rust 侧为
/// `Java_terminal_emulator_bridge_NativeBridge_<name>`）。
const EXPECTED_EXPORTS: &[&str] = &[
    "applySearchHighlights",
    "attachWindow",
    "clearSearchHighlights",
    "clipboardResult",
    "destroySession",
    "detachWindow",
    "encodeKeyEvent",
    "encodeKeyText",
    "encodeMouseEvent",
    "encodeMouseWheel",
    "encodePaste",
    "feedPty",
    "feedTerminal",
    "focusEvent",
    "getAltScreenState",
    "getAlternateText",
    "getCellSizePacked",
    "getConfiguredTerminalColors",
    "getCursorViewportPacked",
    "getDefaultFontName",
    "getFontInfo",
    "getGridRowsColsPacked",
    "getLastCommandOutput",
    "getPresentedFrameSeq",
    "getPtySendBusyNanos",
    "getRasterScaleRange",
    "getRenderedCursorPacked",
    "getRenderedScrollbackLength",
    "getSessionScrollOffset",
    "getSessionTitles",
    "getTerminalColors",
    "getTerminalText",
    "getThemeCatalog",
    "getTitle",
    "getVisibleText",
    "getVtBusyNanos",
    "hyperlinkAt",
    "initSession",
    "listFontFamilies",
    "listSessions",
    "loadFontFile",
    "mouseTrackingActive",
    "pollEvent",
    "pollNotificationEvent",
    "prefetchRenderState",
    "pumpSessions",
    "readCoverFrame",
    "render",
    "renderWithNewOutput",
    "requestRepaint",
    "resetTerminal",
    "resize",
    "scrollbackLength",
    "scrollbackLine",
    "searchQueryMaxChars",
    "searchSelect",
    "searchSetNeedle",
    "selectAll",
    "selectWordAt",
    "selectionText",
    "semanticPromptRows",
    "semanticSelectionBounds",
    "sessionChildPid",
    "sessionForegroundProcessGroup",
    "sessionSignal",
    "setAppForeground",
    "setCursorStyle",
    "setDeviceLostInjected",
    "setExtraFontPaths",
    "setFontFamily",
    "setFontSizeInPlace",
    "setLogLevel",
    "setPixelSize",
    "setPowerPreference",
    "setRasterScale",
    "setRenderPaused",
    "setScrollOffset",
    "setScrollYPx",
    "setSelection",
    "setSurfaceLossInjected",
    "setSystemLocale",
    "setTheme",
    "switchSession",
    "waitForOutput",
    "wakeRender",
    "wideCharTailCols",
];

#[test]
fn kotlin_external_functions_match_rust_exports() {
    let kotlin_source = include_str!(
        "../../../../android/app/src/main/java/terminal/emulator/bridge/NativeBridge.kt"
    );
    let mut declared: Vec<&str> = kotlin_source
        .lines()
        .filter_map(|line| line.split_once("external fun ").map(|(_, rest)| rest))
        .filter_map(|rest| rest.split('(').next())
        .map(str::trim)
        // 注释里提及 `external fun` 的行不算声明：方法名恒为标识符。
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|character| character.is_ascii_alphanumeric() || character == '_')
        })
        .collect();
    declared.sort_unstable();
    declared.dedup();
    let mut expected: Vec<&str> = EXPECTED_EXPORTS.to_vec();
    expected.sort_unstable();
    assert_eq!(
        declared, expected,
        "NativeBridge.kt 的 external fun 与 Rust 导出期望集不一致：\
         新增/删除导出须两侧同步并更新 EXPECTED_EXPORTS"
    );
}
