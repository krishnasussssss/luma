package com.lumen.browser.data

const val INTERNAL_NEWTAB_URL = "lumen://newtab"

enum class ThemePreference(val key: String, val label: String) {
    SYSTEM("system", "System"),
    LIGHT("light", "Light"),
    DARK("dark", "Dark");

    companion object {
        fun fromKey(key: String?): ThemePreference =
            entries.firstOrNull { it.key == key } ?: SYSTEM
    }
}

enum class SearchEngine(val key: String, val label: String, val template: String) {
    DUCK_DUCK_GO("duck_duck_go", "DuckDuckGo", "https://duckduckgo.com/?q="),
    GOOGLE("google", "Google", "https://www.google.com/search?q="),
    BRAVE("brave", "Brave", "https://search.brave.com/search?q="),
    BING("bing", "Bing", "https://www.bing.com/search?q=");

    companion object {
        fun fromKey(key: String?): SearchEngine =
            entries.firstOrNull { it.key == key } ?: DUCK_DUCK_GO
    }
}

val GROUP_COLOR_PALETTE: List<Long> = listOf(
    0xFF3B82F6, // Blue
    0xFF8B5CF6, // Purple
    0xFFEC4899, // Pink
    0xFFEF4444, // Red
    0xFFF59E0B, // Amber
    0xFF10B981, // Green
    0xFF06B6D4, // Cyan
    0xFF64748B, // Slate
)

data class TabGroup(
    val id: Long,
    val name: String,
    val colorHex: Long,
    val collapsed: Boolean = false,
)

data class TabState(
    val id: Long,
    val url: String = INTERNAL_NEWTAB_URL,
    val title: String = "New Tab",
    val isLoading: Boolean = false,
    val progress: Int = 0,
    val canGoBack: Boolean = false,
    val canGoForward: Boolean = false,
    val isDesktopSite: Boolean = false,
    val isPrivate: Boolean = false,
    val blockedCount: Int = 0,
    val groupId: Long? = null,
    val isPinned: Boolean = false,
    val zoomPct: Int = 100,
) {
    val isNewTab: Boolean get() = url.isBlank() || url == INTERNAL_NEWTAB_URL
    val isSecure: Boolean get() = url.startsWith("https://", ignoreCase = true)
}

data class HistoryEntry(
    val id: Long,
    val url: String,
    val title: String,
    val visitCount: Int,
    val lastVisited: Long,
)

data class BookmarkEntry(
    val id: Long,
    val url: String,
    val title: String,
    val createdAt: Long,
    val lastVisited: Long?,
)

data class DownloadEntry(
    val id: Long,
    val filename: String,
    val url: String,
    val mimeType: String,
    val createdAt: Long,
)

data class SuggestionItem(
    val kind: String,
    val title: String,
    val subtitle: String,
    val target: String,
)
