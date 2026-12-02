# tawc 研究留档

## 来源与口径

- 上游：<https://github.com/wmww/tawc>，审查时 HEAD 为 `c031f3d2092826aae9e15c62e41e51706386f7ed`（2026-11-28）。
- 许可：非 `deps/` 代码 MIT，整体 GPLv3（`deps/termux-app` 的 extra-keys 组件为 GPLv3-only）。
- 统计口径：对浅克隆树逐文件核对 `README.md`、`AGENTS.md`、`notes/`、`compositor/src/`、`app/src/main/java/`、`compositor/Cargo.toml`、`app/build.gradle.kts`；结论以该 commit 的源码为准，上游前进后需重核。
- 本仓定位：仅作参照留档。tawc 是「无 root 跑桌面 Linux 程序」的 Wayland 合成器，与本仓「本地 PTY + GPU 终端」目标不同，不引入其代码、依赖或 UI 栈。

## 定位

tawc（Tess's Android Wayland Compositor）在 Android 上无 root 运行 CLI 与图形 Linux 程序：下载并解包一个发行版 rootfs（Arch Linux ARM、Debian sid），用 `tawcroot`（单进程 chroot 模拟，PRoot 的更快替代）进入；图形程序经 Smithay 合成器上屏，`libhybris` 让 glibc 程序加载 Android 原生 GPU 驱动，`AHardwareBuffer` 做零拷贝缓冲共享，XWayland 提供 X11 支持。终端 UI 直接 vendored Termux 的 `terminal-emulator` 与 `terminal-view`（Java Canvas），不依赖 Termux 本体。

## 关键实现与文件锚点

- `compositor/src/`：Rust 合成器（crate `compositor`，edition 2021，`crate-type = ["cdylib"]`）。
  - `lib.rs`：JNI 入口 + `run_compositor()`，导出 `nativeStartCompositor` / `nativeStopCompositor` / `nativeStartActivation` 等。
  - `event_loop.rs`：calloop 事件循环，来源含 Wayland display fd、监听 socket、触摸/文本输入通道、vsync tick、250ms  housekeeping；`after_dispatch` 在每次 dispatch 后做事件驱动 housekeeping 并按需 arm vsync。
  - `vsync.rs`：进程生命周期的 `tawc-vsync` 线程（`ALooper` + `AChoreographer`），每次 arm 一个 `AChoreographer_postFrameCallback64`，回调把 vsync 时间戳经 calloop 通道送回。
  - `host.rs`：每 Activity 的 `OutputHost`（`ANativeWindow` + `EGLSurface` + foreground 标记）与 `SurfaceEvent`。
  - `input.rs` / `pointer_emulation.rs` / `cursor.rs`：触摸与指针事件、`wl_touch` / `wl_pointer` 投递、指针仿真模式、光标形状映射。
  - `keymap.rs`：Android `KeyEvent.KEYCODE_*` → Linux evdev keycode（如 `KEYCODE_DEL → KEY_BACKSPACE`、`KEYCODE_ENTER → KEY_ENTER`）。
  - `text_input.rs`：`zwp_text_input_v3` 服务端，桥接 Android `InputConnection`；`wayland_content_to_android_input_type` 做 content type → `EditorInfo` 翻译。
  - `clipboard.rs`：Android 剪贴板与 Wayland/X11 selection 的桥；`SelectionUserData` 携带 serial，`allow_data_control_read` 按调用方 tty 门禁。
  - `render.rs`：EGL/GLES 合成、AHB 导入、`SHM` 缓冲的品红染色（`SurfaceKind::Shm`）、`BACKGROUND_COLOR` 清屏。
  - `wlegl.rs` / `gl_import.rs` / `egl_android.rs` / `protocol.rs` / `native/wlegl_import.c`：`android_wlegl` 协议与 AHB 纹理导入。
  - `activation.rs`：socket 激活，`share/wayland-0` 每进程绑定一次，`poll()` 监听而不 accept。
  - `launcher.rs` / `icon_cache.rs`：扫描 rootfs 的 XDG `applications/` 与 `.desktop`，解析图标主题。
  - `desktop.rs` / `placement.rs` / `compositor.rs`：Smithay `Space<Window>` 投影、每窗口变换、前台 host 选择。
  - `xwayland.rs` / `gfxstream_present.rs` / `remote_jni.rs`：XWayland、gfxstream 后端、远程访问。
