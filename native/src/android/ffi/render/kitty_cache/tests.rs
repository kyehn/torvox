//! Kitty 叠加层缓存的判定表与生命周期。
//!
//! 前一组用例走模块的公开接口 [`super::KittyOverlayCache::plan`]，钉的是「本帧
//! 要做什么」；后一组直接钉失效判定本身，覆盖各键组合的完整四元组。

use super::{KittyFrameInput, KittyOverlayCache, KittyPlacementKeys, kitty_cache_invalidation};

fn keys() -> KittyPlacementKeys {
    KittyPlacementKeys {
        session_id: 7,
        generation: 3,
        placement_generation: 11,
        rows: 24,
        cols: 80,
    }
}

/// 键与几何都没变时本帧没有任何锁外工作：否则每帧都要放锁重取、重解码整幅图。
#[test]
fn plan_is_noop_for_unchanged_keys() {
    let mut cache = KittyOverlayCache::new();
    cache.keys = keys();
    cache.cell_width = 10.0;
    cache.cell_height = 20.0;
    let plan = cache.plan(keys(), (10.0, 20.0));
    assert!(plan.is_noop(), "未变化的一帧不得放锁做锁外工作");
}

/// 单元格几何变化要先同步尺寸到终端侧再重查（旧帧像素按旧几何解算）。
#[test]
fn plan_requests_sync_and_refetch_when_cell_changes() {
    let mut cache = KittyOverlayCache::new();
    cache.keys = keys();
    cache.cell_width = 10.0;
    cache.cell_height = 20.0;
    let plan = cache.plan(keys(), (11.0, 20.0));
    assert!(!plan.is_noop());
    assert!(plan.sync_cell_size, "几何变化须同步尺寸到终端侧");
    assert!(plan.refetch_placements, "几何变化须重查放置");
}

/// 纯文本会话首帧：脏标记置位，呈现成功后清掉。
#[test]
fn apply_then_present_clears_overlay_dirty() {
    let mut cache = KittyOverlayCache::new();
    let mut renderer = crate::render::context::Renderer::new_with_no_surface();
    let plain = KittyPlacementKeys {
        generation: 0,
        ..KittyPlacementKeys::sentinel()
    };
    cache.apply(
        KittyFrameInput {
            keys: plain,
            cell_width: 10.0,
            cell_height: 20.0,
            fetched_placements: Vec::new(),
            cell_size_synced: true,
        },
        &mut renderer,
    );
    assert!(cache.overlay_dirty(), "纯文本首帧须整帧重绘");
    assert!(cache.instances().is_empty());
    cache.mark_presented();
    assert!(!cache.overlay_dirty(), "呈现成功须清掉脏标记");
}

/// 尺寸未同步时整帧推迟且**不推进键**：下一帧仍会重试完整同步。
#[test]
fn unsynced_cell_size_defers_without_advancing_keys() {
    let mut cache = KittyOverlayCache::new();
    let mut renderer = crate::render::context::Renderer::new_with_no_surface();
    let image_keys = KittyPlacementKeys {
        generation: 1,
        ..KittyPlacementKeys::sentinel()
    };
    cache.apply(
        KittyFrameInput {
            keys: image_keys,
            cell_width: 10.0,
            cell_height: 20.0,
            fetched_placements: Vec::new(),
            cell_size_synced: false,
        },
        &mut renderer,
    );
    assert!(
        !cache.overlay_dirty(),
        "同会话内尺寸未同步不改脏标记（下一帧重试即可）"
    );
    let plan = cache.plan(image_keys, (10.0, 20.0));
    assert!(
        plan.sync_cell_size && plan.refetch_placements,
        "键未推进，下一帧必须重试完整同步与重查"
    );
}

/// 任一放置键变化都必须重查放置。
///
/// 判别力：键集合此前是渲染状态里的散落字段，逐字段比较易漏——放置生成戳
/// 曾缺失时 TUI 移动图像后仍钉在旧位置；这些变化无法用旧缓存表达，只能重查。
#[test]
fn content_key_change_triggers_refetch() {
    let previous = keys();
    for changed in [
        KittyPlacementKeys {
            session_id: 8,
            ..previous
        },
        KittyPlacementKeys {
            generation: 4,
            ..previous
        },
        KittyPlacementKeys {
            placement_generation: 12,
            ..previous
        },
        KittyPlacementKeys {
            rows: 25,
            ..previous
        },
        KittyPlacementKeys {
            cols: 81,
            ..previous
        },
    ] {
        let invalidation = kitty_cache_invalidation(changed, previous, false);
        assert!(
            invalidation.refetch_placements,
            "放置键变化必须重查放置: {changed:?}"
        );
        assert!(
            invalidation.overlay_dirty,
            "放置键变化必须整帧重绘以去掉累加器里的旧图像: {changed:?}"
        );
    }
}

