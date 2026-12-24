package com.lumen.browser.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.FolderOpen
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.lumen.browser.data.GROUP_COLOR_PALETTE
import com.lumen.browser.data.TabGroup
import com.lumen.browser.data.TabState
import com.lumen.browser.data.extractHost
import com.lumen.browser.theme.LocalLumenColors

@Composable
fun TabSwitcherSheet(
    tabs: List<TabState>,
    groups: List<TabGroup>,
    activeTabId: Long,
    isTablet: Boolean,
    onSelectTab: (Long) -> Unit,
    onCloseTab: (Long) -> Unit,
    onNewTab: (Boolean) -> Unit,
    onCreateGroupForTab: (Long, String, Long) -> Unit,
    onToggleGroupCollapsed: (Long) -> Unit,
    onRenameGroup: (Long, String) -> Unit,
    onChangeGroupColor: (Long, Long) -> Unit,
    onUngroup: (Long) -> Unit,
    onDismiss: () -> Unit,
) {
    val colors = LocalLumenColors.current
    val columns = if (isTablet) 3 else 2
    var editingGroup by remember { mutableStateOf<TabGroup?>(null) }
    var groupTargetTabId by remember { mutableStateOf<Long?>(null) }
    val groupMap = remember(groups) { groups.associateBy { it.id } }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.bgWindow)
            .statusBarsPadding()
            .navigationBarsPadding(),
    ) {
        Column(modifier = Modifier.fillMaxSize()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Text(
                    text = "${tabs.size} ${if (tabs.size == 1) "Tab" else "Tabs"}",
                    color = colors.text,
                    fontSize = 20.sp,
                    fontWeight = FontWeight.SemiBold,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    IconButton(
                        onClick = { onNewTab(true) },
                        modifier = Modifier
                            .size(36.dp)
                            .clip(CircleShape)
                            .background(colors.surfaceSubtle),
                    ) {
                        Icon(Icons.Rounded.VisibilityOff, "New Private Tab", tint = colors.text, modifier = Modifier.size(18.dp))
                    }
                    IconButton(
                        onClick = { onNewTab(false) },
                        modifier = Modifier
                            .size(36.dp)
                            .clip(CircleShape)
                            .background(colors.accent),
                    ) {
                        Icon(Icons.Rounded.Add, "New Tab", tint = Color.White, modifier = Modifier.size(20.dp))
                    }
                    IconButton(
                        onClick = onDismiss,
                        modifier = Modifier
                            .size(36.dp)
                            .clip(CircleShape)
                            .background(colors.surfaceSubtle),
                    ) {
                        Icon(Icons.Rounded.Close, "Done", tint = colors.text, modifier = Modifier.size(18.dp))
                    }
                }
            }

            LazyVerticalGrid(
                columns = GridCells.Fixed(columns),
                modifier = Modifier
                    .weight(1f)
                    .padding(horizontal = 14.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                val renderedGroups = mutableSetOf<Long>()
                val groupedOrder = buildList<Any> {
                    tabs.forEach { tab ->
                        val gid = tab.groupId
                        if (gid != null && groupMap.containsKey(gid)) {
                            val g = groupMap.getValue(gid)
                            if (renderedGroups.add(gid)) add(g)
                            if (!g.collapsed || tab.id == activeTabId) add(tab)
                        } else {
                            add(tab)
                        }
                    }
                }

                items(
                    items = groupedOrder,
                    key = { item ->
                        if (item is TabGroup) "g-${item.id}" else "t-${(item as TabState).id}"
                    },
                    span = { item ->
                        GridItemSpan(if (item is TabGroup) columns else 1)
                    },
                ) { item ->
                    if (item is TabGroup) {
                        val grpColor = Color(item.colorHex)
                        val count = tabs.count { it.groupId == item.id }
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(12.dp))
                                .background(grpColor.copy(alpha = 0.16f))
                                .border(1.dp, grpColor.copy(alpha = 0.48f), RoundedCornerShape(12.dp))
                                .clickable { onToggleGroupCollapsed(item.id) }
                                .padding(horizontal = 12.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                            ) {
                                Box(
                                    modifier = Modifier
                                        .size(10.dp)
                                        .clip(CircleShape)
                                        .background(grpColor),
                                )
                                Text(item.name, color = colors.text, fontSize = 13.sp, fontWeight = FontWeight.Bold)
                                Text(
                                    if (item.collapsed) "$count hidden" else "$count tabs",
                                    color = colors.muted,
                                    fontSize = 11.sp,
                                )
                            }
                            Text(
                                text = "Edit",
                                color = grpColor,
                                fontSize = 12.sp,
                                fontWeight = FontWeight.SemiBold,
                                modifier = Modifier
                                    .clip(RoundedCornerShape(6.dp))
                                    .clickable { editingGroup = item }
                                    .padding(horizontal = 8.dp, vertical = 2.dp),
                            )
                        }
                    } else {
                        val tab = item as TabState
                        val isActive = tab.id == activeTabId
                        val grpColor = tab.groupId?.let { groupMap[it]?.colorHex }?.let(::Color)
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(136.dp)
                                .clip(RoundedCornerShape(16.dp))
                                .background(if (tab.isPrivate) Color(0xFF282B54) else colors.surface)
                                .border(
                                    width = if (isActive) 2.dp else 1.dp,
                                    color = grpColor ?: if (isActive) colors.accent else colors.separator,
                                    shape = RoundedCornerShape(16.dp),
                                )
                                .clickable { onSelectTab(tab.id) }
                                .padding(12.dp),
                            verticalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(
                                    text = if (tab.isNewTab) "Lumen" else extractHost(tab.url).ifEmpty { "Tab" },
                                    color = if (tab.isPrivate) Color(0xFFD5B0B0) else colors.muted,
                                    fontSize = 11.sp,
                                    fontWeight = FontWeight.SemiBold,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.weight(1f),
                                )
                                IconButton(
                                    onClick = { onCloseTab(tab.id) },
                                    modifier = Modifier.size(22.dp),
                                ) {
                                    Icon(
                                        Icons.Rounded.Close,
                                        contentDescription = "Close tab",
                                        tint = colors.muted,
                                        modifier = Modifier.size(15.dp),
                                    )
                                }
                            }
                            Text(
                                text = tab.title.ifBlank { "New Tab" },
                                color = if (tab.isPrivate) Color(0xFFF4F0EB) else colors.text,
                                fontSize = 14.sp,
                                fontWeight = FontWeight.SemiBold,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                if (tab.blockedCount > 0) {
                                    Text("${tab.blockedCount} blocked", color = colors.accent, fontSize = 10.sp)
                                } else {
                                    Spacer(Modifier.width(1.dp))
                                }
                                Icon(
                                    Icons.Rounded.FolderOpen,
                                    contentDescription = "Group tab",
                                    tint = colors.muted,
                                    modifier = Modifier
                                        .size(16.dp)
                                        .clickable { groupTargetTabId = tab.id },
                                )
                            }
                        }
                    }
                }
            }
        }
    }

    groupTargetTabId?.let { tid ->
        var name by remember { mutableStateOf("Group") }
        var picked by remember { mutableLongStateOf(GROUP_COLOR_PALETTE[0]) }
        AlertDialog(
            onDismissRequest = { groupTargetTabId = null },
            title = { Text("Create Tab Group") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    OutlinedTextField(
                        value = name,
                        onValueChange = { name = it.take(24) },
                        label = { Text("Group name") },
                        singleLine = true,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        GROUP_COLOR_PALETTE.forEach { hex ->
                            Box(
                                modifier = Modifier
                                    .size(26.dp)
                                    .clip(CircleShape)
                                    .background(Color(hex))
                                    .border(
                                        width = if (picked == hex) 2.5.dp else 0.dp,
                                        color = if (picked == hex) colors.text else Color.Transparent,
                                        shape = CircleShape,
                                    )
                                    .clickable { picked = hex },
                            )
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    onCreateGroupForTab(tid, name.trim().ifEmpty { "Group" }, picked)
                    groupTargetTabId = null
                }) { Text("Create") }
            },
            dismissButton = {
                TextButton(onClick = { groupTargetTabId = null }) { Text("Cancel") }
            },
        )
    }

    editingGroup?.let { grp ->
        var name by remember(grp.id) { mutableStateOf(grp.name) }
        var picked by remember(grp.id) { mutableLongStateOf(grp.colorHex) }
        AlertDialog(
            onDismissRequest = { editingGroup = null },
            title = { Text("Edit Group") },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    OutlinedTextField(
                        value = name,
                        onValueChange = { name = it.take(24) },
                        label = { Text("Group name") },
                        singleLine = true,
                    )
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        GROUP_COLOR_PALETTE.forEach { hex ->
                            Box(
                                modifier = Modifier
                                    .size(26.dp)
                                    .clip(CircleShape)
                                    .background(Color(hex))
                                    .border(
                                        width = if (picked == hex) 2.5.dp else 0.dp,
                                        color = if (picked == hex) colors.text else Color.Transparent,
                                        shape = CircleShape,
                                    )
                                    .clickable {
                                        picked = hex
                                        onChangeGroupColor(grp.id, hex)
                                    },
                            )
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    onRenameGroup(grp.id, name.trim().ifEmpty { "Group" })
                    editingGroup = null
                }) { Text("Save") }
            },
            dismissButton = {
                TextButton(onClick = {
                    onUngroup(grp.id)
                    editingGroup = null
                }) { Text("Ungroup") }
            },
        )
    }
}
