package terminal.emulator.ui

import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.annotation.StringRes
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.Download
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.collectLatest
import terminal.emulator.R
import terminal.emulator.TerminalViewModel
import terminal.emulator.bridge.FontInfo
import terminal.emulator.installer.BootstrapProgress
import terminal.emulator.runtime.LogLevel
import terminal.emulator.settings.SettingsRepository.SettingsState
import terminal.emulator.settings.TermuxConfiguration

/** 设置总览里的分类页。 */
private enum class SettingsPage(@StringRes val titleRes: Int, val rowTag: String, val icon: ImageVector) {
    APPEARANCE(R.string.appearance, "SettingsRow_Appearance", Icons.Default.Palette),
    THEME(R.string.theme_settings, "SettingsRow_Theme", Icons.Default.DarkMode),
    TERMINAL(R.string.terminal, "SettingsRow_Terminal", Icons.Default.Terminal),
    BOOTSTRAP(R.string.bootstrap, "SettingsRow_Bootstrap", Icons.Default.Download),
}

@Composable
fun SettingsScreen(onBack: () -> Unit, modifier: Modifier = Modifier, viewModel: TerminalViewModel = hiltViewModel()) {
    val isExpanded = rememberIsExpandedScreen()
    // detail 为 null：紧凑屏显示设置总览；宽屏显示默认详情（外观）而不改写选择状态。
    var detail by rememberSaveable { mutableStateOf<SettingsPage?>(null) }
    val activePage = detail ?: SettingsPage.APPEARANCE
    val backgroundColor = MaterialTheme.colorScheme.surface

    // 单一订阅：SettingsRepository 只暴露一条设置 flow，在列表外订阅一次向下传递，
    // 避免每个 item 各自 collect 造成多条并行管线。
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val availableFonts by viewModel.availableFonts.collectAsStateWithLifecycle()
    val defaultFontName by viewModel.defaultFontName.collectAsStateWithLifecycle()
    val fontInfo by viewModel.fontInfo.collectAsStateWithLifecycle()
    val bootstrapRunning by viewModel.bootstrapRunning.collectAsStateWithLifecycle()
    val bootstrapResult by viewModel.bootstrapResult.collectAsStateWithLifecycle()
    val bootstrapProgress: BootstrapProgress? by viewModel.bootstrapProgress.collectAsStateWithLifecycle()
    val termuxConfiguration by viewModel.termuxConfiguration.collectAsStateWithLifecycle()
    // 应用内瞬时提示：订阅 ViewModel 持有的通道并以 Snackbar 呈现。
    // 设置页只在覆盖层打开时在场，故与终端页不会同时呈现同一条消息。
    val snackbarHostState = remember { SnackbarHostState() }
    LaunchedEffect(Unit) {
        viewModel.transientMessages.flow.collectLatest { text ->
            // 新提示到达即撤下当前那条：连切字体时不会排出一列旧反馈。
            snackbarHostState.currentSnackbarData?.dismiss()
            snackbarHostState.showSnackbar(text)
        }
    }

    val navigateUp: () -> Unit = {
        if (!isExpanded && detail != null) {
            detail = null
        } else {
            onBack()
        }
    }
    BackHandler(enabled = true) { navigateUp() }
    // 系统栏图标明暗按**设置页自己的底色**判定：设置页是浅色面，若沿用终端页
    // （深底）的判定，状态栏时钟会是浅色压浅底，几乎看不清。
    SystemBarsFollowBackground(LocalView.current, backgroundColor)
    Surface(
        modifier =
        modifier
            .fillMaxSize()
            .testTag("SettingsScreen")
            // 消费设置背景上的点击，使其不穿透到下层的 TerminalScreen。
            // 必须用 pointerInput 而非 clickable：clickable 会强制
            // mergeDescendants 语义，从合并树中吞掉所有后代的 testTag，
            // 使整个界面对 Compose UI 测试与 TalkBack 不可读。
            .pointerInput(Unit) { detectTapGestures(onTap = {}) },
        color = backgroundColor,
    ) {
        Box(modifier = Modifier.fillMaxSize()) {
            val page = detail
            // 详情内容按页分派一次，紧凑屏与宽屏右栏共用；ViewModel 只在本函数内使用，
            // 各页只接收状态与回调，不转发 ViewModel。
            val detailContent: @Composable (SettingsPage) -> Unit = { selected ->
                when (selected) {
                    SettingsPage.APPEARANCE ->
                        AppearanceSettingsPage(
                            settings = settings,
                            spToPxScale = viewModel.runtime.spToPxScale,
                            screenWidthDp = viewModel.runtime.screenWidthDp,
                            availableFonts = availableFonts,
                            defaultFontName = defaultFontName,
                            fontInfo = fontInfo,
                            onFontSizePreview = { viewModel.setFontSizeInPlacePreview(it) },
                            onFontSizeCommitted = { viewModel.setFontSize(it) },
                            onFontFamilySelected = { viewModel.setFontFamily(it) },
                            onFontsVisible = { viewModel.refreshFontList() },
                        )

                    SettingsPage.THEME ->
                        ThemeSettingsPage(
                            settings = settings,
                            onAppThemeModeSelected = { viewModel.setAppThemeMode(it) },
                            onThemeModeSelected = { viewModel.setThemeMode(it) },
                            onDayThemeSelected = { viewModel.setDayThemeName(it) },
                            onNightThemeSelected = { viewModel.setNightThemeName(it) },
                            onFixedThemeSelected = { viewModel.setThemeName(it) },
                        )

                    SettingsPage.TERMINAL ->
                        TerminalSettingsPage(
                            settings = settings,
                            termuxConfiguration = termuxConfiguration,
                            onShellEntrySaved = { name, command -> viewModel.saveShellEntry(name, command) },
                            onShellEntryRemoved = { viewModel.removeShellEntry(it) },
                            onShellEntryActivated = { viewModel.activateShellEntry(it) },
                            onOsc133SemanticPromptChange = { viewModel.setOsc133SemanticPrompt(it) },
                            onOsc133PreviousButtonChange = { viewModel.setOsc133PreviousButton(it) },
                            onOsc133NextButtonChange = { viewModel.setOsc133NextButton(it) },
                            onOsc133BackToBottomButtonChange = { viewModel.setOsc133BackToBottomButton(it) },
                            onKittyRemoteControlChange = { viewModel.setKittyRemoteControl(it) },
                        )

                    SettingsPage.BOOTSTRAP ->
                        BootstrapSettingsPage(
                            settings = settings,
                            bootstrapRunning = bootstrapRunning,
                            bootstrapResult = bootstrapResult,
                            bootstrapProgress = bootstrapProgress,
                            onUrlChanged = { viewModel.setBootstrapUrl(it) },
                            onRunBootstrap = { viewModel.runBootstrap() },
                            onInstallOffline = { viewModel.installOffline(it) },
                        )
                }
            }
            Column(
                modifier =
                Modifier
                    .fillMaxSize()
                    .statusBarsPadding()
                    .navigationBarsPadding(),
            ) {
                if (isExpanded) {
                    Row(modifier = Modifier.fillMaxSize()) {
                        Column(modifier = Modifier.width(340.dp).fillMaxHeight()) {
                            SettingsTopBar(title = stringResource(R.string.settings), onNavigateUp = onBack)
                            SettingsOverviewList(
                                selectedPage = activePage,
                                onPageSelected = { detail = it },
                                logLevel = settings.logLevel,
                                onLogLevelSelected = { viewModel.setLogLevel(it) },
                                onClearAppData = { viewModel.clearAppData() },
                                listTag = "SettingsNavList",
                            )
                        }
                        VerticalDivider()
                        Column(modifier = Modifier.weight(1f).fillMaxHeight()) {
                            SettingsTopBar(title = stringResource(activePage.titleRes), onNavigateUp = null)
                            detailContent(activePage)
                        }
                    }
                } else if (page != null) {
                    SettingsTopBar(title = stringResource(page.titleRes), onNavigateUp = navigateUp)
                    detailContent(page)
                } else {
                    SettingsTopBar(title = stringResource(R.string.settings), onNavigateUp = onBack)
                    SettingsOverviewList(
                        selectedPage = null,
                        onPageSelected = { detail = it },
                        logLevel = settings.logLevel,
                        onLogLevelSelected = { viewModel.setLogLevel(it) },
                        onClearAppData = { viewModel.clearAppData() },
                        listTag = "SettingsLazyColumn",
                    )
                }
            }
            // 应用内瞬时提示：贴在内容底部，避开系统导航条。
            SnackbarHost(
                hostState = snackbarHostState,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    .navigationBarsPadding(),
            )
        }
    }
}