/// 放置生成戳变化必须重查：这是上游写明的契约（「值变了就读一次列表」）。
///
/// 判别力：ED2 在提示符行走上游 scrollClear——旧行先滚进回滚，放置随后被撤下。
/// 图像存储生成戳不变（图像仍在回滚里），只有放置生成戳推进。旧实现把这种
/// 视口平移当成「用户滚动」复用旧帧，撤下的图像就留在累加器里，要等下一次
/// 重查才消失（用户实测「clear 一下不清，两下才清」）。
#[test]
fn placement_generation_change_refetches_without_repacking_atlas() {
    let previous = keys();
    let cleared_placements = KittyPlacementKeys {
        placement_generation: previous.placement_generation + 1,
        ..previous
    };
    let invalidation = kitty_cache_invalidation(cleared_placements, previous, false);
    assert!(invalidation.refetch_placements, "放置撤下必须重查");
    assert!(invalidation.overlay_dirty, "旧图像像素必须整帧擦除");
    assert!(
        !invalidation.repack_atlas,
        "图像内容未变，不应重传图集（放置生成戳同样随滚动变化）"
    );
}

/// 滚动推进放置生成戳，故滚动也走同一条重查路径。
///
/// 判别力：旧实现为滚动单开一条「视口差量平移」通道，与上游契约冲突——
/// 上游明确写着放置随视口移动就要推进生成戳。平移近似帧既慢又易错
/// （撤下的放置无法用平移表达），删除后滚动与撤下共用一个信号。
#[test]
fn scroll_advancing_placement_generation_refetches() {
    let previous = keys();
    let scrolled = KittyPlacementKeys {
        placement_generation: previous.placement_generation + 1,
        ..previous
    };
    let invalidation = kitty_cache_invalidation(scrolled, previous, false);
    assert!(invalidation.refetch_placements, "放置随滚动移动必须重查");
    assert!(invalidation.overlay_dirty, "图像随视口移动须整帧重绘");
    assert!(!invalidation.repack_atlas, "滚动不换图像内容");
}

/// 渲染态初值的哨兵键不得与真实键相等：否则首帧被误判成「键未变」。
///
/// 判别力：哨兵取「不可能与真实值相等」的极值；一旦被改成真实值范围，
/// 首帧会跳过重查与整帧重绘，残留图像像素会黏在首帧上。
#[test]
fn sentinel_keys_force_first_frame_repaint() {
    let sentinel = KittyPlacementKeys::sentinel();
    let plain = KittyPlacementKeys {
        generation: 0,
        ..sentinel
    };
    let invalidation = kitty_cache_invalidation(plain, sentinel, false);
    assert!(!invalidation.refetch_placements, "纯文本首帧不查放置");
    assert!(invalidation.overlay_dirty, "首帧须整帧重绘");
}

/// 键与几何都没变时不重查、不重绘：否则每帧都重解码整幅图。
#[test]
fn unchanged_keys_keep_cache() {
    let previous = keys();
    let invalidation = kitty_cache_invalidation(previous, previous, false);
    assert!(!invalidation.refetch_placements);
    assert!(!invalidation.overlay_dirty);
    assert!(!invalidation.sync_cell_size);
    assert!(!invalidation.repack_atlas);
}

/// 单元格几何变化要先同步尺寸到终端侧再重查：旧帧像素尺寸按旧几何解算，
/// 不同步则图像按错误尺寸重算。
#[test]
fn cell_geometry_change_syncs_size_before_refetch() {
    let previous = keys();
    let invalidation = kitty_cache_invalidation(previous, previous, true);
    assert!(invalidation.sync_cell_size, "几何变化须同步尺寸到终端侧");
    assert!(invalidation.refetch_placements, "几何变化须重查放置");
    assert!(invalidation.overlay_dirty);
    assert!(!invalidation.repack_atlas, "几何变化不换图集");
}

/// 换会话要同步尺寸并重打包图集：新会话的图像集与几何都与旧会话无关。
#[test]
fn session_change_syncs_size_and_repacks_atlas() {
    let previous = keys();
    let changed = KittyPlacementKeys {
        session_id: 8,
        ..previous
    };
    let invalidation = kitty_cache_invalidation(changed, previous, false);
    assert!(invalidation.sync_cell_size, "换会话须把尺寸同步到新会话");
    assert!(invalidation.refetch_placements);
    assert!(invalidation.repack_atlas, "换会话须重打包图集");
    assert!(invalidation.overlay_dirty);
}

/// 生成戳变化表示图像增删：须重打包图集，但不必改单元格尺寸。
#[test]
fn generation_change_repacks_atlas_only() {
    let previous = keys();
    let changed = KittyPlacementKeys {
        generation: 4,
        ..previous
    };
    let invalidation = kitty_cache_invalidation(changed, previous, false);
    assert!(invalidation.repack_atlas, "生成戳变化须重打包图集");
    assert!(invalidation.refetch_placements);
    assert!(!invalidation.sync_cell_size, "生成戳变化不涉及单元格尺寸");
}

