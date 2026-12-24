package com.lumen.browser.ui

import android.app.DownloadManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Environment
import android.os.Message
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.PermissionRequest
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.Add
import androidx.compose.material.icons.rounded.ArrowBack
import androidx.compose.material.icons.rounded.ArrowForward
import androidx.compose.material.icons.rounded.Bookmark
import androidx.compose.material.icons.rounded.Close
import androidx.compose.material.icons.rounded.Lock
import androidx.compose.material.icons.rounded.MoreVert
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Search
import androidx.compose.material.icons.rounded.VerticalSplit
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.swiperefreshlayout.widget.SwipeRefreshLayout
import com.lumen.browser.data.BookmarkEntry
import com.lumen.browser.data.BrowserSettings
import com.lumen.browser.data.DownloadEntry
import com.lumen.browser.data.HistoryEntry
import com.lumen.browser.data.INTERNAL_NEWTAB_URL
import com.lumen.browser.data.LumenDatabase
import com.lumen.browser.data.SettingsStore
import com.lumen.browser.data.SuggestionItem
import com.lumen.browser.data.TabGroup
import com.lumen.browser.data.TabState
import com.lumen.browser.data.extractHost
import com.lumen.browser.data.resolveOmniboxInput
import com.lumen.browser.engine.AdblockEngine
import com.lumen.browser.engine.LumenWebViewCallbacks
import com.lumen.browser.engine.applyAlgorithmicDarkening
import com.lumen.browser.engine.applyDesktopMode
import com.lumen.browser.engine.createLumenWebView
import com.lumen.browser.theme.LocalLumenColors
import com.lumen.browser.theme.LumenTheme

