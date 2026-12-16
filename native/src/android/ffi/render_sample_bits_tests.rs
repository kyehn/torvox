use super::render::{
    ALT_SCREEN_ACTIVE_BIT, CURSOR_ROW_NONE_BITS, LAST_CONTENT_ROW_NONE_BITS,
    RENDER_SAMPLE_FAILURE_BITS, SURFACE_INVALIDATED_BIT, pack_render_sample,
};

/// 全部字段的分配位（计数 0..31、输出 32、光标行 33..42、内容下沿 43..52、
/// 失效 53、备用屏 54）。逐字段取两两交集为空即证明没有任何字段越界进别家位域：
/// Kotlin 侧按固定掩码解码，越界在那一侧只会读成貌似合理的行号。
const ALLOCATED_SAMPLE_BITS: i64 = 0xFFFF_FFFF
    | (1 << 32)
    | (CURSOR_ROW_NONE_BITS << 33)
    | (LAST_CONTENT_ROW_NONE_BITS << 43)
    | SURFACE_INVALIDATED_BIT
    | ALT_SCREEN_ACTIVE_BIT;

#[test]
fn no_allocated_field_overlaps_another_field() {
    let fields = [
        ("计数", 0xFFFF_FFFFi64),
        ("输出", 1i64 << 32),
        ("光标行", CURSOR_ROW_NONE_BITS << 33),
        ("内容下沿", LAST_CONTENT_ROW_NONE_BITS << 43),
        ("失效", SURFACE_INVALIDATED_BIT),
        ("备用屏", ALT_SCREEN_ACTIVE_BIT),
    ];
    for (index, (name, bits)) in fields.iter().enumerate() {
        for (other_name, other_bits) in fields.iter().skip(index + 1) {
            assert_eq!(
                bits & other_bits,
                0,
                "字段 {name} 与 {other_name} 的位域重叠",
            );
        }
    }
    // 全集恰好覆盖 0..54 位：位 55 以上是符号扩展区，不得有字段落进去。
    assert_eq!(ALLOCATED_SAMPLE_BITS & (!0i64 << 55), 0);
}

#[test]
fn packing_never_leaks_one_field_into_another() {
    // 直接对**打包表达式**取值，而不是对常量：逐字段取遍有标志与哨兵的组合，
    // 每个字段读回后必须仍是输入原值。
    for count in [0i64, -1, 7] {
        for new_output in [0i64, 1] {
            for cursor in [0i64, 9, CURSOR_ROW_NONE_BITS] {
                for content in [0i64, 5, LAST_CONTENT_ROW_NONE_BITS] {
                    for surface in [0i64, SURFACE_INVALIDATED_BIT] {
                        for alt in [0i64, ALT_SCREEN_ACTIVE_BIT] {
                            let packed = pack_render_sample(
                                count & 0xFFFF_FFFF,
                                new_output,
                                cursor,
                                content,
                                surface,
                                alt,
                            );
                            assert_eq!(
                                packed >> 32 & 0x1,
                                new_output,
                                "输出位被污染：count={count} cursor={cursor} content={content}",
                            );
                            assert_eq!(
                                packed >> 33 & 0x3FF,
                                cursor,
                                "光标行被污染：count={count} output={new_output} content={content}",
                            );
                            assert_eq!(
                                packed >> 43 & 0x3FF,
                                content,
                                "内容下沿被污染：count={count} cursor={cursor} alt={alt}",
                            );
                            assert_eq!(
                                packed
                                    & !0xFFFF_FFFF
                                    & !(1i64 << 32)
                                    & !(0x3FFi64 << 33)
                                    & !(0x3FFi64 << 43)
                                    & !SURFACE_INVALIDATED_BIT
                                    & !ALT_SCREEN_ACTIVE_BIT,
                                0,
                                "字段之外的位被置位：count={count} cursor={cursor} content={content}",
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn packed_fields_reach_their_own_bits() {
    // 反向：每个字段确实出现在自己的位上（纯 0 打包恒真，故要非 0 输入）。
    let packed = pack_render_sample(7, 1, 9, 5, SURFACE_INVALIDATED_BIT, ALT_SCREEN_ACTIVE_BIT);
    assert_eq!(packed & 0xFFFF_FFFF, 7);
    assert_eq!(packed >> 32 & 0x1, 1);
    assert_eq!(packed >> 33 & 0x3FF, 9);
    assert_eq!(packed >> 43 & 0x3FF, 5);
    assert_eq!(packed >> 53 & 0x1, 1);
    assert_eq!(packed >> 54 & 0x1, 1);
}

#[test]
fn sample_failure_bits_report_failure_count_and_unknown_rows() {
    // 渲染计数位（0..31）全 1 即 Kotlin 侧读到的 -1；光标行与内容下沿取未知哨兵。
    assert_eq!(
        RENDER_SAMPLE_FAILURE_BITS & 0xFFFF_FFFF,
        0xFFFF_FFFF,
        "渲染计数必须为负，否则 panic 会被读成空闲帧",
    );
    assert_eq!(
        (RENDER_SAMPLE_FAILURE_BITS >> 33) & 0x3FF,
        CURSOR_ROW_NONE_BITS,
    );
    assert_eq!(
        (RENDER_SAMPLE_FAILURE_BITS >> 43) & 0x3FF,
        LAST_CONTENT_ROW_NONE_BITS,
    );
    assert_eq!(RENDER_SAMPLE_FAILURE_BITS >> 32 & 0x1, 0);
    assert_eq!(RENDER_SAMPLE_FAILURE_BITS >> 53 & 0x1, 0);
    assert_eq!(RENDER_SAMPLE_FAILURE_BITS >> 54 & 0x1, 0);
}

#[test]
fn cursor_and_content_sentinels_agree() {
    // 两条行通道共用同一哨兵值：Kotlin 侧用同一「-1 = 未知」口径解码两条通道。
    assert_eq!(CURSOR_ROW_NONE_BITS, LAST_CONTENT_ROW_NONE_BITS);
    assert_eq!(CURSOR_ROW_NONE_BITS, 0x3FF);
}

#[test]
fn alt_screen_bit_is_distinct_and_outside_the_other_fields() {
    // 备用屏位必须落在所有既有字段之外，否则会被任一掩码读成别的含义
    // （例如被行号掩码读成行号，或让失败位形带上脏位）。
    assert_eq!(ALT_SCREEN_ACTIVE_BIT, 1 << 54);
    assert_eq!(RENDER_SAMPLE_FAILURE_BITS >> 54 & 0x1, 0);
    assert_eq!(ALT_SCREEN_ACTIVE_BIT >> 33 & 0x3FF, 0);
    assert_eq!(ALT_SCREEN_ACTIVE_BIT >> 43 & 0x3FF, 0);
    assert_eq!(ALT_SCREEN_ACTIVE_BIT >> 53 & 0x1, 0);
}
