package terminal.emulator.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.unit.dp
import terminal.emulator.R
import terminal.emulator.settings.ShellEntry

/** 终端设置分区：具名 Shell 启动入口。 */
@Composable
internal fun TerminalConfigSection(
    activeShellName: String,
    shellEntries: List<ShellEntry>,
    onShellEntrySaved: (String, String) -> Unit,
    onShellEntryRemoved: (String) -> Unit,
    onShellEntryActivated: (String) -> Unit,
) {
    Column {
        SettingsSectionHeader(stringResource(R.string.shell_entries), subheading = true)
        if (shellEntries.isEmpty()) {
            Text(
                text = stringResource(R.string.shell_entries_empty),
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
            )
        }
        shellEntries.forEach { entry ->
            val active = entry.name == activeShellName
            Row(
                modifier =
                Modifier
                    .fillMaxWidth()
                    .testTag("ShellActivate-${entry.name}")
                    .selectable(
                        selected = active,
                        role = Role.RadioButton,
                        onClick = { if (!active) onShellEntryActivated(entry.name) },
                    )
                    .padding(start = 8.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                RadioButton(selected = active, onClick = null)
                Column(
                    modifier = Modifier.weight(1f).padding(horizontal = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(
                        text = entry.name,
                        style = MaterialTheme.typography.bodyLarge,
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                    Text(
                        text = entry.command,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                IconButton(onClick = { onShellEntryRemoved(entry.name) }) {
                    Icon(
                        Icons.Default.Delete,
                        contentDescription = stringResource(R.string.shell_entry_delete),
                    )
                }
            }
        }
        ShellEntryInput(onSaved = onShellEntrySaved)
    }
}

@Composable
private fun ShellEntryInput(onSaved: (String, String) -> Unit) {
    var name by rememberSaveable { mutableStateOf("") }
    var command by rememberSaveable { mutableStateOf("") }
    Column(
        modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        OutlinedTextField(
            value = name,
            onValueChange = { name = it },
            label = { Text(stringResource(R.string.shell_entry_name)) },
            singleLine = true,
            keyboardOptions = KeyboardOptions(
                capitalization = KeyboardCapitalization.None,
                autoCorrectEnabled = false,
                imeAction = ImeAction.Next,
            ),
            modifier = Modifier.fillMaxWidth().testTag("ShellEntryName"),
        )
        OutlinedTextField(
            value = command,
            onValueChange = { command = it },
            label = { Text(stringResource(R.string.shell_entry_command)) },
            singleLine = true,
            // 命令行大小写与拼写都是语义：关自动纠错与首字母大写。
            keyboardOptions = KeyboardOptions(
                capitalization = KeyboardCapitalization.None,
                autoCorrectEnabled = false,
                imeAction = ImeAction.Done,
            ),
            modifier = Modifier.fillMaxWidth().testTag("ShellEntryInput"),
        )
        Button(
            onClick = {
                // 只校验名称：名称是入口的标识（唯一且非空），命令行按规范原样保存，
                // 空命令行表示「走默认入口探测链」，不得因命令行为空而拒绝保存。
                if (name.isNotBlank()) {
                    onSaved(name, command)
                    name = ""
                    command = ""
                }
            },
            modifier = Modifier.fillMaxWidth().testTag("ShellEntrySaveButton"),
        ) {
            Text(stringResource(R.string.shell_entry_add))
        }
    }
}
