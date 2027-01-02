use super::acquire::{
    AcquireLane, ResultHandoff, acquire_worker_tx, clear_to_background, discard_unqueued_request,
    drain_in_flight_acquires,
};
use super::bands::{
    band_copy_ranges, instance_upload_layout, partial_frame_bands, partial_instance_uploads,
    presented_copy_ranges,
};
use super::frame::instance_buffer_grown_size;
use crate::render::Renderer;

#[test]
fn acquire_worker_is_singleton() {
    let tx1 = acquire_worker_tx();
    let tx2 = acquire_worker_tx();
    assert!(
        std::ptr::eq(tx1, tx2),
        "acquire_worker must return the same sender each call"
    );
}

// ── 在途取帧排干（AcquireLane）判定表 ──

fn idle_lane() -> AcquireLane {
    AcquireLane {
        in_flight: parking_lot::Mutex::new(0),
        idle: parking_lot::Condvar::new(),
    }
}

/// 无在途取帧时排干必须立即成功：`attach_surface` 的首次挂载与一切正常
/// surface 切换都靠这条路径直接放行，绝不能凭空等待。
#[test]
fn drain_succeeds_immediately_when_idle() {
    assert!(idle_lane().drain(std::time::Duration::from_millis(0)));
}

/// 有在途取帧时排干必须在期限后**失败**，而不是假装成功——
/// 假装成功正是同窗口重建撞 `ERROR_NATIVE_WINDOW_IN_USE_KHR` 的原因。
#[test]
fn drain_times_out_while_a_request_is_in_flight() {
    let lane = idle_lane();
    lane.begin();
    assert!(!lane.drain(std::time::Duration::from_millis(10)));
}

/// 工作线程销账后，已在等待的排干方必须被唤醒：release→attach 同址的
/// 恢复路径靠这条唤醒在同一次调用里完成重建，而不是退回拒绝分支。
#[test]
fn drain_wakes_up_when_the_in_flight_request_finishes() {
    let lane = std::sync::Arc::new(idle_lane());
    lane.begin();
    let finisher = std::sync::Arc::clone(&lane);
    let worker = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(30));
        finisher.finish();
    });
    assert!(lane.drain(std::time::Duration::from_secs(5)));
    worker.join().expect("finisher thread joins");
}

/// 全局 lane 在任何取帧之前处于排干态：首个 `attach_surface`（尚无旧 surface）
/// 不得被守卫拦住。
#[test]
fn global_lane_is_drained_before_any_acquire() {
    assert!(drain_in_flight_acquires(std::time::Duration::from_millis(
        0
    )));
}

/// 退回的请求必须先于在途计数归零被销毁：克隆还在时计数就归零，排干方会以为
/// 「没有克隆在途」而放行同窗口重建，随即撞上 `ERROR_NATIVE_WINDOW_IN_USE_KHR`。
///
/// 判别力：把销毁与销账两行对调，探针析构时看到的计数即为 0，断言立刻判红。
#[test]
fn unqueued_request_is_destroyed_before_the_lane_count_drops() {
    /// 析构时检查在途计数的探针：请求被销毁的那一刻，计数必须仍为 1。
    struct DropProbe {
        lane: std::sync::Arc<AcquireLane>,
    }
    impl Drop for DropProbe {
        fn drop(&mut self) {
            let in_flight = self.lane.in_flight.lock();
            assert_eq!(
                *in_flight, 1,
                "请求销毁时在途计数必须仍为 1：克隆尚未消失，计数不得先归零"
            );
        }
    }

    let lane = std::sync::Arc::new(idle_lane());
    lane.begin();
    discard_unqueued_request(
        &lane,
        DropProbe {
            lane: std::sync::Arc::clone(&lane),
        },
    );
    assert!(lane.drain(std::time::Duration::from_millis(0)));
}

// ── 取纹理结果的交接（ResultHandoff）──

/// 渲染线程先放弃：工作线程回送时必须拿回结果自行归还。
///
/// 拿不回结果即意味着纹理无人归还——Vulkan 后端丢弃未呈现纹理是空实现，那张
/// 交换链图像永不归还，累积几帧后终端永久停帧。
#[test]
fn handoff_hands_the_result_to_the_worker_when_the_render_thread_abandoned_first() {
    let handoff = ResultHandoff::new();
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    assert!(handoff.abandon(&receiver).is_none());
    assert_eq!(handoff.deliver(&sender, 7), Err(7));
}

/// 工作线程先回送、渲染线程后放弃：结果仍在通道里，渲染线程必须取回它。
///
/// 取不回即意味着纹理随通道析构而无人归还（与上一条同一条后果）。
#[test]
fn handoff_hands_the_late_result_back_to_the_render_thread() {
    let handoff = ResultHandoff::new();
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    assert!(handoff.deliver(&sender, 7).is_ok());
    assert_eq!(handoff.abandon(&receiver), Some(7));
}