@Composable
private fun SettingsTopBar(title: String, onNavigateUp: (() -> Unit)?) {
    Row(
        modifier = Modifier.fillMaxWidth().height(56.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (onNavigateUp != null) {
            IconButton(onClick = onNavigateUp, modifier = Modifier.testTag("SettingsBackButton")) {
                Icon(
                    Icons.AutoMirrored.Filled.ArrowBack,
                    contentDescription = stringResource(R.string.back),
                )
            }
            Spacer(modifier = Modifier.width(4.dp))
        } else {
            Spacer(modifier = Modifier.width(16.dp))
        }
        Text(
            text = title,
            style = MaterialTheme.typography.titleLarge,
            color = MaterialTheme.colorScheme.onSurface,
        )
    }
}

@Composable
private fun SettingsOverviewList(
    selectedPage: SettingsPage?,
    onPageSelected: (SettingsPage) -> Unit,
    logLevel: Int,
    onLogLevelSelected: (LogLevel) -> Unit,
    onClearAppData: () -> Unit,
    listTag: String,
) {
    LazyColumn(
        modifier = Modifier.fillMaxSize().testTag(listTag),
        contentPadding = PaddingValues(bottom = 32.dp),
    ) {
        SettingsPage.entries.forEach { page ->
            item(key = page.name) {
                SettingsNavigationRow(
                    title = stringResource(page.titleRes),
                    onClick = { onPageSelected(page) },
                    leadingIcon = page.icon,
                    selected = if (selectedPage == null) null else selectedPage == page,
                    modifier = Modifier.testTag(page.rowTag),
                )
            }
        }
        item {
            HorizontalDivider(modifier = Modifier.padding(vertical = 8.dp))
        }
        item {
            SettingsSectionHeader(stringResource(R.string.system))
        }
        item {
            LogLevelSection(logLevel = logLevel, onLogLevelSelected = onLogLevelSelected)
        }
        item {
            ClearAppDataSectionItem(onClearAppData = onClearAppData)
        }
    }
}

/** 分类详情页共用的列表骨架。 */
@Composable
private fun SettingsPageList(content: LazyListScope.() -> Unit) {
    LazyColumn(
        modifier = Modifier.fillMaxSize().testTag("SettingsLazyColumn"),
        contentPadding = PaddingValues(top = 4.dp, bottom = 32.dp),
    ) {
        content()
    }
}

@Composable
private fun AppearanceSettingsPage(
    settings: SettingsState,
    spToPxScale: Float,
    screenWidthDp: Float,
    availableFonts: List<String>,
    defaultFontName: String,
    fontInfo: FontInfo?,
    onFontSizePreview: (Float) -> Unit,
    onFontSizeCommitted: (Float) -> Unit,
    onFontFamilySelected: (String) -> Unit,
    onFontsVisible: () -> Unit,
) {
    SettingsPageList {
        item {
            AppearanceSectionContent(
                fontSize = settings.fontSize,
                spToPxScale = spToPxScale,
                screenWidthDp = screenWidthDp,
                fontFamily = settings.fontFamily,
                availableFonts = availableFonts,
                defaultFontName = defaultFontName,
                fontInfo = fontInfo,
                onFontSizePreview = onFontSizePreview,
                onFontSizeCommitted = onFontSizeCommitted,
                onFontFamilySelected = onFontFamilySelected,
                onFontsVisible = onFontsVisible,
            )
        }
    }
}

@Composable
private fun ThemeSettingsPage(
    settings: SettingsState,
    onAppThemeModeSelected: (String) -> Unit,
    onThemeModeSelected: (String) -> Unit,
    onDayThemeSelected: (String) -> Unit,
    onNightThemeSelected: (String) -> Unit,
    onFixedThemeSelected: (String) -> Unit,
) {
    SettingsPageList {
        item {
            AppThemeSection(
                appThemeMode = settings.appThemeMode,
                onAppThemeModeSelected = onAppThemeModeSelected,
            )
        }
        item { HorizontalDivider(modifier = Modifier.padding(vertical = 8.dp)) }
        item {
            TerminalThemeSection(
                themeMode = settings.themeMode,
                dayThemeName = settings.dayThemeName,
                nightThemeName = settings.nightThemeName,
                themeName = settings.themeName,
                onThemeModeSelected = onThemeModeSelected,
                onDayThemeSelected = onDayThemeSelected,
                onNightThemeSelected = onNightThemeSelected,
                onFixedThemeSelected = onFixedThemeSelected,
            )
        }
    }
}

@Composable
private fun TerminalSettingsPage(
    settings: SettingsState,
    termuxConfiguration: TermuxConfiguration,
    onShellEntrySaved: (String, String) -> Unit,
    onShellEntryRemoved: (String) -> Unit,
    onShellEntryActivated: (String) -> Unit,
    onOsc133SemanticPromptChange: (Boolean) -> Unit,
    onOsc133PreviousButtonChange: (Boolean) -> Unit,
    onOsc133NextButtonChange: (Boolean) -> Unit,
    onOsc133BackToBottomButtonChange: (Boolean) -> Unit,
    onKittyRemoteControlChange: (Boolean) -> Unit,
) {
    SettingsPageList {
        item {
            TerminalConfigSection(
                activeShellName = settings.activeShellName,
                shellEntries = settings.shellEntries,
                onShellEntrySaved = onShellEntrySaved,
                onShellEntryRemoved = onShellEntryRemoved,
                onShellEntryActivated = onShellEntryActivated,
            )
        }
        item { HorizontalDivider(modifier = Modifier.padding(vertical = 8.dp)) }
        item {
            ConfigFilesSection(
                termuxPropertiesPath = termuxConfiguration.propertiesPath,
                colorsPropertiesPath = termuxConfiguration.colorsPath,
            )
        }
        item { HorizontalDivider(modifier = Modifier.padding(vertical = 8.dp)) }
        item {
            Osc133SemanticPromptSection(
                enabled = settings.osc133SemanticPrompt,
                onEnabledChange = onOsc133SemanticPromptChange,
                previousButton = settings.osc133PreviousButton,
                onPreviousButtonChange = onOsc133PreviousButtonChange,
                nextButton = settings.osc133NextButton,
                onNextButtonChange = onOsc133NextButtonChange,
                backToBottomButton = settings.osc133BackToBottomButton,
                onBackToBottomButtonChange = onOsc133BackToBottomButtonChange,
            )
        }
        item { HorizontalDivider(modifier = Modifier.padding(vertical = 8.dp)) }
        item {
            KittyRemoteSection(
                enabled = settings.kittyRemoteControl,
                onEnabledChange = onKittyRemoteControlChange,
            )
        }
    }
}

@Composable
private fun BootstrapSettingsPage(
    settings: SettingsState,
    bootstrapRunning: Boolean,
    bootstrapResult: String?,
    bootstrapProgress: BootstrapProgress?,
    onUrlChanged: (String) -> Unit,
    onRunBootstrap: () -> Unit,
    onInstallOffline: (Uri) -> Unit,
) {
    SettingsPageList {
        item {
            BootstrapSectionFromSettings(
                bootstrapUrl = settings.bootstrapUrl,
                bootstrapRunning = bootstrapRunning,
                bootstrapResult = bootstrapResult,
                bootstrapProgress = bootstrapProgress,
                onUrlChanged = onUrlChanged,
                onRunBootstrap = onRunBootstrap,
                onInstallOffline = onInstallOffline,
            )
        }
    }
}
