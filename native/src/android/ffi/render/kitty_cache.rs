//! Kitty 图形叠加层的跨帧缓存。
//!
//! 这里的字段此前散在 `RenderState` 里互相约束：放置键变化要重查放置、内容生成
//! 戳变化要重打包图集、图集条目布局变化不能复用旧图集、呈现成功才清脏标记、
//! 单元格几何未同步时整帧推迟。规则分处 `ffi.rs`（键与失效判定）与
//! `render/frame.rs`（应用与清理）两处时，两个调用点必须各自知道八条约束；
//! 收在本模块之后，渲染路径只经过 [`KittyOverlayCache::plan`]（锁外要做什么）
//! 与 [`KittyOverlayCache::apply`]（把结果交回去）。

use crate::render::KittyGraphicsInstance;
use crate::render::context::Renderer;
use crate::render::kitty::{self, AtlasEntry};
use crate::terminal::ghostty_terminal::KittyPlacementFrame;

/// Kitty 放置缓存键：任一项变化都意味着放置几何可能已变，须重查放置。
///
/// 放置随时间、视口、网格与图像存储变化，逐字段比较易漏——放置生成戳曾缺失时
/// TUI 移动图像后仍钉在旧位置。故键取「上游会推进的全部信号」的并集：
/// 会话、图像内容生成戳、放置生成戳、网格行列。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct KittyPlacementKeys {
    pub(crate) session_id: u64,
    /// 图像内容生成戳：只驱动图集重传（像素变了吗）。
    pub(crate) generation: u64,
    /// 放置生成戳：驱动放置重查（图的位置/集合变了吗）。
    pub(crate) placement_generation: u64,
    pub(crate) rows: u32,
    pub(crate) cols: u32,
}

impl KittyPlacementKeys {
    /// 渲染态初值：每个字段都取「不可能与真实值相等」的哨兵。
    ///
    /// 「尚未查询过」必须与任何真实键都不同，否则首帧会被误判成「键未变」，
    /// 从而跳过重查与整帧重绘，残留图像像素会黏在首帧上。
    pub(crate) fn sentinel() -> Self {
        Self {
            session_id: 0,
            generation: u64::MAX,
            placement_generation: u64::MAX,
            rows: u32::MAX,
            cols: u32::MAX,
        }
    }
}

/// 本帧要缓存在渲染状态锁**之外**完成的工作。
///
/// 两件事都不能持渲染状态锁做：同步单元格尺寸要走全局锁序
/// （注册表 → 会话 → 渲染状态），放置查询不能在锁内等 VT 回复（最长 500ms）。
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct KittySyncPlan {
    /// 先把渲染侧单元格像素尺寸同步到终端侧（上游按它换算图像像素尺寸）。
    pub(crate) sync_cell_size: bool,
    /// 重查放置列表。
    pub(crate) refetch_placements: bool,
}

impl KittySyncPlan {
    /// 本帧无需锁外工作（纯文本稳态）。
    ///
    /// 判据用于让调用方在无事可做时**不放锁**：放锁再重取只给旁路线程开一个抢锁
    /// 窗口，UI 线程的滚动回调每帧都要这把锁，渲染线程在窗口里被挤到队尾，
    /// 一帧可空等数十毫秒（真机实测 39ms 慢帧）。
    pub(crate) fn is_noop(self) -> bool {
        !self.sync_cell_size && !self.refetch_placements
    }
}

/// 把锁外取回的结果交回缓存所需的输入。
pub(crate) struct KittyFrameInput {
    /// 本帧的放置键。
    pub(crate) keys: KittyPlacementKeys,
    /// 本帧的单元格像素尺寸（字体度量 × 光栅缩放）。
    pub(crate) cell_width: f32,
    pub(crate) cell_height: f32,
    /// 锁外重查的放置；`plan.refetch_placements` 为假时为空。
    pub(crate) fetched_placements: Vec<KittyPlacementFrame>,
    /// 单元格像素尺寸是否已同步到终端侧。假表示会话已销毁或会话锁被占住，
    /// 本帧整体推迟：终端侧仍按旧几何换算图像尺寸，此刻按新几何重建实例，
    /// 图像的尺寸与落点会与终端算出的放置对不上。
    pub(crate) cell_size_synced: bool,
}