/// 同一个结果不会被交出去两次：取走之后再次放弃拿不到任何东西。
#[test]
fn handoff_never_hands_the_result_out_twice() {
    let handoff = ResultHandoff::new();
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    assert!(handoff.deliver(&sender, 7).is_ok());
    assert_eq!(handoff.abandon(&receiver), Some(7));
    assert!(handoff.abandon(&receiver).is_none());
}

/// 并发交接：渲染线程放弃与工作线程回送同时发生时，结果 MUST 恰好被一方取走。
///
/// 协议的全部价值在「互斥」二字：两边都取到会让同一张纹理被归还两次，两边都没
/// 取到则纹理随通道析构而无人归还（Vulkan 后端丢弃未呈现纹理是空实现，那张交换链
/// 图像永不归还，累积后终端永久停帧）。上面两条用例只覆盖了两种固定先后次序，
/// 本用例以真实线程反复制造这个交错，把「恰好一方取走」钉成并发下的不变量。
#[test]
fn handoff_gives_the_result_to_exactly_one_side_under_concurrency() {
    for _ in 0..1000 {
        let handoff = std::sync::Arc::new(ResultHandoff::new());
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        let worker_handoff = std::sync::Arc::clone(&handoff);
        let worker = std::thread::spawn(move || worker_handoff.deliver(&sender, 7u32).is_err());
        let render_thread_took = handoff.abandon(&receiver).is_some();
        let worker_took = worker.join().expect("worker thread joins");
        assert_ne!(
            render_thread_took, worker_took,
            "结果必须恰好被一方取走：渲染线程取到={render_thread_took}，工作线程取到={worker_took}"
        );
    }
}

// ── should_render_partial 判定表 ──

/// `(ready, invalidated, bands, kgp) -> partial`
fn partial(args: (bool, bool, usize, bool)) -> bool {
    Renderer::should_render_partial(args.0, args.1, args.2, args.3)
}

/// 已构建、尺寸匹配、代际一致、含脏行。
fn built_cache() -> crate::render::cell_builder::CachedInstances {
    let mut cache = crate::render::cell_builder::CachedInstances::new(4, 2);
    cache.update_for_test(&[2usize, 3, 3, 6]);
    cache
}

/// 两段上传的字节边界：清除段与真实例在同一缓冲内不得重叠，且末段终点须等于
/// 两段合计（容量按此一次算足；先写清除段再为真实例扩容会把清除段丢掉）。
#[test]
fn instance_upload_layout_table() {
    let stride = std::mem::size_of::<crate::render::CellInstance>() as u64;
    assert!(
        stride > 0 && stride.is_multiple_of(4),
        "顶点偏移须 4 字节对齐"
    );
    for (clear_count, draw_count) in [(0usize, 0usize), (0, 5), (3, 5), (1, 0)] {
        let (clear_end, draw_end) = instance_upload_layout(clear_count, draw_count);
        assert_eq!(
            clear_end,
            clear_count as u64 * stride,
            "{clear_count}/{draw_count}"
        );
        assert_eq!(
            draw_end,
            (clear_count + draw_count) as u64 * stride,
            "{clear_count}/{draw_count}"
        );
        assert!(clear_end <= draw_end, "真实例起点不得早于清除段终点");
    }
}

/// 脏带实例上传计划：每段脏带只传自己的实例切片，偏移与绘制槽位同一坐标系。
#[test]
fn partial_instance_uploads_cover_only_dirty_bands() {
    let stride = std::mem::size_of::<crate::render::CellInstance>() as u64;
    let clear_end = 2 * stride;
    let bands = [
        crate::render::cell_builder::DirtyBand {
            start_row: 1,
            end_row_exclusive: 2,
            instance_start: 2,
            instance_end: 3,
        },
        crate::render::cell_builder::DirtyBand {
            start_row: 5,
            end_row_exclusive: 6,
            instance_start: 10,
            instance_end: 12,
        },
    ];
    let plan = partial_instance_uploads(&bands, 12, clear_end);
    assert_eq!(
        plan,
        vec![
            (clear_end + 2 * stride, 2..3),
            (clear_end + 10 * stride, 10..12)
        ],
        "每段脏带的字节偏移须落在自己的槽位区间"
    );
    // 干净行的实例不传：上传量只与脏带覆盖的实例成正比。
    let uploaded: usize = plan.iter().map(|(_, range)| range.len()).sum();
    assert_eq!(uploaded, 3);
    assert!(uploaded < 12, "部分帧不得按整帧实例量上传");
}

/// 空脏带列表、空切片与整段越界的切片都不得产生非法上传段。
#[test]
fn partial_instance_uploads_skip_empty_and_out_of_range_bands() {
    let stride = std::mem::size_of::<crate::render::CellInstance>() as u64;
    let band =
        |instance_start: usize, instance_end: usize| crate::render::cell_builder::DirtyBand {
            start_row: 0,
            end_row_exclusive: 1,
            instance_start,
            instance_end,
        };
    assert!(partial_instance_uploads(&[], 10, 0).is_empty());
    assert!(
        partial_instance_uploads(&[band(4, 4)], 10, 0).is_empty(),
        "空切片的脏带没有可上传的实例"
    );
    assert!(
        partial_instance_uploads(&[band(12, 14)], 10, 0).is_empty(),
        "整段越界的脏带不得越界读取"
    );
    // 尾部越界裁到实例数末尾：仍是一段不越界的上传。
    assert_eq!(
        partial_instance_uploads(&[band(8, 12)], 10, 0),
        vec![(8 * stride, 8..10)]
    );
}