@Composable
fun LumenApp(
    initialUrl: String?,
    onFileChooser: (ValueCallback<Array<Uri>>, WebChromeClient.FileChooserParams) -> Boolean,
    onSetFullscreen: (Boolean) -> Unit,
    onExitApp: () -> Unit,
) {
    val context = LocalContext.current
    val config = LocalConfiguration.current
    val isTablet = config.screenWidthDp >= 600 || config.smallestScreenWidthDp >= 600

    val db = remember { LumenDatabase(context) }
    val settingsStore = remember { SettingsStore(context) }
    val adblock = remember { AdblockEngine(settingsStore) }

    var settings by remember { mutableStateOf(settingsStore.load()) }
    val tabs = remember {
        val list = mutableStateListOf<TabState>()
        val restored = if (initialUrl == null && settings.restoreSession) {
            settingsStore.loadLastSession()
        } else {
            emptyList()
        }
        if (initialUrl != null) {
            list.add(TabState(id = 1L, url = initialUrl, isDesktopSite = settings.defaultDesktopMode))
        } else if (restored.isNotEmpty()) {
            restored.forEachIndexed { idx, u ->
                list.add(TabState(id = (idx + 1).toLong(), url = u, isDesktopSite = settings.defaultDesktopMode))
            }
        } else {
            list.add(TabState(id = 1L, isDesktopSite = settings.defaultDesktopMode))
        }
        list
    }
    var nextTabId by remember { mutableLongStateOf((tabs.maxOfOrNull { it.id } ?: 1L) + 1L) }
    var activeTabId by remember { mutableLongStateOf(tabs.first().id) }
    var splitPartnerId by remember { mutableStateOf<Long?>(null) }

    val groups = remember { mutableStateListOf<TabGroup>() }
    var nextGroupId by remember { mutableLongStateOf(1L) }
    val webViews = remember { mutableStateMapOf<Long, WebView>() }

    var showTabSwitcher by remember { mutableStateOf(false) }
    var showBookmarks by remember { mutableStateOf(false) }
    var showMenu by remember { mutableStateOf(false) }
    var showSettings by remember { mutableStateOf(false) }
    var showHistory by remember { mutableStateOf(false) }
    var showDownloads by remember { mutableStateOf(false) }
    var showFindBar by remember { mutableStateOf(false) }
    var findQuery by remember { mutableStateOf("") }

    var bookmarks by remember { mutableStateOf<List<BookmarkEntry>>(emptyList()) }
    var history by remember { mutableStateOf<List<HistoryEntry>>(emptyList()) }
    var downloads by remember { mutableStateOf<List<DownloadEntry>>(emptyList()) }

    var popupWebView by remember { mutableStateOf<WebView?>(null) }
    var fullscreenView by remember { mutableStateOf<View?>(null) }
    var fullscreenCallback by remember { mutableStateOf<WebChromeClient.CustomViewCallback?>(null) }

    val activeTab = tabs.firstOrNull { it.id == activeTabId } ?: tabs.first()
    var addressText by remember(activeTabId, activeTab.url) {
        mutableStateOf(if (activeTab.isNewTab) "" else activeTab.url)
    }
    var addressFocused by remember { mutableStateOf(false) }

    fun refreshBookmarks() { bookmarks = db.listBookmarks() }
    fun refreshHistory() { history = db.searchHistory("") }
    fun refreshDownloads() { downloads = db.listDownloads() }

    fun persistSession() {
        if (settings.restoreSession) {
            settingsStore.saveLastSession(tabs.filterNot { it.isPrivate }.map { it.url })
        }
    }

    fun updateTab(id: Long, transform: (TabState) -> TabState) {
        val idx = tabs.indexOfFirst { it.id == id }
        if (idx >= 0) tabs[idx] = transform(tabs[idx])
    }

    fun ensureWebView(tab: TabState, isDark: Boolean): WebView {
        webViews[tab.id]?.let { return it }
        val wv = createLumenWebView(
            context = context,
            adblock = adblock,
            isPrivate = tab.isPrivate,
            isDark = isDark,
            isDesktopSite = tab.isDesktopSite,
            callbacks = LumenWebViewCallbacks(
                onPageStarted = { url ->
                    updateTab(tab.id) { it.copy(url = url, isLoading = true, progress = 10) }
                },
                onPageFinished = { url, title ->
                    val current = webViews[tab.id]
                    updateTab(tab.id) {
                        it.copy(
                            url = url.ifBlank { it.url },
                            title = title.ifBlank { extractHost(url).ifEmpty { "Tab" } },
                            isLoading = false,
                            progress = 100,
                            canGoBack = current?.canGoBack() ?: false,
                            canGoForward = current?.canGoForward() ?: false,
                        )
                    }
                    if (!tab.isPrivate) {
                        db.recordVisit(url, title)
                        persistSession()
                    }
                },
                onProgressChanged = { p ->
                    updateTab(tab.id) { it.copy(progress = p, isLoading = p < 100) }
                },
                onTitleChanged = { title ->
                    updateTab(tab.id) { it.copy(title = title) }
                },
                onAdBlocked = {
                    updateTab(tab.id) { it.copy(blockedCount = it.blockedCount + 1) }
                },
                onDownloadRequested = { url, userAgent, contentDisposition, mimeType ->
                    try {
                        val filename = URLUtil.guessFileName(url, contentDisposition, mimeType)
                        val req = DownloadManager.Request(Uri.parse(url)).apply {
                            setMimeType(mimeType)
                            addRequestHeader("User-Agent", userAgent)
                            val cookies = CookieManager.getInstance().getCookie(url)
                            if (!cookies.isNullOrBlank()) addRequestHeader("Cookie", cookies)
                            setTitle(filename)
                            setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                            setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, filename)
                        }
                        val dm = context.getSystemService(Context.DOWNLOAD_SERVICE) as DownloadManager
                        dm.enqueue(req)
                        db.recordDownload(filename, url, mimeType)
                        Toast.makeText(context, "Downloading $filename", Toast.LENGTH_SHORT).show()
                    } catch (_: Exception) {
                        Toast.makeText(context, "Could not start download", Toast.LENGTH_SHORT).show()
                    }
                },
                onPopupRequested = { resultMsg ->
                    val transport = resultMsg.obj as? WebView.WebViewTransport ?: return@LumenWebViewCallbacks
                    val pop = createLumenWebView(
                        context = context,
                        adblock = adblock,
                        isPrivate = tab.isPrivate,
                        isDark = isDark,
                        isDesktopSite = tab.isDesktopSite,
                        callbacks = LumenWebViewCallbacks(
                            onPageStarted = {},
                            onPageFinished = { _, _ -> },
                            onProgressChanged = {},
                            onTitleChanged = {},
                            onAdBlocked = {},
                            onDownloadRequested = { _, _, _, _ -> },
                            onPopupRequested = {},
                            onShowCustomView = { _, _ -> },
                            onHideCustomView = {},
                            onFileChooser = onFileChooser,
                            onPermissionRequest = { it.grant(it.resources) },
                            onGeolocationPrompt = { o, cb -> cb.invoke(o, true, false) },
                            onFocused = {},
                        ),
                    )
                    popupWebView = pop
                    transport.webView = pop
                    resultMsg.sendToTarget()
                },
                onShowCustomView = { view, cb ->
                    fullscreenView = view
                    fullscreenCallback = cb
                    onSetFullscreen(true)
                },
                onHideCustomView = {
                    fullscreenView = null
                    fullscreenCallback?.onCustomViewHidden()
                    fullscreenCallback = null
                    onSetFullscreen(false)
                },
                onFileChooser = onFileChooser,
                onPermissionRequest = { req -> req.grant(req.resources) },
                onGeolocationPrompt = { origin, cb -> cb.invoke(origin, true, false) },
                onFocused = {
                    if (splitPartnerId != null && activeTabId != tab.id) {
                        activeTabId = tab.id
                    }
                },
            ),
        )
        if (!tab.isNewTab) wv.loadUrl(tab.url)
        webViews[tab.id] = wv
        return wv
    }

    fun navigate(rawInput: String) {
        val target = resolveOmniboxInput(rawInput, settings.searchEngine)
        updateTab(activeTab.id) {
            it.copy(
                url = target,
                title = if (target == INTERNAL_NEWTAB_URL) "New Tab" else extractHost(target).ifEmpty { target },
                isLoading = target != INTERNAL_NEWTAB_URL,
                blockedCount = 0,
            )
        }
        addressFocused = false
        if (target != INTERNAL_NEWTAB_URL) {
            webViews[activeTab.id]?.loadUrl(target)
        }
    }

    fun newTab(isPrivate: Boolean, url: String = INTERNAL_NEWTAB_URL) {
        val id = nextTabId++
        tabs.add(TabState(id = id, url = url, isPrivate = isPrivate, isDesktopSite = settings.defaultDesktopMode))
        activeTabId = id
        showTabSwitcher = false
    }

    fun closeTab(id: Long) {
        if (splitPartnerId == id || activeTabId == id && splitPartnerId != null) {
            splitPartnerId = null
        }
        webViews.remove(id)?.destroy()
        val idx = tabs.indexOfFirst { it.id == id }
        if (idx < 0) return
        if (tabs.size == 1) {
            val fresh = nextTabId++
            tabs[0] = TabState(id = fresh, isDesktopSite = settings.defaultDesktopMode)
            activeTabId = fresh
            return
        }
        tabs.removeAt(idx)
        if (activeTabId == id) {
            activeTabId = tabs[idx.coerceAtMost(tabs.lastIndex)].id
        }
        persistSession()
    }

    fun querySuggestions(q: String): List<SuggestionItem> {
        val out = mutableListOf<SuggestionItem>()
        val ql = q.trim().lowercase()
        db.searchHistory(q, 4).forEach {
            out.add(SuggestionItem("History", it.title, it.url, it.url))
        }
        db.listBookmarks()
            .filter { it.title.lowercase().contains(ql) || it.url.lowercase().contains(ql) }
            .take(3)
            .forEach { out.add(SuggestionItem("Bookmark", it.title, it.url, it.url)) }
        if (out.isEmpty()) {
            out.add(SuggestionItem("Search", q, "Search with ${settings.searchEngine.label}", q))
        }
        return out
    }

    LaunchedEffect(settings.adblockEnabled) {
        adblock.globalEnabled = settings.adblockEnabled
    }

    DisposableEffect(Unit) {
        onDispose {
            webViews.values.forEach { it.destroy() }
            webViews.clear()
        }
    }

    LumenTheme(preference = settings.theme, isPrivate = activeTab.isPrivate) {
        val colors = LocalLumenColors.current

        LaunchedEffect(colors.isDark) {
            webViews.values.forEach { applyAlgorithmicDarkening(it, colors.isDark) }
        }

        BackHandler {
            when {
                fullscreenView != null -> {
                    fullscreenView = null
                    fullscreenCallback?.onCustomViewHidden()
                    fullscreenCallback = null
                    onSetFullscreen(false)
                }
                popupWebView != null -> {
                    popupWebView?.destroy()
                    popupWebView = null
                }
                showBookmarks -> showBookmarks = false
                showFindBar -> {
                    showFindBar = false
                    webViews[activeTab.id]?.clearMatches()
                }
                showTabSwitcher -> showTabSwitcher = false
                webViews[activeTab.id]?.canGoBack() == true -> webViews[activeTab.id]?.goBack()
                else -> onExitApp()
            }
        }

        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(colors.bgWindow),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .statusBarsPadding()
                    .navigationBarsPadding()
                    .imePadding(),
            ) {
                // Tablet / Wide-Screen Top Unified Chrome + Scrollable Horizontal Tab Strip
                if (isTablet) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(colors.bgChrome),
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(42.dp)
                                .padding(horizontal = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Row(
                                modifier = Modifier
                                    .weight(1f)
                                    .horizontalScroll(rememberScrollState()),
                                horizontalArrangement = Arrangement.spacedBy(4.dp),
                            ) {
                                tabs.forEach { t ->
                                    val sel = t.id == activeTabId
                                    Row(
                                        modifier = Modifier
                                            .widthIn(min = 100.dp, max = 210.dp)
                                            .height(32.dp)
                                            .clip(RoundedCornerShape(9.dp))
                                            .background(if (sel) colors.surface else Color.Transparent)
                                            .clickable { activeTabId = t.id }
                                            .padding(horizontal = 10.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                                    ) {
                                        Text(
                                            text = t.title.ifBlank { "New Tab" },
                                            color = if (sel) colors.text else colors.muted,
                                            fontSize = 12.sp,
                                            fontWeight = if (sel) FontWeight.SemiBold else FontWeight.Medium,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.weight(1f, fill = false),
                                        )
                                        Icon(
                                            Icons.Rounded.Close,
                                            contentDescription = "Close",
                                            tint = colors.muted,
                                            modifier = Modifier
                                                .size(14.dp)
                                                .clickable { closeTab(t.id) },
                                        )
                                    }
                                }
                            }
                            IconButton(onClick = { newTab(false) }, modifier = Modifier.size(34.dp)) {
                                Icon(Icons.Rounded.Add, "New Tab", tint = colors.text)
                            }
                        }

                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .height(46.dp)
                                .padding(horizontal = 10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            IconButton(
                                onClick = { webViews[activeTab.id]?.goBack() },
                                enabled = activeTab.canGoBack,
                                modifier = Modifier.size(34.dp),
                            ) {
                                Icon(Icons.Rounded.ArrowBack, "Back", tint = if (activeTab.canGoBack) colors.text else colors.muted)
                            }
                            IconButton(
                                onClick = { webViews[activeTab.id]?.goForward() },
                                enabled = activeTab.canGoForward,
                                modifier = Modifier.size(34.dp),
                            ) {
                                Icon(Icons.Rounded.ArrowForward, "Forward", tint = if (activeTab.canGoForward) colors.text else colors.muted)
                            }
                            IconButton(
                                onClick = { webViews[activeTab.id]?.reload() },
                                modifier = Modifier.size(34.dp),
                            ) {
                                Icon(Icons.Rounded.Refresh, "Reload", tint = colors.text)
                            }
                            AddressPill(
                                value = addressText,
                                isSecure = activeTab.isSecure,
                                isNewTab = activeTab.isNewTab,
                                onValueChange = { addressText = it },
                                onFocusChange = { addressFocused = it },
                                onSubmit = { navigate(addressText) },
                                modifier = Modifier.weight(1f),
                            )
                            IconButton(
                                onClick = {
                                    splitPartnerId = if (splitPartnerId != null) {
                                        null
                                    } else {
                                        tabs.firstOrNull { it.id != activeTabId }?.id ?: run {
                                            val nid = nextTabId++
                                            tabs.add(TabState(id = nid, isDesktopSite = settings.defaultDesktopMode))
                                            nid
                                        }
                                    }
                                },
                                modifier = Modifier.size(34.dp),
                            ) {
                                Icon(
                                    Icons.Rounded.VerticalSplit,
                                    "Split View",
                                    tint = if (splitPartnerId != null) colors.accent else colors.text,
                                )
                            }
                            IconButton(
                                onClick = {
                                    refreshBookmarks()
                                    showBookmarks = true
                                },
                                modifier = Modifier.size(34.dp),
                            ) {
                                Icon(Icons.Rounded.Bookmark, "Bookmarks", tint = colors.text)
                            }
                            TabCountButton(tabs.size) { showTabSwitcher = true }
                            IconButton(onClick = { showMenu = true }, modifier = Modifier.size(34.dp)) {
                                Icon(Icons.Rounded.MoreVert, "Menu", tint = colors.text)
                            }
                        }
                        if (activeTab.isLoading) {
                            LinearProgressIndicator(
                                progress = { activeTab.progress / 100f },
                                modifier = Modifier.fillMaxWidth().height(2.dp),
                                color = colors.accent,
                            )
                        }
                        HorizontalDivider(color = colors.separator)
                    }
                }

                // Inline Find in Page bar
                if (showFindBar) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(colors.surface)
                            .padding(horizontal = 12.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        BasicTextField(
                            value = findQuery,
                            onValueChange = {
                                findQuery = it
                                webViews[activeTab.id]?.findAllAsync(it)
                            },
                            singleLine = true,
                            textStyle = TextStyle(color = colors.text, fontSize = 14.sp),
                            cursorBrush = SolidColor(colors.accent),
                            decorationBox = { inner ->
                                if (findQuery.isEmpty()) Text("Find in page…", color = colors.muted, fontSize = 14.sp)
                                inner()
                            },
                            modifier = Modifier.weight(1f),
                        )
                        IconButton(onClick = { webViews[activeTab.id]?.findNext(false) }, modifier = Modifier.size(30.dp)) {
                            Icon(Icons.Rounded.ArrowBack, "Prev", tint = colors.text, modifier = Modifier.size(18.dp))
                        }
                        IconButton(onClick = { webViews[activeTab.id]?.findNext(true) }, modifier = Modifier.size(30.dp)) {
                            Icon(Icons.Rounded.ArrowForward, "Next", tint = colors.text, modifier = Modifier.size(18.dp))
                        }
                        IconButton(
                            onClick = {
                                showFindBar = false
                                webViews[activeTab.id]?.clearMatches()
                            },
                            modifier = Modifier.size(30.dp),
                        ) {
                            Icon(Icons.Rounded.Close, "Close", tint = colors.text, modifier = Modifier.size(18.dp))
                        }
                    }
                }

                // Web Content Area (Single Pane on Phone, Optional Split View on Tablet)
                val partnerTab = if (isTablet) splitPartnerId?.let { pid -> tabs.firstOrNull { it.id == pid } } else null
                if (partnerTab != null && partnerTab.id != activeTab.id) {
                    Row(modifier = Modifier.weight(1f).fillMaxWidth()) {
                        PaneHost(
                            tab = activeTab,
                            isDark = colors.isDark,
                            ensureWebView = ::ensureWebView,
                            onSearch = ::navigate,
                            onQuerySuggestions = ::querySuggestions,
                            modifier = Modifier.weight(1f).fillMaxHeight(),
                        )
                        PaneHost(
                            tab = partnerTab,
                            isDark = colors.isDark,
                            ensureWebView = ::ensureWebView,
                            onSearch = { raw ->
                                val target = resolveOmniboxInput(raw, settings.searchEngine)
                                updateTab(partnerTab.id) { it.copy(url = target, isLoading = target != INTERNAL_NEWTAB_URL) }
                                if (target != INTERNAL_NEWTAB_URL) webViews[partnerTab.id]?.loadUrl(target)
                            },
                            onQuerySuggestions = ::querySuggestions,
                            modifier = Modifier.weight(1f).fillMaxHeight(),
                        )
                    }
                } else {
                    PaneHost(
                        tab = activeTab,
                        isDark = colors.isDark,
                        ensureWebView = ::ensureWebView,
                        onSearch = ::navigate,
                        onQuerySuggestions = ::querySuggestions,
                        modifier = Modifier.weight(1f).fillMaxWidth(),
                    )
                }

                // Compact Phone Bottom Navigation + Frosted Pill Omnibox
                if (!isTablet) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .background(colors.bgChrome),
                    ) {
                        HorizontalDivider(color = colors.separator)
                        if (activeTab.isLoading) {
                            LinearProgressIndicator(
                                progress = { activeTab.progress / 100f },
                                modifier = Modifier.fillMaxWidth().height(2.dp),
                                color = colors.accent,
                            )
                        }
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 10.dp, vertical = 8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            AddressPill(
                                value = addressText,
                                isSecure = activeTab.isSecure,
                                isNewTab = activeTab.isNewTab,
                                onValueChange = { addressText = it },
                                onFocusChange = { addressFocused = it },
                                onSubmit = { navigate(addressText) },
                                modifier = Modifier.weight(1f),
                            )
                            TabCountButton(tabs.size) { showTabSwitcher = true }
                            IconButton(
                                onClick = {
                                    refreshBookmarks()
                                    showBookmarks = true
                                },
                                modifier = Modifier.size(36.dp),
                            ) {
                                Icon(Icons.Rounded.Bookmark, "Bookmarks", tint = colors.text, modifier = Modifier.size(20.dp))
                            }
                            IconButton(onClick = { showMenu = true }, modifier = Modifier.size(36.dp)) {
                                Icon(Icons.Rounded.MoreVert, "Menu", tint = colors.text, modifier = Modifier.size(20.dp))
                            }
                        }
                    }
                }
            }

            // OAuth / Sign-Up Pop-Up Modal Window (keeps window.opener intact)
            popupWebView?.let { popWv ->
                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .background(Color.Black.copy(alpha = 0.55f))
                        .statusBarsPadding()
                        .navigationBarsPadding()
                        .padding(16.dp),
                ) {
                    Surface(
                        shape = RoundedCornerShape(18.dp),
                        color = colors.surface,
                        modifier = Modifier.fillMaxSize(),
                    ) {
                        Column(modifier = Modifier.fillMaxSize()) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = 12.dp, vertical = 6.dp),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text("Sign-In Window", color = colors.text, fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
                                IconButton(
                                    onClick = {
                                        popWv.destroy()
                                        popupWebView = null
                                    },
                                    modifier = Modifier.size(30.dp),
                                ) {
                                    Icon(Icons.Rounded.Close, "Close popup", tint = colors.text)
                                }
                            }
                            HorizontalDivider(color = colors.separator)
                            AndroidView(
                                factory = {
                                    (popWv.parent as? ViewGroup)?.removeView(popWv)
                                    popWv
                                },
                                modifier = Modifier.weight(1f).fillMaxWidth(),
                            )
                        }
                    }
                }
            }

            // Fullscreen HTML5 Video Host
            fullscreenView?.let { fsView ->
                AndroidView(
                    factory = {
                        (fsView.parent as? ViewGroup)?.removeView(fsView)
                        fsView
                    },
                    modifier = Modifier.fillMaxSize().background(Color.Black),
                )
            }

            // Tab Switcher Overlay
            AnimatedVisibility(visible = showTabSwitcher, enter = fadeIn(), exit = fadeOut()) {
                TabSwitcherSheet(
                    tabs = tabs,
                    groups = groups,
                    activeTabId = activeTabId,
                    isTablet = isTablet,
                    onSelectTab = { id ->
                        activeTabId = id
                        showTabSwitcher = false
                    },
                    onCloseTab = ::closeTab,
                    onNewTab = { priv -> newTab(priv) },
                    onCreateGroupForTab = { tid, name, color ->
                        val gid = nextGroupId++
                        groups.add(TabGroup(gid, name, color, false))
                        updateTab(tid) { it.copy(groupId = gid) }
                    },
                    onToggleGroupCollapsed = { gid ->
                        val gi = groups.indexOfFirst { it.id == gid }
                        if (gi >= 0) groups[gi] = groups[gi].copy(collapsed = !groups[gi].collapsed)
                    },
                    onRenameGroup = { gid, name ->
                        val gi = groups.indexOfFirst { it.id == gid }
                        if (gi >= 0) groups[gi] = groups[gi].copy(name = name)
                    },
                    onChangeGroupColor = { gid, hex ->
                        val gi = groups.indexOfFirst { it.id == gid }
                        if (gi >= 0) groups[gi] = groups[gi].copy(colorHex = hex)
                    },
                    onUngroup = { gid ->
                        groups.removeAll { it.id == gid }
                        for (i in tabs.indices) {
                            if (tabs[i].groupId == gid) tabs[i] = tabs[i].copy(groupId = null)
                        }
                    },
                    onDismiss = { showTabSwitcher = false },
                )
            }

            // Translucent 3D Bookmark Book Overlay
            AnimatedVisibility(visible = showBookmarks, enter = fadeIn(), exit = fadeOut()) {
                BookmarkBookOverlay(
                    bookmarks = bookmarks,
                    isTablet = isTablet,
                    onOpenUrl = { url ->
                        showBookmarks = false
                        navigate(url)
                    },
                    onDelete = { id ->
                        db.deleteBookmark(id)
                        refreshBookmarks()
                    },
                    onDismiss = { showBookmarks = false },
                )
            }
        }

        if (showMenu) {
            val host = extractHost(activeTab.url)
            MenuSheet(
                isBookmarked = db.isBookmarked(activeTab.url),
                isDesktopSite = activeTab.isDesktopSite,
                shieldEnabled = adblock.isEnabledForHost(host),
                blockedCount = activeTab.blockedCount,
                isTablet = isTablet,
                splitActive = splitPartnerId != null,
                onDismiss = { showMenu = false },
                onNewTab = { newTab(false) },
                onNewPrivateTab = { newTab(true) },
                onReload = { webViews[activeTab.id]?.reload() },
                onToggleBookmark = {
                    val saved = db.toggleBookmark(activeTab.url, activeTab.title)
                    refreshBookmarks()
                    Toast.makeText(context, if (saved) "Saved to Bookmark Book" else "Removed bookmark", Toast.LENGTH_SHORT).show()
                },
                onOpenBookmarks = {
                    refreshBookmarks()
                    showBookmarks = true
                },
                onOpenHistory = {
                    refreshHistory()
                    showHistory = true
                },
                onOpenDownloads = {
                    refreshDownloads()
                    showDownloads = true
                },
                onShare = {
                    if (!activeTab.isNewTab) {
                        val intent = Intent(Intent.ACTION_SEND).apply {
                            type = "text/plain"
                            putExtra(Intent.EXTRA_TEXT, activeTab.url)
                            putExtra(Intent.EXTRA_SUBJECT, activeTab.title)
                        }
                        context.startActivity(Intent.createChooser(intent, "Share page"))
                    }
                },
                onFindInPage = { showFindBar = true },
                onToggleDesktopSite = {
                    val next = !activeTab.isDesktopSite
                    updateTab(activeTab.id) { it.copy(isDesktopSite = next) }
                    webViews[activeTab.id]?.let { applyDesktopMode(it, next) }
                },
                onToggleSiteShield = {
                    val next = !adblock.isEnabledForHost(host)
                    settingsStore.setHostShieldEnabled(host, next)
                    webViews[activeTab.id]?.reload()
                },
                onToggleSplitView = {
                    splitPartnerId = if (splitPartnerId != null) null else tabs.firstOrNull { it.id != activeTabId }?.id
                },
                onOpenSettings = { showSettings = true },
            )
        }

        if (showSettings) {
            SettingsSheet(
                settings = settings,
                onUpdate = { next ->
                    settings = next
                    settingsStore.save(next)
                    adblock.globalEnabled = next.adblockEnabled
                },
                onClearData = {
                    db.clearHistory()
                    CookieManager.getInstance().removeAllCookies(null)
                    webViews.values.forEach { it.clearCache(true) }
                    refreshHistory()
                    Toast.makeText(context, "Browsing data cleared", Toast.LENGTH_SHORT).show()
                    showSettings = false
                },
                onDismiss = { showSettings = false },
            )
        }

        if (showHistory) {
            HistorySheet(
                items = history,
                onOpenUrl = { url ->
                    showHistory = false
                    navigate(url)
                },
                onDelete = { id ->
                    db.deleteHistoryEntry(id)
                    refreshHistory()
                },
                onClearAll = {
                    db.clearHistory()
                    refreshHistory()
                },
                onDismiss = { showHistory = false },
            )
        }

        if (showDownloads) {
            DownloadsSheet(
                items = downloads,
                onClearAll = {
                    db.clearDownloads()
                    refreshDownloads()
                },
                onDismiss = { showDownloads = false },
            )
        }
    }
}

