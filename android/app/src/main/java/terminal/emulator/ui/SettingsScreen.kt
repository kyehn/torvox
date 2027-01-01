package terminal.emulator.ui

import android.content.Context
import android.net.Uri
import android.view.inputmethod.InputMethodManager
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.hilt.lifecycle.viewmodel.compose.hiltViewModel
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import kotlinx.coroutines.flow.collectLatest
import terminal.emulator.R
import terminal.emulator.TerminalViewModel

/** 设置单页：全部设置项在同一纵向列表内按类别分组呈现，不分子页。 */
@Composable
fun SettingsScreen(onBack: () -> Unit, modifier: Modifier = Modifier, viewModel: TerminalViewModel = hiltViewModel()) {
    val backgroundColor = MaterialTheme.colorScheme.surface

    // 单一订阅但不在顶层读取：只持有 State 本体，各 LazyColumn item 在自己的
    // 组合作用域里读 .value。顶层 by 委托会让任一设置字段变化（拖字号、引导
    // 进度逐帧）重组整页并重跑全部 item 的内容 lambda；item 内读取则只失效
    // 读到变化值的可见 item，屏外分区根本不组合（懒加载）。设置字段再经
    // 下面的逐字段 derivedStateOf 收窄到字段级。
    val settingsHolder = viewModel.settings.collectAsStateWithLifecycle()
    val availableFontsHolder = viewModel.availableFonts.collectAsStateWithLifecycle()
    val defaultFontNameHolder = viewModel.defaultFontName.collectAsStateWithLifecycle()
    val fontInfoHolder = viewModel.fontInfo.collectAsStateWithLifecycle()
    val bootstrapRunningHolder = viewModel.bootstrapRunning.collectAsStateWithLifecycle()
    val bootstrapResultHolder = viewModel.bootstrapResult.collectAsStateWithLifecycle()
    val bootstrapProgressHolder = viewModel.bootstrapProgress.collectAsStateWithLifecycle()
    // 逐字段派生子集：item 内直接读 settingsHolder.value.<字段> 时快照读的是
    // 整个 SettingsState，任一字段变化（拖字号逐帧写）都会失效全部可见
    // 分区。derivedStateOf 只在本字段值真变时才通知读它的 item，其余分区
    // 不重组。remember 无键：派生闭包读的是 holder 本体，holder 身份不变。
    val fontSizeState = remember { derivedStateOf { settingsHolder.value.fontSize } }
    val fontFamilyState = remember { derivedStateOf { settingsHolder.value.fontFamily } }
    val appThemeModeState = remember { derivedStateOf { settingsHolder.value.appThemeMode } }
    val themeModeState = remember { derivedStateOf { settingsHolder.value.themeMode } }
    val dayThemeNameState = remember { derivedStateOf { settingsHolder.value.dayThemeName } }
    val nightThemeNameState = remember { derivedStateOf { settingsHolder.value.nightThemeName } }
    val themeNameState = remember { derivedStateOf { settingsHolder.value.themeName } }
    val activeShellNameState = remember { derivedStateOf { settingsHolder.value.activeShellName } }
    val shellEntriesState = remember { derivedStateOf { settingsHolder.value.shellEntries } }
    val osc133SemanticPromptState = remember { derivedStateOf { settingsHolder.value.osc133SemanticPrompt } }
    val osc133PreviousButtonState = remember { derivedStateOf { settingsHolder.value.osc133PreviousButton } }
    val osc133NextButtonState = remember { derivedStateOf { settingsHolder.value.osc133NextButton } }
    val osc133BackToBottomButtonState = remember { derivedStateOf { settingsHolder.value.osc133BackToBottomButton } }
    val kittyRemoteControlState = remember { derivedStateOf { settingsHolder.value.kittyRemoteControl } }
    val bootstrapUrlState = remember { derivedStateOf { settingsHolder.value.bootstrapUrl } }
    val logLevelState = remember { derivedStateOf { settingsHolder.value.logLevel } }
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

    PredictiveBackAction(enabled = true, action = onBack)
    val view = LocalView.current
    // 设置页覆盖终端时收起输入法，否则从终端打开设置会有一半页面被键盘挡住。
    LaunchedEffect(view) {
        val inputMethodManager =
            view.context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager
        inputMethodManager.hideSoftInputFromWindow(view.windowToken, 0)
    }
    // 系统栏图标明暗按**设置页自己的底色**判定：设置页是浅色面，若沿用终端页
    // （深底）的判定，状态栏时钟会是浅色压浅底，几乎看不清。
    SystemBarsFollowBackground(view, backgroundColor)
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
            Column(
                modifier =
                Modifier
                    .fillMaxSize()
                    .statusBarsPadding()
                    .navigationBarsPadding(),
            ) {
                SettingsTopBar(title = stringResource(R.string.settings), onNavigateUp = onBack)
                LazyColumn(
                    modifier = Modifier.fillMaxSize().testTag("SettingsLazyColumn"),
                    contentPadding = PaddingValues(bottom = 16.dp),
                ) {
                    item(key = "appearance-header") {
                        SettingsSectionHeader(
                            stringResource(R.string.appearance),
                            Modifier.testTag("SettingsSection_Appearance"),
                        )
                    }
                    item(key = "appearance") {
                        SettingsSection {
                            AppearanceSectionContent(
                                fontSize = fontSizeState.value,
                                spToPxScale = viewModel.runtime.spToPxScale,
                                screenWidthDp = viewModel.runtime.screenWidthDp,
                                fontFamily = fontFamilyState.value,
                                availableFonts = availableFontsHolder.value,
                                defaultFontName = defaultFontNameHolder.value,
                                fontInfo = fontInfoHolder.value,
                                onFontSizePreview = { viewModel.setFontSizeInPlacePreview(it) },
                                onFontSizeCommitted = { viewModel.setFontSize(it) },
                                onFontFamilySelected = { viewModel.setFontFamily(it) },
                                onFontsVisible = { viewModel.refreshFontList() },
                            )
                        }
                    }
                    item(key = "theme-header") {
                        SettingsSectionHeader(
                            stringResource(R.string.theme_settings),
                            Modifier.testTag("SettingsSection_Theme"),
                        )
                    }
                    item(key = "app-theme") {
                        SettingsSection {
                            AppThemeSection(
                                appThemeMode = appThemeModeState.value,
                                onAppThemeModeSelected = { viewModel.setAppThemeMode(it) },
                            )
                        }
                    }
                    item(key = "terminal-theme") {
                        SettingsSection {
                            TerminalThemeSection(
                                themeMode = themeModeState.value,
                                dayThemeName = dayThemeNameState.value,
                                nightThemeName = nightThemeNameState.value,
                                themeName = themeNameState.value,
                                onThemeModeSelected = { viewModel.setThemeMode(it) },
                                onDayThemeSelected = { viewModel.setDayThemeName(it) },
                                onNightThemeSelected = { viewModel.setNightThemeName(it) },
                                onFixedThemeSelected = { viewModel.setThemeName(it) },
                            )
                        }
                    }
                    item(key = "terminal-header") {
                        SettingsSectionHeader(
                            stringResource(R.string.terminal),
                            Modifier.testTag("SettingsSection_Terminal"),
                        )
                    }
                    item(key = "shell-entries") {
                        SettingsSection {
                            TerminalConfigSection(
                                activeShellName = activeShellNameState.value,
                                shellEntries = shellEntriesState.value,
                                onShellEntrySaved = { name, command -> viewModel.saveShellEntry(name, command) },
                                onShellEntryRemoved = { viewModel.removeShellEntry(it) },
                                onShellEntryActivated = { viewModel.activateShellEntry(it) },
                            )
                        }
                    }
                    item(key = "config-files") { SettingsSection { ConfigFilesSection() } }
                    item(key = "osc133") {
                        SettingsSection {
                            Osc133SemanticPromptSection(
                                enabled = osc133SemanticPromptState.value,
                                onEnabledChange = { viewModel.setOsc133SemanticPrompt(it) },
                                previousButton = osc133PreviousButtonState.value,
                                onPreviousButtonChange = { viewModel.setOsc133PreviousButton(it) },
                                nextButton = osc133NextButtonState.value,
                                onNextButtonChange = { viewModel.setOsc133NextButton(it) },
                                backToBottomButton = osc133BackToBottomButtonState.value,
                                onBackToBottomButtonChange = { viewModel.setOsc133BackToBottomButton(it) },
                            )
                        }
                    }
                    item(key = "kitty-remote") {
                        SettingsSection {
                            KittyRemoteSection(
                                enabled = kittyRemoteControlState.value,
                                onEnabledChange = { viewModel.setKittyRemoteControl(it) },
                            )
                        }
                    }
                    item(key = "bootstrap-header") {
                        SettingsSectionHeader(
                            stringResource(R.string.bootstrap),
                            Modifier.testTag("SettingsSection_Bootstrap"),
                        )
                    }
                    item(key = "bootstrap") {
                        SettingsSection {
                            BootstrapSectionFromSettings(
                                bootstrapUrl = bootstrapUrlState.value,
                                bootstrapRunning = bootstrapRunningHolder.value,
                                bootstrapResult = bootstrapResultHolder.value,
                                bootstrapProgress = bootstrapProgressHolder.value,
                                onUrlChanged = { viewModel.setBootstrapUrl(it) },
                                onRunBootstrap = { viewModel.runBootstrap() },
                                onInstallOffline = { viewModel.installOffline(it) },
                            )
                        }
                    }
                    item(key = "system-header") {
                        SettingsSectionHeader(
                            stringResource(R.string.system),
                            Modifier.testTag("SettingsSection_System"),
                        )
                    }
                    item(key = "log-level") {
                        SettingsSection {
                            LogLevelSection(
                                logLevel = logLevelState.value,
                                onLogLevelSelected = { viewModel.setLogLevel(it) },
                            )
                        }
                    }
                    item(key = "clear-data") {
                        SettingsSection {
                            ClearAppDataSectionItem(onClearAppData = { viewModel.clearAppData() })
                        }
                    }
                }
            }
            // 应用内瞬时提示：贴在内容底部，避开系统导航条。
            SnackbarHost(
                hostState = snackbarHostState,
                modifier = Modifier
                    .align(Alignment.BottomCenter)
                    // 编辑 URL/Shell 入口时键盘打开，提示条须跟随 IME 上移，
                    // 否则被键盘完全遮住。
                    .imePadding()
                    .navigationBarsPadding(),
            )
        }
    }
}

@Composable
private fun SettingsTopBar(title: String, onNavigateUp: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(onClick = onNavigateUp, modifier = Modifier.testTag("SettingsBackButton")) {
            Icon(
                Icons.AutoMirrored.Filled.ArrowBack,
                contentDescription = stringResource(R.string.back),
                tint = MaterialTheme.colorScheme.onSurface,
            )
        }
        Spacer(modifier = Modifier.width(2.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.titleLarge,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onSurface,
        )
    }
}