/// 脏带拷贝区间只覆盖脏带行（按滚动偏移平移、钳到帧高），
/// 相接的带合并为一段拷贝。
#[test]
fn band_copy_ranges_cover_only_dirty_rows() {
    let band =
        |start_row: usize, end_row_exclusive: usize| crate::render::cell_builder::DirtyBand {
            start_row,
            end_row_exclusive,
            instance_start: 0,
            instance_end: 0,
        };
    // 行高 20：带 [1,2) 与 [3,4) 各 20px（上下各扩一像素），中间干净行不拷。
    assert_eq!(
        band_copy_ranges(&[band(1, 2), band(3, 4)], 20.0, 0.0, 200),
        vec![(19, 41), (59, 81)]
    );
    // 相接带合并；滚动偏移同量平移（累加器是屏幕空间）。
    assert_eq!(
        band_copy_ranges(&[band(1, 2), band(2, 3)], 20.0, 5.0, 200),
        vec![(24, 66)]
    );
    // 几何未就绪或帧高为零时无区间，调用方据此整幅拷贝。
    assert!(band_copy_ranges(&[band(1, 2)], 0.0, 0.0, 200).is_empty());
    assert!(band_copy_ranges(&[band(1, 2)], 20.0, 0.0, 0).is_empty());
}

/// 部分帧拷贝取本帧与最近 `age - 1` 帧历史损伤的并集（交换链图像
/// 年龄假设 ≤4）；年龄未知/为 0/超限、历史不足以证明图像已写过、
/// 或本帧损伤为空时整幅拷贝，不得呈现未定义像素。
#[test]
fn presented_copy_ranges_union_damage_history() {
    // 历史旧→新共 4 帧：最旧一帧 (180, 200) 只作已呈现证明，
    // 年龄 4 的并集取最近 3 帧 + 本帧，不得把它算进来。
    let history = vec![
        vec![(180, 200)],
        vec![(0, 20)],
        vec![(100, 120)],
        vec![(40, 60)],
    ];
    assert_eq!(
        presented_copy_ranges(&[(60, 80)], &history, 200, Some(4)),
        vec![(0, 20), (40, 80), (100, 120)],
        "并集须覆盖年龄内历史损伤，相接区间合并"
    );
    // 年龄更小时只回溯 age - 1 帧。
    assert_eq!(
        presented_copy_ranges(&[(60, 80)], &history, 200, Some(2)),
        vec![(40, 80)],
        "年龄 2 只须本帧与上一帧损伤"
    );
    // 差一陷阱：历史只有 3 帧时年龄 4 的图像可能从未写过，整幅拷贝。
    assert_eq!(
        presented_copy_ranges(&[(60, 80)], &history[..3], 200, Some(4)),
        vec![(0, 200)],
        "历史少于年龄整幅拷贝"
    );
    assert_eq!(
        presented_copy_ranges(&[(60, 80)], &history[..1], 200, Some(2)),
        vec![(0, 200)],
        "历史少于年龄整幅拷贝（小年龄同理）"
    );
    // 年龄未知 / 0（平台报 0 即未知）/ 超过假设上限 4：一律整幅。
    for age in [None, Some(0), Some(5), Some(usize::MAX)] {
        assert_eq!(
            presented_copy_ranges(&[(60, 80)], &history, 200, age),
            vec![(0, 200)],
            "年龄 {age:?} 必须整幅拷贝"
        );
    }
    assert_eq!(
        presented_copy_ranges(&[], &history, 200, Some(4)),
        vec![(0, 200)],
        "本帧损伤为空整幅拷贝"
    );
    assert!(presented_copy_ranges(&[(0, 20)], &history, 0, Some(4)).is_empty());
}

/// 滚动大跳变判定：跳满一整行、几何未知时的非零变化、非有限值
/// 都算大跳变（历史坐标失效）；亚行连续变化不算。
#[test]
fn large_scroll_jump_table() {
    assert!(!Renderer::is_large_scroll_jump(0.0, 0.0, 20.0));
    assert!(
        !Renderer::is_large_scroll_jump(19.5, 0.0, 20.0),
        "亚行变化不算"
    );
    assert!(
        Renderer::is_large_scroll_jump(20.0, 0.0, 20.0),
        "跳满一行算"
    );
    assert!(
        Renderer::is_large_scroll_jump(-25.0, 5.0, 20.0),
        "反向大跳算"
    );
    assert!(
        Renderer::is_large_scroll_jump(1.0, 0.0, 0.0),
        "行高未知时非零变化保守算大跳变"
    );
    assert!(!Renderer::is_large_scroll_jump(0.0, 0.0, 0.0));
    assert!(Renderer::is_large_scroll_jump(f32::NAN, 0.0, 20.0));
    assert!(Renderer::is_large_scroll_jump(0.0, f32::INFINITY, 20.0));
}