- Kotlin 侧 `app/src/main/java/me/phie/tawc/`：
  - `MainActivity.kt` / `DistroHome.kt`：主屏与发行版主页。
  - `compositor/`：`CompositorActivity`（每 Wayland 窗口一个 Activity）、`CompositorService`（持有 Rust 合成器线程）、`NativeBridge`（JNI 面）、`TawcInputConnection`（IME 入口）、`ClipboardBridge`、`MouseWatcher`、`WindowRegistry`、`ImeOutput`。
  - `session/`：`SessionHolds` + `SessionService`，`Reason` 含 `Terminal` / `Command` / `Compositor` / `Remote` / `Stray`。
  - `install/`：`InstallationMethod`（`tawcroot` / `proot` / `chroot`）、`Installer`、`LibhybrisInstallProvider`、`ChrootMounter` 等。
  - `terminal/TerminalPane`：vendored Termux `TerminalView` 的宿主，标签页与 `TerminalSessions` 注册表。
- 终端模块：`:terminal-emulator` 与 `:terminal-view` 以 Gradle included project 引入 vendored `deps/termux-app`（Apache-2.0），`:termux-extrakeys` shim 单独编译 `termux-shared` 的 extra-keys 类（GPLv3）。
- 构建：`compositor/Cargo.toml`（`smithay 0.7` 走 `[patch.crates-io]` 指向 `deps/smithay` 分支 `tawc-patches`，`jni 0.21`、`ndk 0.9`）；`app/build.gradle.kts`（`compileSdk 36`、`minSdk 29`、`targetSdk 36`、`versionName` 为单计数器）；`deps/deps.list` 为固定 git 依赖的唯一真源，`dep_ensure` 校验 HEAD。

## 已核实局限

- 无真正的 Linux 沙箱：单进程设计的 `tawcroot` 可被逃逸，隔离仅依赖 Android 自身机制。
- 无桌面 GL：只支持手机提供的 GLES 与 Vulkan；`gl4es` 已评估并否决（GL 2.1 上限、X11/GLX 限定、单全局上下文）。
- 官方构建仅 arm64：`libhybris` 技巧依赖 arm；x86 可构建但非官方。
- 要求 Android 10+；Android 12+ 的 phantom process killer 全局约 32 进程上限会杀掉 guest，应用内无法提升。
- 终端不是 GPU 渲染：终端页是 vendored Termux 的 Java Canvas 组件，合成器只服务图形程序。
- 剪贴板无发行版隔离：剪贴板、Wayland socket、X display 在所有 install 间共享。
- 指针能力未完成：`zwp_relative_pointer_v1` / `zwp_pointer_constraints_v1`、指针发起的 `wl_data_device` 拖放、`pointer_gestures`、`zwp_tablet_v2`、Xwayland move/resize grabs 均不在范围。
- GTK4 4.18.x 在 libhybris/Adreno 上提交 AHB 时窗口空白（`GSK_RENDERER=cairo` 回退可显示），需 GTK4 ≥ 4.22。
- SHM 缓冲的品红染色是刻意的调试辅助，用于暴露软件回退路径，不是最终视觉。
- IME 批量编辑（`beginBatchEdit` / `endBatchEdit`）未实现，每个操作各自 `done`；光标在组合区外时的 `setComposingRegion` 替换只发删除不落地。
- gfxstream 后端未 production-ready：Vulkan 原生 WSI 在物理机走 AHB，GL/GLES 经 Zink 与真机 AVD 验证仍开放。

## 与本仓对照