/// Kitty 叠加层的跨帧缓存：放置帧、实例、图集布局与失效协议。
pub(crate) struct KittyOverlayCache {
    keys: KittyPlacementKeys,
    cell_width: f32,
    cell_height: f32,
    /// 缓存的放置帧（会话查询的产物，锁外取得）。
    frames: Vec<KittyPlacementFrame>,
    /// 由放置帧与图集布局算出的实例（每帧交给渲染器）。
    instances: Vec<KittyGraphicsInstance>,
    /// 已上传图集的逐条目布局（与 `frames` 等长）。
    ///
    /// 复用图集时必须逐条目比对：只比总尺寸不够——删掉一个放置再补一个同宽的，
    /// 总宽不变而后继条目整体移位，旧 UV 会采样到别人的像素。
    atlas_entries: Vec<Option<AtlasEntry>>,
    /// 已上传图集对应的图像内容生成戳。
    uploaded_generation: u64,
    /// 自上次**成功呈现**以来叠加层是否发生过变化（新增/替换/删除图像）。
    ///
    /// 变化的那一帧必须全量重绘：旧图像的像素仍留在累加器里，不清就会留下残影。
    /// 图像保持不变时叠加层每帧照画，不需要全量——否则一张静止的图片会把终端钉在
    /// 全量帧的代价上（SwiftShader 实测全量帧 ~500ms，终端掉到 1-2fps）。
    /// 呈现失败时不清标记，下一帧仍按「有变化」处理，避免残影被永久留下。
    overlay_dirty: bool,
}

impl Default for KittyOverlayCache {
    fn default() -> Self {
        Self::new()
    }
}

impl KittyOverlayCache {
    pub(crate) fn new() -> Self {
        Self {
            keys: KittyPlacementKeys::sentinel(),
            cell_width: 0.0,
            cell_height: 0.0,
            frames: Vec::new(),
            instances: Vec::new(),
            atlas_entries: Vec::new(),
            // 哨兵：首次纯文本帧照旧走一次「清空图集」，与抽取前的行为一致。
            uploaded_generation: u64::MAX,
            overlay_dirty: false,
        }
    }

    /// 本帧的叠加层实例（绘制输入）。
    pub(crate) fn instances(&self) -> &[KittyGraphicsInstance] {
        &self.instances
    }

    /// 自上次成功呈现以来叠加层是否变化。
    pub(crate) fn overlay_dirty(&self) -> bool {
        self.overlay_dirty
    }

    /// 呈现成功：清掉脏标记。失败路径不得调用，否则残影会被永久留下。
    pub(crate) fn mark_presented(&mut self) {
        self.overlay_dirty = false;
    }

    /// 本帧要做的锁外工作；纯文本稳态下为空。
    pub(crate) fn plan(&self, keys: KittyPlacementKeys, cell: (f32, f32)) -> KittySyncPlan {
        let invalidation = self.invalidation(keys, cell);
        KittySyncPlan {
            sync_cell_size: invalidation.sync_cell_size,
            refetch_placements: invalidation.refetch_placements,
        }
    }

    /// 应用本帧结果：必要时重查放置、重打包图集或按新几何重建实例。
    ///
    /// `input.cell_size_synced` 为假时整体推迟（含缓存键），下一帧据此重试。
    pub(crate) fn apply(&mut self, input: KittyFrameInput, renderer: &mut Renderer) {
        let KittyFrameInput {
            keys,
            cell_width,
            cell_height,
            fetched_placements,
            cell_size_synced,
        } = input;
        let invalidation = self.invalidation(keys, (cell_width, cell_height));
        if !cell_size_synced {
            self.defer(keys.session_id != self.keys.session_id);
            return;
        }
        // 状态未变的帧不重绘：叠加层每帧照画，文本层照旧走脏带。
        if !invalidation.overlay_dirty {
            return;
        }
        self.overlay_dirty = true;
        self.keys = keys;
        self.cell_width = cell_width;
        self.cell_height = cell_height;
        if keys.generation == 0 {
            self.clear(renderer);
            return;
        }
        // 锁外已取回放置帧，此处仅应用，不再持渲染状态锁查询会话。
        if invalidation.refetch_placements {
            self.frames = fetched_placements;
        }
        if invalidation.repack_atlas {
            self.repack(renderer, keys.generation);
        } else {
            self.rebuild_reusing_atlas(renderer, keys.generation);
        }
    }