/// 年龄假设状态机：初始未知，攒满 4 次已呈现帧后成立；切后台
/// （暂停/恢复）、surface 判死/丢弃、取纹理无 surface 失败都作废
/// 并清空历史；同值重复暂停不作废。
#[test]
fn swapchain_age_assumption_lifecycle() {
    let mut renderer = Renderer::new_with_no_surface();
    assert_eq!(renderer.assumed_swapchain_age(), None, "初始年龄未知");
    for _ in 0..3 {
        renderer.record_presented_damage(vec![(0, 20)]);
        assert_eq!(
            renderer.assumed_swapchain_age(),
            None,
            "未攒满 4 帧不得部分拷贝"
        );
    }
    renderer.record_presented_damage(vec![(0, 20)]);
    assert_eq!(renderer.assumed_swapchain_age(), Some(4));
    // 历史只保留最近 4 帧。
    renderer.record_presented_damage(vec![(20, 40)]);
    assert_eq!(renderer.presented_damage_history.len(), 4);
    assert_eq!(renderer.presented_damage_history[3], vec![(20, 40)]);

    // 切后台：暂停作废；同值重复暂停不作废（恢复后攒的历史保留）。
    renderer.set_render_paused(true);
    assert_eq!(renderer.assumed_swapchain_age(), None, "暂停须作废年龄");
    assert!(renderer.presented_damage_history.is_empty());
    for _ in 0..4 {
        renderer.record_presented_damage(vec![(0, 20)]);
    }
    renderer.set_render_paused(true);
    assert_eq!(
        renderer.assumed_swapchain_age(),
        Some(4),
        "同值重复暂停不得作废"
    );
    // 恢复同样作废且强制全量重绘。
    renderer.frame_invalidated = false;
    renderer.set_render_paused(false);
    assert_eq!(renderer.assumed_swapchain_age(), None, "恢复须作废年龄");
    assert!(renderer.frame_invalidated, "恢复须全量重绘");

    // surface 判死/丢弃作废。
    for _ in 0..4 {
        renderer.record_presented_damage(vec![(0, 20)]);
    }
    renderer.mark_surface_invalidated();
    assert_eq!(renderer.assumed_swapchain_age(), None, "判死须作废年龄");
    for _ in 0..4 {
        renderer.record_presented_damage(vec![(0, 20)]);
    }
    renderer.discard_surface();
    assert_eq!(renderer.assumed_swapchain_age(), None, "丢弃须作废年龄");

    // 无 surface 取纹理失败作废（begin_frame 提前返回路径）。
    for _ in 0..4 {
        renderer.record_presented_damage(vec![(0, 20)]);
    }
    assert!(renderer.begin_frame().is_none());
    assert_eq!(
        renderer.assumed_swapchain_age(),
        None,
        "取纹理失败须作废年龄"
    );
}

/// KGP 实例脏判定：未变且缓冲完好时跳过上传；脏标志、字节变化、
/// 缓冲缺失/过小任一成立即上传；空实例永不传。
#[test]
fn kgp_upload_needed_table() {
    let instance = crate::render::KittyGraphicsInstance::new(
        [0.0, 0.0],
        [10.0, 10.0],
        [0.0, 0.0],
        [10.0, 10.0],
        1.0,
    );
    let moved = crate::render::KittyGraphicsInstance::new(
        [5.0, 0.0],
        [10.0, 10.0],
        [0.0, 0.0],
        [10.0, 10.0],
        1.0,
    );
    let stride = std::mem::size_of::<crate::render::KittyGraphicsInstance>() as u64;
    assert!(
        !Renderer::kgp_upload_needed(false, &[instance], &[instance], Some(stride)),
        "未变且缓冲完好须跳过"
    );
    assert!(Renderer::kgp_upload_needed(
        true,
        &[instance],
        &[instance],
        Some(stride)
    ));
    assert!(Renderer::kgp_upload_needed(
        false,
        &[instance],
        &[moved],
        Some(stride)
    ));
    assert!(Renderer::kgp_upload_needed(
        false,
        &[instance],
        &[instance],
        None
    ));
    assert!(Renderer::kgp_upload_needed(
        false,
        &[instance],
        &[instance],
        Some(stride - 1)
    ));
    assert!(
        !Renderer::kgp_upload_needed(true, &[instance], &[], None),
        "空实例永不传"
    );
}

#[test]
fn dirty_rows_yield_bands_when_cache_matches() {
    let cache = built_cache();
    let bands = partial_frame_bands(
        true,
        Some(&cache),
        4,
        2,
        0,
        Some(&[false, true, false, true]),
    )
    .expect("cache 一致且本帧走增量时必须给出脏带");
    assert_eq!(bands.len(), 2);
    assert_eq!((bands[0].start_row, bands[0].end_row_exclusive), (1, 2));
    assert_eq!((bands[0].instance_start, bands[0].instance_end), (2, 3));
}