@Composable
private fun PaneHost(
    tab: TabState,
    isDark: Boolean,
    ensureWebView: (TabState, Boolean) -> WebView,
    onSearch: (String) -> Unit,
    onQuerySuggestions: (String) -> List<SuggestionItem>,
    modifier: Modifier = Modifier,
) {
    if (tab.isNewTab) {
        NewTabView(
            isPrivate = tab.isPrivate,
            onSearch = onSearch,
            onQuerySuggestions = onQuerySuggestions,
            modifier = modifier,
        )
    } else {
        AndroidView(
            factory = { ctx ->
                val wv = ensureWebView(tab, isDark)
                (wv.parent as? ViewGroup)?.removeView(wv)
                SwipeRefreshLayout(ctx).apply {
                    addView(
                        wv,
                        ViewGroup.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT,
                            ViewGroup.LayoutParams.MATCH_PARENT,
                        ),
                    )
                    setOnRefreshListener {
                        wv.reload()
                        isRefreshing = false
                    }
                }
            },
            update = { swipe ->
                val wv = ensureWebView(tab, isDark)
                if (swipe.getChildAt(0) !== wv) {
                    swipe.removeAllViews()
                    (wv.parent as? ViewGroup)?.removeView(wv)
                    swipe.addView(
                        wv,
                        ViewGroup.LayoutParams(
                            ViewGroup.LayoutParams.MATCH_PARENT,
                            ViewGroup.LayoutParams.MATCH_PARENT,
                        ),
                    )
                }
            },
            modifier = modifier,
        )
    }
}