    /// 空闲路径：字体/缩放变化不经过 VT（无 New 帧），缓存实例会按旧单元格尺寸
    /// 错位。纯本地经布局重建（无 RPC，图集未变不重传）。
    ///
    /// 刻意**不**推进 `cell_width/height`：上游按下单时的单元格像素算
    /// `pixel_width/height`，本地重建只换了几何、没有重查放置，缓存的显示尺寸仍是
    /// 旧口径。推进键会让下一新帧的「几何已变」恒假，于是既不
    /// `set_cell_pixel_size` 也不重查放置，图像就此停在旧尺寸上。留在旧键上，
    /// 下一次有输出的帧会走完整的同步 + 重查（各一次），本帧则先按新几何近似呈现。
    pub(crate) fn reflow(&mut self, cell: (f32, f32), renderer: &mut Renderer) {
        if self.frames.is_empty() || !self.cell_changed(cell) {
            return;
        }
        let Some((atlas_width, atlas_height, entries)) =
            kitty::layout_entries(&self.frames, renderer.max_texture_side())
        else {
            return;
        };
        if !kitty::atlas_layout_reusable(
            (renderer.kgp_atlas_width, renderer.kgp_atlas_height),
            &self.atlas_entries,
            (atlas_width, atlas_height),
            &entries,
        ) {
            return;
        }
        self.instances = kitty::build_kitty_instances(
            &self.frames,
            atlas_width,
            atlas_height,
            &entries,
            cell.0,
            cell.1,
        );
    }

    fn invalidation(&self, keys: KittyPlacementKeys, cell: (f32, f32)) -> KittyCacheInvalidation {
        kitty_cache_invalidation(keys, self.keys, self.cell_changed(cell))
    }

    fn cell_changed(&self, cell: (f32, f32)) -> bool {
        (cell.0 - self.cell_width).abs() > f32::EPSILON
            || (cell.1 - self.cell_height).abs() > f32::EPSILON
    }

    /// 换会话时清掉上一会话的缓存并整帧重绘，但**不推进键**：下一帧据此重试。
    fn defer(&mut self, session_changed: bool) {
        if session_changed {
            self.overlay_dirty = true;
            self.frames.clear();
            self.instances.clear();
            self.atlas_entries.clear();
        }
    }

    /// 纯文本会话：撤下叠加层与图集，清掉累加器里的残留像素由脏标记负责。
    fn clear(&mut self, renderer: &mut Renderer) {
        self.frames.clear();
        self.instances.clear();
        self.atlas_entries.clear();
        if self.uploaded_generation != 0 {
            renderer.set_kgp_atlas(&[], 0, 0);
            self.uploaded_generation = 0;
        }
    }

    /// 整包重传图集：打包成功则替换图集与实例，失败则两者清空。
    fn repack(&mut self, renderer: &mut Renderer, uploaded_generation: u64) {
        let max_side = renderer.max_texture_side();
        self.instances = if let Some((atlas, atlas_width, atlas_height, entries, instances)) =
            kitty::pack_and_build(&self.frames, self.cell_width, self.cell_height, max_side)
        {
            // 图集被拒（超设备上限、长度不符、尺寸溢出）时纹理为空，而留着按旧图集
            // 算好的实例会让 `kgp_present` 恒真：绑定组恒 `None`，图像永不出现，
            // 部分帧增量渲染却被永久关掉，且每帧都因尺寸漂移重打包一次。
            if renderer.set_kgp_atlas(&atlas, atlas_width, atlas_height) {
                self.atlas_entries = entries;
                instances
            } else {
                self.atlas_entries.clear();
                Vec::new()
            }
        } else {
            renderer.set_kgp_atlas(&[], 0, 0);
            self.atlas_entries.clear();
            Vec::new()
        };
        self.uploaded_generation = uploaded_generation;
    }