/// 回归钉：掩码与行数不齐时必须走安全分支，绝不越界。
///
/// `compute_dirty_bands` 产出的行号会直达 `cache.band_slice` →
/// `row_ends[row]`，而 `row_ends` 的长度只由 `is_compatible(rows, cols)`
/// 保证与 `rows` 相等，**不**由掩码长度保证。此前掩码被原样喂进去，唯一的
/// 防线是 `band_slice` 里的 `debug_assert!`——release 构建形同虚设，
/// 渲染线程会当场越界 panic。判别力看：获得与 4 行等长掩码相同的带。
#[test]
fn overlong_dirty_mask_is_truncated_not_indexed_out_of_bounds() {
    let cache = built_cache();
    // 掩码比行数长（前 4 位与等长用例完全相同，多出的 3 位全是脏行）。
    let bands = partial_frame_bands(
        true,
        Some(&cache),
        4,
        2,
        0,
        Some(&[false, true, false, true, true, true, true]),
    )
    .expect("超长掩码应截断后照常给出脏带");
    // 与等长掩码的结果逐字段一致：多出的位必须被忽略。
    let expected = partial_frame_bands(
        true,
        Some(&cache),
        4,
        2,
        0,
        Some(&[false, true, false, true]),
    )
    .expect("等长对照");
    assert_eq!(bands.len(), expected.len());
    for (band, want) in bands.iter().zip(expected.iter()) {
        assert_eq!(
            (band.start_row, band.end_row_exclusive),
            (want.start_row, want.end_row_exclusive)
        );
        assert_eq!(
            (band.instance_start, band.instance_end),
            (want.instance_start, want.instance_end)
        );
    }
    assert!(
        bands.iter().all(|band| band.start_row < 4),
        "行号必须落在 [0, rows) 内"
    );
}

/// 掩码比行数短时不能取到全部行：宁可整屏重画，也不拿不完整的脏带做增量更新
/// （漏掉的行会一直停在累加器里的旧像素上）。
#[test]
fn short_dirty_mask_falls_back_to_a_full_redraw() {
    let cache = built_cache();
    assert!(
        partial_frame_bands(true, Some(&cache), 4, 2, 0, Some(&[true, true])).is_none(),
        "掩码短于行数时必须放弃稀疏带"
    );
}

/// 全量重建（换字体、缩放、缓存失效）时每格 UV 与几何都换了：稀疏带会让
/// 干净行沿用累加器里的旧像素，必须强制全量重绘。这是「换字体后整屏仍是
/// 旧字」的回归钉。
#[test]
fn full_rebuild_never_yields_partial_bands() {
    let cache = built_cache();
    assert!(
        partial_frame_bands(
            false,
            Some(&cache),
            4,
            2,
            0,
            Some(&[false, true, false, true])
        )
        .is_none()
    );
}

/// 缓存未构建时（尺寸上「兼容」但一行数据都没有）不得据稀疏带做部分渲染。
#[test]
fn unbuilt_cache_yields_no_bands() {
    let cache = crate::render::cell_builder::CachedInstances::new(4, 2);
    assert!(partial_frame_bands(true, Some(&cache), 4, 2, 0, Some(&[true; 4])).is_none());
}

/// 尺寸变化（缩放）与图集代际变化（UV 已搬迁）同样强制全量。
#[test]
fn incompatible_size_or_generation_yields_no_bands() {
    let cache = built_cache();
    assert!(partial_frame_bands(true, Some(&cache), 8, 2, 0, Some(&[true; 4])).is_none());
    assert!(partial_frame_bands(true, Some(&cache), 4, 2, 7, Some(&[true; 4])).is_none());
}

#[test]
fn missing_cache_or_mask_yields_no_bands() {
    let cache = built_cache();
    assert!(partial_frame_bands(true, None, 4, 2, 0, Some(&[true; 4])).is_none());
    assert!(partial_frame_bands(true, Some(&cache), 4, 2, 0, None).is_none());
}

/// 空脏掩码不产生带——与构建行为一致，无带即由 `should_render_partial` 的
/// `band_count > 0` 判为全量重绘。
#[test]
fn empty_mask_yields_no_bands() {
    let cache = built_cache();
    let bands = partial_frame_bands(true, Some(&cache), 4, 2, 0, Some(&[false; 4]))
        .expect("路径本身可用，只是没有脏行");
    assert_eq!(bands, []);
    assert!(!Renderer::should_render_partial(
        true,
        false,
        bands.len(),
        false
    ));
}

// ── 滚动一致性门控（fix-scroll-residual-tearing） ──────────────

