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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Bookmark
import androidx.compose.material.icons.rounded.BookmarkBorder
import androidx.compose.material.icons.rounded.DesktopWindows
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.FindInPage
import androidx.compose.material.icons.rounded.History
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material.icons.rounded.Share
import androidx.compose.material.icons.rounded.Shield
import androidx.compose.material.icons.rounded.VerticalSplit
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.lumen.browser.theme.LocalLumenColors

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun MenuSheet(
    isBookmarked: Boolean,
    isDesktopSite: Boolean,
    shieldEnabled: Boolean,
    blockedCount: Int,
    isTablet: Boolean,
    splitActive: Boolean,
    onDismiss: () -> Unit,
    onNewTab: () -> Unit,
    onNewPrivateTab: () -> Unit,
    onReload: () -> Unit,
    onToggleBookmark: () -> Unit,
    onOpenBookmarks: () -> Unit,
    onOpenHistory: () -> Unit,
    onOpenDownloads: () -> Unit,
    onShare: () -> Unit,
    onFindInPage: () -> Unit,
    onToggleDesktopSite: () -> Unit,
    onToggleSiteShield: () -> Unit,
    onToggleSplitView: () -> Unit,
    onOpenSettings: () -> Unit,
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
                .padding(horizontal = 16.dp)
                .padding(bottom = 26.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                QuickActionTile(Icons.Rounded.Add, "New Tab", Modifier.weight(1f)) {
                    onDismiss(); onNewTab()
                }
                QuickActionTile(Icons.Rounded.VisibilityOff, "Private", Modifier.weight(1f)) {
                    onDismiss(); onNewPrivateTab()
                }
                QuickActionTile(
                    if (isBookmarked) Icons.Rounded.Bookmark else Icons.Rounded.BookmarkBorder,
                    if (isBookmarked) "Saved" else "Save",
                    Modifier.weight(1f),
                ) {
                    onDismiss(); onToggleBookmark()
                }
                QuickActionTile(Icons.Rounded.Share, "Share", Modifier.weight(1f)) {
                    onDismiss(); onShare()
                }
                QuickActionTile(Icons.Rounded.Refresh, "Reload", Modifier.weight(1f)) {
                    onDismiss(); onReload()
                }
            }

            Spacer(Modifier.height(2.dp))
            HorizontalDivider(color = colors.separator)

            MenuToggleRow(
                icon = Icons.Rounded.Shield,
                label = if (blockedCount > 0) "Shield ($blockedCount blocked)" else "Ad & Tracker Shield",
                checked = shieldEnabled,
                onCheckedChange = { onToggleSiteShield() },
            )
            MenuToggleRow(
                icon = Icons.Rounded.DesktopWindows,
                label = "Desktop Site",
                checked = isDesktopSite,
                onCheckedChange = { onToggleDesktopSite() },
            )
            if (isTablet) {
                MenuToggleRow(
                    icon = Icons.Rounded.VerticalSplit,
                    label = "Split View",
                    checked = splitActive,
                    onCheckedChange = { onDismiss(); onToggleSplitView() },
                )
            }

            HorizontalDivider(color = colors.separator)
            MenuRow(Icons.Rounded.Bookmark, "Bookmark Book") { onDismiss(); onOpenBookmarks() }
            MenuRow(Icons.Rounded.History, "History") { onDismiss(); onOpenHistory() }
            MenuRow(Icons.Rounded.Download, "Downloads") { onDismiss(); onOpenDownloads() }
            MenuRow(Icons.Rounded.FindInPage, "Find in Page") { onDismiss(); onFindInPage() }
            MenuRow(Icons.Rounded.Settings, "Settings") { onDismiss(); onOpenSettings() }
        }
    }
}

@Composable
private fun QuickActionTile(
    icon: ImageVector,
    label: String,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val colors = LocalLumenColors.current
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(14.dp))
            .background(colors.surfaceSubtle)
            .clickable(onClick = onClick)
            .padding(vertical = 10.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Icon(icon, contentDescription = label, tint = colors.text, modifier = Modifier.size(20.dp))
        Text(label, color = colors.text, fontSize = 10.5.sp, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun MenuRow(icon: ImageVector, label: String, onClick: () -> Unit) {
    val colors = LocalLumenColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .clickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(icon, contentDescription = null, tint = colors.muted, modifier = Modifier.size(20.dp))
        Text(label, color = colors.text, fontSize = 14.5.sp, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun MenuToggleRow(
    icon: ImageVector,
    label: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    val colors = LocalLumenColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(12.dp))
            .clickable { onCheckedChange(!checked) }
            .padding(horizontal = 10.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Icon(icon, contentDescription = null, tint = colors.accent, modifier = Modifier.size(20.dp))
            Text(label, color = colors.text, fontSize = 14.5.sp, fontWeight = FontWeight.Medium)
        }
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}