    /// 图集内容未变时只重建实例：判据是尺寸与逐条目布局都未变。
    fn rebuild_reusing_atlas(&mut self, renderer: &mut Renderer, generation: u64) {
        let Some((atlas_width, atlas_height, entries)) =
            kitty::layout_entries(&self.frames, renderer.max_texture_side())
        else {
            self.instances.clear();
            return;
        };
        let reusable = kitty::atlas_layout_reusable(
            (renderer.kgp_atlas_width, renderer.kgp_atlas_height),
            &self.atlas_entries,
            (atlas_width, atlas_height),
            &entries,
        );
        if reusable {
            self.instances = kitty::build_kitty_instances(
                &self.frames,
                atlas_width,
                atlas_height,
                &entries,
                self.cell_width,
                self.cell_height,
            );
        } else {
            self.repack(renderer, generation);
        }
    }
}

/// Kitty 缓存失效判定：把「哪些变化要做什么」集中到一处，避免散落的条件比较
/// 随字段增删而漏判。
#[derive(Debug, PartialEq, Eq)]
struct KittyCacheInvalidation {
    /// 须把单元格像素尺寸同步到终端侧：上游按该尺寸重算图像像素尺寸。
    sync_cell_size: bool,
    /// 须重查放置（渲染状态锁外查询会话）。
    refetch_placements: bool,
    /// 须整帧重绘：上一帧留在累加器里的图像像素已失效。
    overlay_dirty: bool,
    /// 须重打包图集（图像增删或换会话）。
    repack_atlas: bool,
}

/// 依据放置键与单元格几何变化判定 Kitty 缓存如何失效。
///
/// 纯文本会话（生成戳 0）没有图像路径：只按需清掉残留图像并整帧重绘。
///
/// 有图像时，放置生成戳一变就重查：它是上游写明的契约（「值变了就读一次
/// 列表」），覆盖放置被增删、移动、随滚动或重排的全部情形。ED2 撤下放置
/// 同样推进它，故首次清屏即撤下图像，不必等第二次。
fn kitty_cache_invalidation(
    current: KittyPlacementKeys,
    previous: KittyPlacementKeys,
    cell_geometry_changed: bool,
) -> KittyCacheInvalidation {
    let session_changed = current.session_id != previous.session_id;
    let generation_changed = current.generation != previous.generation;
    // 与视口无关的放置键：任一变化都必须重查。
    let content_changed = session_changed
        || generation_changed
        || current.placement_generation != previous.placement_generation
        || current.rows != previous.rows
        || current.cols != previous.cols;
    if current.generation == 0 {
        return KittyCacheInvalidation {
            sync_cell_size: false,
            refetch_placements: false,
            // 撤下图像（或换会话）时累加器里仍有旧像素，必须整帧重绘清掉；
            // 纯文本会话的滚动不涉及叠加层，不必为此丢掉脏带渲染。
            overlay_dirty: session_changed || cell_geometry_changed || previous.generation != 0,
            repack_atlas: false,
        };
    }
    if content_changed || cell_geometry_changed {
        return KittyCacheInvalidation {
            // 换会话时新会话终端侧的图像几何可能不同，即便网格尺寸未变也要同步。
            //
            // 「空图集 → 首张图像」这一跳同样要同步：会话此前一直是纯文本，
            // 终端侧从未收到**渲染侧**的单元格几何——宿主推去的是按 surface
            // 像素整除的近似值（光栅缩放时每列差 1px），终端据此算出的图像
            // 像素尺寸与渲染侧对不上（80 列宽的图像即差 80px，压到相邻单元格
            // 上）。生成戳是「图像存储是否为空」的唯一判据（上游：0 即存储为
            // 空，且撤销后不复用 0），故它为 0 即本会话还从未有过图像，
            // 终端侧也就从未拿到过渲染侧的几何。
            sync_cell_size: cell_geometry_changed || session_changed || previous.generation == 0,
            refetch_placements: true,
            overlay_dirty: true,
            repack_atlas: generation_changed || session_changed,
        };
    }
    KittyCacheInvalidation {
        sync_cell_size: false,
        refetch_placements: false,
        overlay_dirty: false,
        repack_atlas: false,
    }
}

#[cfg(test)]
mod tests;