/// 滚动一致性门控决策表：仅当亚行余量相对上一呈现帧发生变化时强制全量。
#[test]
fn scroll_offset_active_decision_table() {
    let active = Renderer::is_scroll_offset_active;
    // 偏移为零且与上一帧一致：可走部分路径。
    assert!(!active(0.0, 0.0), "rest state must allow partial bands");
    // 余量稳定（含拖动中停住）：不再强制全量，避免空闲帧每帧全量重绘。
    assert!(
        !active(15.375, 15.375),
        "stable non-zero offset must allow partial bands"
    );
    // 开始拖动：余量从 0 变为非零，强制全量。
    assert!(active(15.375, 0.0), "starting a drag must force full");
    // 回落至零：余量变化，强制全量。
    assert!(active(0.0, 15.375), "settling back to zero must force full");
    // 余量变化：强制全量。
    assert!(active(1.0, 2.0), "offset change must force full");
    // 亚 EPSILON 的变化视为浮点噪声，不强制全量。
    assert!(
        !active(0.0, f32::EPSILON),
        "sub-epsilon change must not force full"
    );
}

/// 脏带清除实例：每带一个纯色四边形，覆盖该带完整像素矩形（空单元有光标时只发
/// 光标标记，格内其余区域不被本帧覆盖，会残留陈旧光标像素）。
#[test]
fn band_clear_instances_cover_band_rect() {
    let renderer = Renderer::new_with_no_surface();
    let bands = vec![
        crate::render::cell_builder::DirtyBand {
            start_row: 0,
            end_row_exclusive: 1,
            instance_start: 0,
            instance_end: 80,
        },
        crate::render::cell_builder::DirtyBand {
            start_row: 3,
            end_row_exclusive: 5,
            instance_start: 240,
            instance_end: 400,
        },
    ];
    let cell_height = 44.0;
    let clears = renderer.band_clear_instances(&bands, cell_height, 1080, 2400);
    assert_eq!(clears.len(), 2, "one clear quad per band");
    assert_eq!(clears[0].quad_origin, [0.0, 0.0]);
    assert_eq!(clears[0].quad_size, [1080.0, cell_height]);
    assert_eq!(clears[1].quad_origin, [0.0, 3.0 * cell_height]);
    assert_eq!(clears[1].quad_size, [1080.0, 2.0 * cell_height]);
    // 纯色填充：无字形，清除色由背景承担。
    assert_eq!(clears[0].atlas_size, [0.0; 2]);
    assert_eq!(crate::render::unpack_color(clears[0].background)[3], 1.0);
    // 退化几何不产生清除。
    assert!(
        renderer
            .band_clear_instances(&bands, 0.0, 1080, 2400)
            .is_empty()
    );
}

/// 脏带清除不得侵入相邻行的边界像素：向外取整会在选区/搜索高亮的整行着色里
/// 留下 1px 背景色缝隙（「文本选择 不同行间存在空隙」）。分数单元高
/// （模拟器实测 44.625）才暴露，整数高看不出。
#[test]
fn band_clear_range_does_not_bleed_into_neighbour_rows() {
    let cell_height = 44.625_f32;
    // 单元四边形只填充中心落进行跨度的像素行：行 1 = 中心在 [44.625, 89.25)
    // 的像素 = 45..88，故清除范围必须是 [45, 89)，不含像素 44（属行 0）
    // 与 89（属行 2）。
    assert_eq!(
        Renderer::band_clear_pixel_range(1, 2, cell_height, 2400),
        (45, 89)
    );
    // 行 3..5：中心在 [133.875, 223.125) 的像素 = 134..222。
    assert_eq!(
        Renderer::band_clear_pixel_range(3, 5, cell_height, 2400),
        (134, 223)
    );
    // 连续多带与单带覆盖同一像素集合（分带不得改变覆盖）。
    for row in 1..5 {
        let (single_lo, single_hi) =
            Renderer::band_clear_pixel_range(row, row + 1, cell_height, 2400);
        let (band_lo, band_hi) = Renderer::band_clear_pixel_range(1, 5, cell_height, 2400);
        if row == 1 {
            assert_eq!((single_lo, single_hi), (band_lo, band_lo + 44));
        }
        assert!(single_lo >= band_lo && single_hi <= band_hi);
    }
    // 整屏脏带仍覆盖到最后一行的最后一个像素，且不越出帧高。
    assert_eq!(
        Renderer::band_clear_pixel_range(0, 24, cell_height, 2400),
        (0, 1071)
    );
    assert_eq!(
        Renderer::band_clear_pixel_range(0, 24, cell_height, 1070),
        (0, 1070),
        "帧高上限仍然生效"
    );
}

#[test]
fn partial_happy_path() {
    assert!(partial((true, false, 1, false)));
}

#[test]
fn partial_requires_accumulator() {
    assert!(!partial((false, false, 1, false)));
}

#[test]
fn partial_requires_invalidated_false() {
    assert!(!partial((true, true, 1, false)));
}

#[test]
fn partial_requires_bands() {
    assert!(!partial((true, false, 0, false)));
}