- 定位互补而非同类：tawc 解决「无 root 跑桌面 Linux」，终端只是其内嵌的 Termux Java 组件；本仓是本地 PTY + `libghostty-vt` + `wgpu` 的 GPU 终端。tawc 的合成器、XWayland、`tawcroot`、rootfs 安装、`libhybris`、远程访问均超出本仓规范（`PROHIBITED.md` 明禁内嵌 proot / 发行版、桌面环境 / X11），不移植。
- 终端核心：tawc 复用 vendored Termux `terminal-emulator`（Java，Canvas 逐格绘制）；本仓以 `libghostty-vt` 为单一来源，`wgpu` 直绘，不重复实现 Ghostty 已有功能。tawc 的「终端不 GPU 加速」与本仓「GPU Vulkan 无 CPU 回退」是两条相反的取舍。
- 渲染与帧时钟：tawc 合成器用 EGL/GLES + AHB（`android_wlegl`）+ SHM 回退，按 `AChoreographer` vsync 按需出帧；本仓 `wgpu` 直绘，渲染线程经 `waitForOutput` 条件变量等待。两者都属事件驱动、空闲不空转，可对照本仓 `render-loop-scroll-cadence` 的按需帧实现。tawc 的 SHM 品红染色是回退可视化，本仓无回退路径故不适用。
- 输入：tawc 把 `SOURCE_TOUCHSCREEN` / `SOURCE_STYLUS` 走 `wl_touch`、`SOURCE_MOUSE` 走 `wl_pointer`，硬件键经 `keymap.rs` 转 evdev，IME 经 `text_input.rs` 桥 `zwp_text_input_v3`；本仓输入统一交 `libghostty-vt` 的 `key::Encoder` / `mouse::Encoder`，模式经 `set_options_from_terminal` 从活体终端同步。tawc 的 source split（避免一次点击同时产生 touch 与 pointer）可对照本仓触摸与滚轮的分流。
- 剪贴板：tawc 的 Android→Wayland 方向只公告 `ClipDescription`、在客户端真正粘贴时才 `getPrimaryClip()`，以规避 Android 12+ 的逐次读取 toast；Wayland→Android 方向即时镜像，并用 offer serial 与调用方 tty 两道门禁。本仓走 OSC 52（上游 `on_clipboard_write` 回调 + `output_processor` 的读请求扫描）。tawc 的「公告 + 按需取」对本仓宿主侧读取剪贴板有参考价值：避免每次读都触发系统 toast。
- 会话与进程：tawc 的 rootfs session invariant 要求每条入口都在独立 session / process group（`setsid`），`tawcroot` guest 是应用进程的普通子进程，前台服务按 `SessionHolds` 的 `Reason` 存活；本仓 PTY 子进程同样 `setsid`，会话表在 Rust 侧，前台服务见 `terminal-foreground-service`。tawc 的 phantom process killer 约束（Android 12+ 全局约 32）对本仓多会话同样成立，可作多会话压力用例的来源。
- 生命周期：tawc 合成器 socket 激活、空闲自停、native state 领先（`nativeStartCompositor` 返回是否新起线程）；本仓 Activity 重建复用会话、后台暂停渲染、回前台恢复。两者都把「无客户端时不空转」作为硬约束。
- 测试：tawc 的集成测试只经 Android 公开入口（broker `ic-*` / `hardware-key` / `wayland-debug-app` 的 `TAWC_DEBUG:` 事件），不触碰 `NativeBridge.native*` 私有；按 backend pin 分模块。本仓测试进入 `cargo test` / `testDebugUnitTest` / `connectedDebugAndroidTest`，不跳过、不隐藏错误。tawc 的「测试只走系统入口」与本仓「不检查环境、不跳过」同源。
- 构建：两者都是 Gradle + Rust。tawc 用 Gradle `buildRustLibrary<Abi>` + `ndk-build`（Termux JNI），`deps/deps.list` 固定并校验 HEAD；本仓用 `cargo ndk`，工具链由 `flake.nix` 固定。tawc 的依赖固定与漂移校验可对照本仓的确定性环境要求。
