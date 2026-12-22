package terminal.emulator.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material3.Icon
import androidx.compose.material3.ListItem
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import terminal.emulator.R

/** 清除应用数据行：按 DESIGN 不设二次确认，点击立即执行。 */
@Composable
internal fun ClearAppDataSectionItem(onClearAppData: () -> Unit) {
    ListItem(
        supportingContent = { Text(stringResource(R.string.clear_app_data_desc)) },
        leadingContent = {
            Icon(
                imageVector = Icons.Default.Delete,
                contentDescription = null,
                tint = MaterialTheme.colorScheme.error,
            )
        },
        colors = ListItemDefaults.colors(containerColor = Color.Transparent),
        modifier =
        Modifier
            .testTag("ClearAppDataButton")
            .fillMaxWidth()
            .clickable(role = Role.Button, onClick = onClearAppData),
    ) {
        Text(
            text = stringResource(R.string.clear_app_data),
            color = MaterialTheme.colorScheme.error,
        )
    }
}