/// 脏带与 kitty 图像相交判据（表驱动）：图像像素被脏带擦掉时必须重画图像。
#[test]
fn kitty_overlay_is_redrawn_only_when_its_pixels_are_wiped() {
    // 图像四边形：原点 (0, 0)，尺寸 44x44 像素（占第 0、1 两行，行高 22）。
    let instance = crate::render::KittyGraphicsInstance::new(
        [0.0, 0.0],
        [44.0, 44.0],
        [0.0, 0.0],
        [1.0, 1.0],
        1.0,
    );
    let instances = [instance];
    let band = |start: usize, end: usize| crate::render::cell_builder::DirtyBand {
        start_row: start,
        end_row_exclusive: end,
        instance_start: 0,
        instance_end: 0,
    };
    // 脏带与图像所在行相交 → 必须重画（否则图像被擦掉一半）。
    assert!(Renderer::kgp_touched_by_band(&instances, &band(0, 1), 22.0));
    assert!(Renderer::kgp_touched_by_band(&instances, &band(1, 2), 22.0));
    // 脏带在图像之外 → 不必重画（图像像素原样保留，重复混合会让半透明图越叠越实）。
    assert!(!Renderer::kgp_touched_by_band(
        &instances,
        &band(2, 3),
        22.0
    ));
    // 单元格高度未知时保守重画。
    assert!(Renderer::kgp_touched_by_band(&instances, &band(9, 10), 0.0));
}

#[test]
fn partial_rejected_when_kitty_overlay_changed() {
    // 叠加层本帧发生变化（新增/替换/删除图像）：上一帧的图像像素仍在累加器里，
    // 不整帧重绘就会留下残影。
    assert!(!partial((true, false, 1, true)));
}

#[test]
fn partial_allowed_while_kitty_overlay_is_static() {
    // 图像保持不变时叠加层每帧照画，文本层照旧走脏带：一张静止的图片不该把
    // 终端钉在全量帧的代价上（SwiftShader 实测全量帧 ~500ms → 1-2fps）。
    assert!(partial((true, false, 1, false)));
}
// ── 滚动门控合成判定表：partial 候选与 scroll 门控的合成 ──
// 覆盖生产合成（render_frame_with_plan 经 should_render_partial_frame 求值）：
// 归零稳定基线接受部分渲染；滚动激活（含惯性滚动中、归零复位瞬间、
// 持屏拖动非零保持）一律强制全量，不依赖 GPU。
/// `(accumulator_ready, frame_invalidated, band_count, kgp_overlay_dirty, scroll_active) -> partial`
fn planned_frame(decision: (bool, bool, usize, bool, bool)) -> bool {
    let (accumulator_ready, frame_invalidated, band_count, kgp_overlay_dirty, scroll_active) =
        decision;
    Renderer::should_render_partial_frame(
        accumulator_ready,
        frame_invalidated,
        band_count,
        kgp_overlay_dirty,
        scroll_active,
    )
}

#[test]
fn scroll_gate_composition_accepts_clean_partial() {
    // 归零且稳定：累加器在、未失效、有脏带、无 overlay、无滚动 → 部分。
    assert!(planned_frame((true, false, 1, false, false)));
}

#[test]
fn scroll_gate_composition_forces_full_on_hold_nonzero() {
    // 滚动激活（偏移非零保持），即使累加器/脏带齐全也必须全量。
    assert!(!planned_frame((true, false, 1, false, true)));
}

#[test]
fn scroll_gate_composition_survives_predicate_flips() {
    // 其余四个谓词位各自独立翻转时，scroll 门控始终压过部分判定；
    // 复位瞬间（scroll_active 仍为真）绝不允许脏带残留路径。
    for accumulator_ready in [true, false] {
        for frame_invalidated in [true, false] {
            for band_count in [0usize, 1] {
                for kgp_overlay_dirty in [true, false] {
                    assert!(
                        !planned_frame((
                            accumulator_ready,
                            frame_invalidated,
                            band_count,
                            kgp_overlay_dirty,
                            true
                        )),
                        "scroll_active must always veto partial",
                    );
                }
            }
        }
    }
}

// ── warmup 保留帧的呈现判定 ──
//
// 保留帧是「切后台返回时新 surface 的第一帧」：呈现它，用户看到的还是离开时的
// 画面；不呈现，开孔里先是一块底色（用户口中的「切应用返回闪一下」）。
//
// 判据里「内容已渲染」与「内容还新鲜」必须分开：暂停期写入的输出让累加器变陈旧
// （`frame_invalidated`），但那正是用户离开时看到的那一帧——要呈现的正是它。

/// `(injected, content_valid, swapchain_copy_supported, retained, target) -> 可否呈现保留帧`
fn retained_frame(
    decision: (
        bool,
        bool,
        bool,
        Option<(u32, u32, wgpu::TextureFormat)>,
        (u32, u32, wgpu::TextureFormat),
    ),
) -> bool {
    Renderer::retained_frame_presentable(decision.0, decision.1, decision.2, decision.3, decision.4)
}

#[test]
fn retained_frame_is_presentable_when_it_matches_the_new_swapchain() {
    assert!(retained_frame((
        false,
        true,
        true,
        Some((314, 592, wgpu::TextureFormat::Rgba8Unorm)),
        (314, 592, wgpu::TextureFormat::Rgba8Unorm),
    )));
}

#[test]
fn retained_frame_is_rejected_when_nothing_was_rendered_yet() {
    // 累加器刚建好时内容未定义：呈现它等于呈现未初始化纹理。
    assert!(!retained_frame((
        false,
        false,
        true,
        Some((314, 592, wgpu::TextureFormat::Rgba8Unorm)),
        (314, 592, wgpu::TextureFormat::Rgba8Unorm),
    )));
}