@Composable
private fun AddressPill(
    value: String,
    isSecure: Boolean,
    isNewTab: Boolean,
    onValueChange: (String) -> Unit,
    onFocusChange: (Boolean) -> Unit,
    onSubmit: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalLumenColors.current
    Row(
        modifier = modifier
            .height(38.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(colors.surface)
            .border(1.dp, colors.separator, RoundedCornerShape(12.dp))
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Icon(
            imageVector = if (!isNewTab && isSecure) Icons.Rounded.Lock else Icons.Rounded.Search,
            contentDescription = null,
            tint = if (!isNewTab && isSecure) colors.accent else colors.muted,
            modifier = Modifier.size(15.dp),
        )
        BasicTextField(
            value = value,
            onValueChange = onValueChange,
            singleLine = true,
            textStyle = TextStyle(color = colors.text, fontSize = 13.5.sp),
            cursorBrush = SolidColor(colors.accent),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go),
            keyboardActions = KeyboardActions(onGo = { onSubmit() }),
            decorationBox = { inner ->
                if (value.isEmpty()) {
                    Text("Search or enter URL", color = colors.muted, fontSize = 13.5.sp)
                }
                inner()
            },
            modifier = Modifier
                .weight(1f)
                .onFocusChanged { onFocusChange(it.isFocused) },
        )
    }
}

@Composable
private fun TabCountButton(count: Int, onClick: () -> Unit) {
    val colors = LocalLumenColors.current
    Box(
        modifier = Modifier
            .size(30.dp)
            .clip(RoundedCornerShape(8.dp))
            .border(1.6.dp, colors.text.copy(alpha = 0.78f), RoundedCornerShape(8.dp))
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = if (count > 99) "∞" else count.toString(),
            color = colors.text,
            fontSize = 11.5.sp,
            fontWeight = FontWeight.Bold,
        )
    }
}