/// 「空图集 → 首张图像」这一跳必须把渲染侧的单元格几何同步到终端侧。
///
/// 会话此前一直是纯文本：终端侧从未收到**渲染侧**的单元格几何——宿主推去的
/// 是按 surface 像素整除的近似值（光栅缩放时每列差 1px）。终端按近似值算出的
/// 图像像素尺寸与渲染侧对不上：80 列宽的图像即差 80px，压到相邻单元格上。
///
/// 判别力：旧实现只在「几何变化」或「换会话」时同步，这一跳两者都不成立
/// （几何未变、还是同一个会话），于是尺寸永远对不上。
#[test]
fn first_image_after_pure_text_syncs_cell_size() {
    let previous = KittyPlacementKeys {
        generation: 0,
        ..keys()
    };
    let first_image = KittyPlacementKeys {
        generation: 1,
        ..previous
    };
    let invalidation = kitty_cache_invalidation(first_image, previous, false);
    assert!(
        invalidation.sync_cell_size,
        "首张图像前必须把渲染侧的单元格几何同步到终端侧"
    );
    assert!(invalidation.refetch_placements, "首张图像须重查放置");
    assert!(invalidation.repack_atlas, "首张图像须重打包图集");
}

/// 纯文本会话（生成戳 0）不触发任何图像路径，但撤下图像时仍须整帧重绘，
/// 否则累加器里残留的图像像素不会消失。
#[test]
fn pure_text_session_skips_image_paths_but_clears_residue() {
    let previous = keys();
    let plain = KittyPlacementKeys {
        generation: 0,
        ..previous
    };
    let invalidation = kitty_cache_invalidation(plain, previous, false);
    assert!(!invalidation.refetch_placements, "纯文本不重查放置");
    assert!(!invalidation.sync_cell_size);
    assert!(!invalidation.repack_atlas);
    assert!(
        invalidation.overlay_dirty,
        "图像撤下后须整帧重绘以清掉残留像素"
    );

    let still_plain = kitty_cache_invalidation(plain, plain, false);
    assert!(!still_plain.overlay_dirty, "纯文本会话状态未变时不重绘");
}

/// 单元格几何未同步时：同会话保留缓存（图像不得消失），换会话丢弃并整帧重绘。
///
/// 判别力：把推迟分支改成无条件清空时，同会话断言立刻判红；改成无条件保留时，
/// 换会话断言判红（旧会话的图像会被画到新会话上）。
#[test]
fn unsynced_sync_keeps_cache_for_same_session_and_discards_on_session_change() {
    use crate::render::KittyGraphicsInstance;
    use crate::terminal::ghostty_terminal::KittyPlacementFrame;

    let mut cache = KittyOverlayCache::new();
    cache.keys = keys();
    cache.cell_width = 10.0;
    cache.cell_height = 20.0;
    cache.frames = vec![KittyPlacementFrame {
        image_id: 1,
        viewport_col: 0,
        viewport_row: 0,
        pixel_width: 4,
        pixel_height: 4,
        source_x: 0,
        source_y: 0,
        source_width: 4,
        source_height: 4,
        cell_offset_x: 0,
        cell_offset_y: 0,
        layer: 0,
        image_width: 4,
        image_height: 4,
        image_rgba: vec![0u8; 64].into(),
    }];
    cache.instances = vec![KittyGraphicsInstance::new(
        [0.0; 2], [4.0; 2], [0.0; 2], [4.0; 2], 1.0,
    )];
    let mut renderer = crate::render::context::Renderer::new_with_no_surface();

    cache.apply(
        KittyFrameInput {
            keys: keys(),
            cell_width: 10.0,
            cell_height: 20.0,
            fetched_placements: Vec::new(),
            cell_size_synced: false,
        },
        &mut renderer,
    );
    assert_eq!(cache.frames.len(), 1, "同会话抢锁失败不得丢弃放置帧");
    assert_eq!(
        cache.instances.len(),
        1,
        "同会话抢锁失败不得让屏幕上的图像消失"
    );

    let other_session = KittyPlacementKeys {
        session_id: 8,
        ..keys()
    };
    cache.apply(
        KittyFrameInput {
            keys: other_session,
            cell_width: 10.0,
            cell_height: 20.0,
            fetched_placements: Vec::new(),
            cell_size_synced: false,
        },
        &mut renderer,
    );
    assert!(cache.frames.is_empty(), "换会话必须丢弃上一会话的放置帧");
    assert!(cache.instances.is_empty(), "换会话必须丢弃上一会话的实例");
    assert!(
        cache.overlay_dirty(),
        "丢弃后必须整帧重绘，清掉累加器里的旧图像像素"
    );
}