#[test]
fn retained_frame_is_rejected_when_geometry_or_format_differs() {
    // 尺寸或格式对不上，`copy_texture_to_texture` 不合法。
    assert!(!retained_frame((
        false,
        true,
        true,
        Some((314, 592, wgpu::TextureFormat::Rgba8Unorm)),
        (314, 321, wgpu::TextureFormat::Rgba8Unorm),
    )));
    assert!(!retained_frame((
        false,
        true,
        true,
        Some((314, 592, wgpu::TextureFormat::Rgba8Unorm)),
        (314, 592, wgpu::TextureFormat::Bgra8Unorm),
    )));
}

#[test]
fn retained_frame_is_rejected_without_an_accumulator() {
    assert!(!retained_frame((
        false,
        true,
        true,
        None,
        (314, 592, wgpu::TextureFormat::Rgba8Unorm),
    )));
}

#[test]
fn retained_frame_is_rejected_while_surface_loss_is_injected() {
    // 注入模拟的是 BufferQueue 被废弃：此刻呈现缓存帧会把「无缓冲区」稳定态填上。
    assert!(!retained_frame((
        true,
        true,
        true,
        Some((314, 592, wgpu::TextureFormat::Rgba8Unorm)),
        (314, 592, wgpu::TextureFormat::Rgba8Unorm),
    )));
}

#[test]
fn retained_frame_is_rejected_when_swapchain_lacks_copy_dst() {
    // 交换链纹理不支持 COPY_DST 时，`copy_texture_to_texture` 的目的地非法。
    assert!(!retained_frame((
        false,
        true,
        false,
        Some((314, 592, wgpu::TextureFormat::Rgba8Unorm)),
        (314, 592, wgpu::TextureFormat::Rgba8Unorm),
    )));
}

// ── 归还交换链纹理（未呈现即丢弃会让交换链永久少一张图像） ──

/// 归还的纹理必须先清成背景色：呈现未定义内容会让屏幕闪一帧垃圾。
#[test]
fn returned_texture_is_cleared_to_the_background() {
    let Some((_instance, _adapter, device, queue)) = crate::render::tests::create_test_device()
    else {
        panic!("requires GPU adapter but none available");
    };
    let background = wgpu::Color {
        r: 0.25,
        g: 0.5,
        b: 0.75,
        a: 1.0,
    };
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Release Clear Test"),
        size: wgpu::Extent3d {
            width: 2,
            height: 2,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    queue
        .submit(std::iter::once(clear_to_background(
            &device, &texture, background,
        )))
        .expect("queue submission must be accepted");

    let bytes_per_row = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Release Clear Readback"),
        size: u64::from(bytes_per_row) * 2,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("Release Clear Copy"),
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(2),
            },
        },
        wgpu::Extent3d {
            width: 2,
            height: 2,
            depth_or_array_layers: 1,
        },
    );
    let submission_index = queue
        .submit(std::iter::once(encoder.finish()))
        .expect("queue submission must be accepted");

    let slice = buffer.slice(..);
    let (map_sender, map_receiver) = std::sync::mpsc::channel();
    slice.map_async(wgpu::MapMode::Read, move |map_result| {
        let _ = map_sender.send(map_result);
    });
    let lost = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    assert!(
        matches!(
            crate::render::context::poll_device_wait(
                &device,
                &lost,
                &submission_index,
                std::time::Duration::from_secs(2)
            ),
            crate::render::context::PollOutcome::Proceed
        ),
        "device poll must proceed"
    );
    map_receiver
        .try_recv()
        .expect("map callback must have run by the time poll returns")
        .expect("map must succeed");

    let expected = [
        (background.r * 255.0).round() as u8,
        (background.g * 255.0).round() as u8,
        (background.b * 255.0).round() as u8,
        (background.a * 255.0).round() as u8,
    ];
    let data = slice.get_mapped_range().expect("mapped range");
    assert_eq!(&data[0..4], &expected, "first pixel must be the background");
    let second_row = bytes_per_row as usize;
    assert_eq!(
        &data[second_row..second_row + 4],
        &expected,
        "second row must be the background"
    );
    drop(data);
    buffer.unmap();
}

/// 实例缓冲几何增长：小步增长只翻倍、不逐帧精确重建；跳增直接到位。
#[test]
fn instance_buffer_grows_geometrically() {
    assert_eq!(instance_buffer_grown_size(0, 100), 128);
    assert_eq!(instance_buffer_grown_size(1024, 1025), 2048);
    assert_eq!(instance_buffer_grown_size(1024, 100_000), 131_072);
    // 浪费至多一倍：结果恒 < 2×需求（需求非零时）。
    for needed in [1u64, 3, 100, 4097, 1_000_000] {
        let grown = instance_buffer_grown_size(needed / 2, needed);
        assert!(grown >= needed && grown < needed.saturating_mul(2).max(2));
    }
}
