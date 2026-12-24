package com.lumen.browser.ui

import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.DeleteOutline
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.util.lerp
import com.lumen.browser.data.BookmarkEntry
import com.lumen.browser.data.extractHost
import com.lumen.browser.engine.BrandColors
import com.lumen.browser.theme.LocalLumenColors
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlin.math.absoluteValue

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun BookmarkBookOverlay(
    bookmarks: List<BookmarkEntry>,
    isTablet: Boolean,
    onOpenUrl: (String) -> Unit,
    onDelete: (Long) -> Unit,
    onDismiss: () -> Unit,
) {
    val colors = LocalLumenColors.current
    var filter by remember { mutableStateOf("") }
    val filtered = remember(bookmarks, filter) {
        val q = filter.trim().lowercase()
        if (q.isEmpty()) bookmarks
        else bookmarks.filter {
            it.title.lowercase().contains(q) || it.url.lowercase().contains(q)
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.glassOverlay)
            .clickable(onClick = onDismiss)
            .statusBarsPadding()
            .navigationBarsPadding(),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(vertical = 18.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 20.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Column {
                    Text(
                        text = "BOOKMARKS",
                        color = colors.muted,
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Bold,
                        letterSpacing = 1.6.sp,
                    )
                    Text(
                        text = "${filtered.size} saved",
                        color = colors.text,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(
                        modifier = Modifier
                            .width(if (isTablet) 240.dp else 160.dp)
                            .height(34.dp)
                            .clip(CircleShape)
                            .background(colors.surface.copy(alpha = 0.72f))
                            .border(1.dp, colors.separator, CircleShape)
                            .padding(horizontal = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(Icons.Rounded.Search, null, tint = colors.muted, modifier = Modifier.size(15.dp))
                        Spacer(Modifier.width(6.dp))
                        BasicTextField(
                            value = filter,
                            onValueChange = { filter = it },
                            singleLine = true,
                            textStyle = TextStyle(color = colors.text, fontSize = 12.5.sp),
                            cursorBrush = SolidColor(colors.accent),
                            decorationBox = { inner ->
                                if (filter.isEmpty()) {
                                    Text("Filter…", color = colors.muted, fontSize = 12.5.sp)
                                }
                                inner()
                            },
                            modifier = Modifier.weight(1f),
                        )
                    }
                    IconButton(
                        onClick = onDismiss,
                        modifier = Modifier
                            .size(34.dp)
                            .clip(CircleShape)
                            .background(colors.surface.copy(alpha = 0.72f)),
                    ) {
                        Icon(Icons.Rounded.Close, contentDescription = "Close", tint = colors.text)
                    }
                }
            }

            Spacer(Modifier.weight(1f))

            if (filtered.isEmpty()) {
                Column(
                    modifier = Modifier
                        .clip(RoundedCornerShape(22.dp))
                        .background(colors.surface)
                        .border(1.dp, colors.separator, RoundedCornerShape(22.dp))
                        .padding(horizontal = 28.dp, vertical = 32.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Text("No bookmarks yet", color = colors.text, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.height(6.dp))
                    Text(
                        "Tap the star in the menu to save sites to your Bookmark Book.",
                        color = colors.muted,
                        fontSize = 13.sp,
                    )
                }
            } else {
                val pagerState = rememberPagerState(pageCount = { filtered.size })
                val cardWidth = if (isTablet) 268.dp else 252.dp
                val cardHeight = if (isTablet) 368.dp else 348.dp

                HorizontalPager(
                    state = pagerState,
                    contentPadding = PaddingValues(horizontal = if (isTablet) 160.dp else 56.dp),
                    pageSpacing = 14.dp,
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(cardHeight + 24.dp),
                ) { page ->
                    val bm = filtered[page]
                    val host = extractHost(bm.url).ifEmpty { "site" }
                    val pageOffset = (
                        (pagerState.currentPage - page) + pagerState.currentPageOffsetFraction
                        ).absoluteValue.coerceIn(0f, 1.5f)
                    val signedOffset = (page - pagerState.currentPage) - pagerState.currentPageOffsetFraction

                    Box(
                        modifier = Modifier
                            .graphicsLayer {
                                val scale = lerp(1f, 0.84f, pageOffset.coerceIn(0f, 1f))
                                scaleX = scale
                                scaleY = scale
                                alpha = lerp(1f, 0.62f, pageOffset.coerceIn(0f, 1f))
                                rotationY = (-signedOffset * 20f).coerceIn(-28f, 28f)
                                cameraDistance = 14f * density
                            }
                            .width(cardWidth)
                            .height(cardHeight)
                            .clip(RoundedCornerShape(24.dp))
                            .background(BrandColors.gradientForHost(host))
                            .border(1.dp, Color.White.copy(alpha = 0.24f), RoundedCornerShape(24.dp))
                            .clickable { onOpenUrl(bm.url) }
                            .padding(18.dp),
                    ) {
                        Column(
                            modifier = Modifier.fillMaxSize(),
                            verticalArrangement = Arrangement.SpaceBetween,
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Box(
                                    modifier = Modifier
                                        .clip(CircleShape)
                                        .background(Color.Black.copy(alpha = 0.25f))
                                        .padding(horizontal = 10.dp, vertical = 4.dp),
                                ) {
                                    Text(
                                        text = host,
                                        color = Color.White,
                                        fontSize = 11.sp,
                                        fontWeight = FontWeight.SemiBold,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                                IconButton(
                                    onClick = { onDelete(bm.id) },
                                    modifier = Modifier
                                        .size(28.dp)
                                        .clip(CircleShape)
                                        .background(Color.Black.copy(alpha = 0.26f)),
                                ) {
                                    Icon(
                                        Icons.Rounded.DeleteOutline,
                                        contentDescription = "Remove bookmark",
                                        tint = Color.White,
                                        modifier = Modifier.size(16.dp),
                                    )
                                }
                            }

                            Box(
                                modifier = Modifier
                                    .align(Alignment.CenterHorizontally)
                                    .size(78.dp)
                                    .clip(RoundedCornerShape(22.dp))
                                    .background(Color.White.copy(alpha = 0.20f))
                                    .border(1.dp, Color.White.copy(alpha = 0.30f), RoundedCornerShape(22.dp)),
                                contentAlignment = Alignment.Center,
                            ) {
                                Text(
                                    text = host.firstOrNull()?.uppercaseChar()?.toString() ?: "L",
                                    color = Color.White,
                                    fontSize = 34.sp,
                                    fontWeight = FontWeight.ExtraBold,
                                )
                            }

                            Column(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clip(RoundedCornerShape(16.dp))
                                    .background(Color.Black.copy(alpha = 0.28f))
                                    .padding(12.dp),
                                verticalArrangement = Arrangement.spacedBy(3.dp),
                            ) {
                                Text(
                                    text = bm.title.ifBlank { host },
                                    color = Color.White,
                                    fontSize = 15.sp,
                                    fontWeight = FontWeight.Bold,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    text = bm.url.removePrefix("https://").removePrefix("http://"),
                                    color = Color.White.copy(alpha = 0.80f),
                                    fontSize = 11.sp,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Spacer(Modifier.height(4.dp))
                                HorizontalDivider(color = Color.White.copy(alpha = 0.16f))
                                Spacer(Modifier.height(2.dp))
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                ) {
                                    Text("Saved", color = Color.White.copy(alpha = 0.72f), fontSize = 10.sp)
                                    Text(formatRelativeTime(bm.createdAt), color = Color.White, fontSize = 10.sp)
                                }
                                Row(
                                    modifier = Modifier.fillMaxWidth(),
                                    horizontalArrangement = Arrangement.SpaceBetween,
                                ) {
                                    Text("Last visit", color = Color.White.copy(alpha = 0.72f), fontSize = 10.sp)
                                    Text(
                                        bm.lastVisited?.let(::formatRelativeTime) ?: "Not yet",
                                        color = Color.White,
                                        fontSize = 10.sp,
                                    )
                                }
                            }
                        }
                    }
                }
            }

            Spacer(Modifier.weight(1f))
            Text(
                text = "Swipe to browse · Tap a card to open",
                color = colors.muted,
                fontSize = 12.sp,
            )
        }
    }
}

fun formatRelativeTime(epochSecs: Long): String {
    if (epochSecs <= 0L) return "Never"
    val nowSecs = System.currentTimeMillis() / 1000L
    val diff = (nowSecs - epochSecs).coerceAtLeast(0L)
    return when {
        diff < 60L -> "Just now"
        diff < 3600L -> "${diff / 60L}m ago"
        diff < 86400L -> "${diff / 3600L}h ago"
        diff < 86400L * 7L -> "${diff / 86400L}d ago"
        else -> SimpleDateFormat("MMM d, yyyy", Locale.getDefault()).format(Date(epochSecs * 1000L))
    }
}
