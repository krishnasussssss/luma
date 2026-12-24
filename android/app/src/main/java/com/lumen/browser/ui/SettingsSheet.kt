package com.lumen.browser.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.lumen.browser.data.BrowserSettings
import com.lumen.browser.data.SearchEngine
import com.lumen.browser.data.ThemePreference
import com.lumen.browser.theme.LocalLumenColors

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsSheet(
    settings: BrowserSettings,
    onUpdate: (BrowserSettings) -> Unit,
    onClearData: () -> Unit,
    onDismiss: () -> Unit,
) {
    val colors = LocalLumenColors.current
    ModalBottomSheet(
        onDismissRequest = onDismiss,
        containerColor = colors.surface,
        contentColor = colors.text,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp)
                .padding(bottom = 28.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text("Settings", fontSize = 20.sp, fontWeight = FontWeight.SemiBold, color = colors.text)

            Text("Search Engine", fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = colors.muted)
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                SearchEngine.entries.forEach { engine ->
                    FilterChip(
                        selected = settings.searchEngine == engine,
                        onClick = { onUpdate(settings.copy(searchEngine = engine)) },
                        label = { Text(engine.label, fontSize = 11.5.sp) },
                    )
                }
            }

            Text("Theme", fontSize = 12.sp, fontWeight = FontWeight.SemiBold, color = colors.muted)
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                ThemePreference.entries.forEach { pref ->
                    FilterChip(
                        selected = settings.theme == pref,
                        onClick = { onUpdate(settings.copy(theme = pref)) },
                        label = { Text(pref.label, fontSize = 12.sp) },
                    )
                }
            }

            HorizontalDivider(color = colors.separator)

            SettingSwitch("Ad & Tracker Shield", "Block ads, trackers, and YouTube ads globally", settings.adblockEnabled) {
                onUpdate(settings.copy(adblockEnabled = it))
            }
            SettingSwitch("Block Unrequested Pop-Ups", "Keep off to allow OAuth and payment windows", settings.blockPopups) {
                onUpdate(settings.copy(blockPopups = it))
            }
            SettingSwitch("Restore Last Session", "Reopen your tabs when Lumen launches", settings.restoreSession) {
                onUpdate(settings.copy(restoreSession = it))
            }
            SettingSwitch("Default Desktop Site", "Request desktop layouts for new tabs", settings.defaultDesktopMode) {
                onUpdate(settings.copy(defaultDesktopMode = it))
            }

            HorizontalDivider(color = colors.separator)

            Button(
                onClick = onClearData,
                colors = ButtonDefaults.buttonColors(containerColor = Color(0xFFC62828)),
                shape = RoundedCornerShape(12.dp),
                modifier = Modifier.fillMaxWidth(),
            ) {
                Text("Clear Browsing Data", color = Color.White, fontWeight = FontWeight.SemiBold)
            }

            Spacer(Modifier.height(4.dp))
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(10.dp))
                    .background(colors.surfaceSubtle)
                    .padding(horizontal = 14.dp, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Lumen for Android", color = colors.text, fontSize = 13.sp, fontWeight = FontWeight.Medium)
                Text("v0.3.12", color = colors.accent, fontSize = 13.sp, fontWeight = FontWeight.Bold)
            }
        }
    }
}

@Composable
private fun SettingSwitch(title: String, subtitle: String, checked: Boolean, onChange: (Boolean) -> Unit) {
    val colors = LocalLumenColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onChange(!checked) }
            .padding(vertical = 2.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f).padding(end = 12.dp)) {
            Text(title, color = colors.text, fontSize = 14.5.sp, fontWeight = FontWeight.Medium)
            Text(subtitle, color = colors.muted, fontSize = 11.5.sp)
        }
        Switch(checked = checked, onCheckedChange = onChange)
    }
}
