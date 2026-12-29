package terminal.emulator.ui

import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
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
import androidx.compose.runtime.getValue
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
import terminal.emulator.installer.BootstrapProgress

/** 设置单页：全部设置项在同一纵向列表内按类别分组呈现，不分子页。 */
@Composable
fun SettingsScreen(onBack: () -> Unit, modifier: Modifier = Modifier, viewModel: TerminalViewModel = hiltViewModel()) {
    val backgroundColor = MaterialTheme.colorScheme.surfaceContainerLowest

    // 单一订阅：SettingsRepository 只暴露一条设置 flow，在列表外订阅一次向下传递，
    // 避免每个 item 各自 collect 造成多条并行管线。
    val settings by viewModel.settings.collectAsStateWithLifecycle()
    val availableFonts by viewModel.availableFonts.collectAsStateWithLifecycle()
    val defaultFontName by viewModel.defaultFontName.collectAsStateWithLifecycle()
    val fontInfo by viewModel.fontInfo.collectAsStateWithLifecycle()
    val bootstrapRunning by viewModel.bootstrapRunning.collectAsStateWithLifecycle()
    val bootstrapResult by viewModel.bootstrapResult.collectAsStateWithLifecycle()
    val bootstrapProgress: BootstrapProgress? by viewModel.bootstrapProgress.collectAsStateWithLifecycle()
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

    BackHandler(enabled = true, onBack = onBack)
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
                    contentPadding = PaddingValues(bottom = 32.dp),
                ) {
                    item {
                        SettingsSectionHeader(
                            stringResource(R.string.appearance),
                            Modifier.padding(horizontal = 12.dp).testTag("SettingsSection_Appearance"),
                        )
                    }
                    item {
                        SettingsSectionCard {
                            AppearanceSectionContent(
                                fontSize = settings.fontSize,
                                spToPxScale = viewModel.runtime.spToPxScale,
                                screenWidthDp = viewModel.runtime.screenWidthDp,
                                fontFamily = settings.fontFamily,
                                availableFonts = availableFonts,
                                defaultFontName = defaultFontName,
                                fontInfo = fontInfo,
                                onFontSizePreview = { viewModel.setFontSizeInPlacePreview(it) },
                                onFontSizeCommitted = { viewModel.setFontSize(it) },
                                onFontFamilySelected = { viewModel.setFontFamily(it) },
                                onFontsVisible = { viewModel.refreshFontList() },
                            )
                        }
                    }
                    item {
                        SettingsSectionHeader(
                            stringResource(R.string.theme_settings),
                            Modifier.padding(horizontal = 12.dp).testTag("SettingsSection_Theme"),
                        )
                    }
                    item {
                        SettingsSectionCard {
                            AppThemeSection(
                                appThemeMode = settings.appThemeMode,
                                onAppThemeModeSelected = { viewModel.setAppThemeMode(it) },
                            )
                        }
                    }
                    item {
                        SettingsSectionCard {
                            TerminalThemeSection(
                                themeMode = settings.themeMode,
                                dayThemeName = settings.dayThemeName,
                                nightThemeName = settings.nightThemeName,
                                themeName = settings.themeName,
                                onThemeModeSelected = { viewModel.setThemeMode(it) },
                                onDayThemeSelected = { viewModel.setDayThemeName(it) },
                                onNightThemeSelected = { viewModel.setNightThemeName(it) },
                                onFixedThemeSelected = { viewModel.setThemeName(it) },
                            )
                        }
                    }
                    item {
                        SettingsSectionHeader(
                            stringResource(R.string.terminal),
                            Modifier.padding(horizontal = 12.dp).testTag("SettingsSection_Terminal"),
                        )
                    }
                    item {
                        SettingsSectionCard {
                            TerminalConfigSection(
                                activeShellName = settings.activeShellName,
                                shellEntries = settings.shellEntries,
                                onShellEntrySaved = { name, command -> viewModel.saveShellEntry(name, command) },
                                onShellEntryRemoved = { viewModel.removeShellEntry(it) },
                                onShellEntryActivated = { viewModel.activateShellEntry(it) },
                            )
                        }
                    }
                    item { SettingsSectionCard { ConfigFilesSection() } }
                    item {
                        SettingsSectionCard {
                            Osc133SemanticPromptSection(
                                enabled = settings.osc133SemanticPrompt,
                                onEnabledChange = { viewModel.setOsc133SemanticPrompt(it) },
                                previousButton = settings.osc133PreviousButton,
                                onPreviousButtonChange = { viewModel.setOsc133PreviousButton(it) },
                                nextButton = settings.osc133NextButton,
                                onNextButtonChange = { viewModel.setOsc133NextButton(it) },
                                backToBottomButton = settings.osc133BackToBottomButton,
                                onBackToBottomButtonChange = { viewModel.setOsc133BackToBottomButton(it) },
                            )
                        }
                    }
                    item {
                        SettingsSectionCard {
                            KittyRemoteSection(
                                enabled = settings.kittyRemoteControl,
                                onEnabledChange = { viewModel.setKittyRemoteControl(it) },
                            )
                        }
                    }
                    item {
                        SettingsSectionHeader(
                            stringResource(R.string.bootstrap),
                            Modifier.padding(horizontal = 12.dp).testTag("SettingsSection_Bootstrap"),
                        )
                    }
                    item {
                        SettingsSectionCard {
                            BootstrapSectionFromSettings(
                                bootstrapUrl = settings.bootstrapUrl,
                                bootstrapRunning = bootstrapRunning,
                                bootstrapResult = bootstrapResult,
                                bootstrapProgress = bootstrapProgress,
                                onUrlChanged = { viewModel.setBootstrapUrl(it) },
                                onRunBootstrap = { viewModel.runBootstrap() },
                                onInstallOffline = { viewModel.installOffline(it) },
                            )
                        }
                    }
                    item {
                        SettingsSectionHeader(
                            stringResource(R.string.system),
                            Modifier.padding(horizontal = 12.dp).testTag("SettingsSection_System"),
                        )
                    }
                    item {
                        SettingsSectionCard {
                            LogLevelSection(
                                logLevel = settings.logLevel,
                                onLogLevelSelected = { viewModel.setLogLevel(it) },
                            )
                        }
                    }
                    item {
                        SettingsSectionCard {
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
                    .navigationBarsPadding(),
            )
        }
    }
}

@Composable
private fun SettingsTopBar(title: String, onNavigateUp: () -> Unit) {
    Row(
        modifier = Modifier.fillMaxWidth().height(64.dp).padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        IconButton(onClick = onNavigateUp, modifier = Modifier.testTag("SettingsBackButton")) {
            Icon(
                Icons.AutoMirrored.Filled.ArrowBack,
                contentDescription = stringResource(R.string.back),
            )
        }
        Spacer(modifier = Modifier.width(4.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.headlineSmall,
            fontWeight = FontWeight.SemiBold,
            color = MaterialTheme.colorScheme.onSurface,
        )
    }
}
