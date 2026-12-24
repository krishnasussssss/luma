package com.lumen.browser.data

import android.content.Context
import android.net.Uri
import java.net.URLEncoder

data class BrowserSettings(
    val searchEngine: SearchEngine = SearchEngine.DUCK_DUCK_GO,
    val theme: ThemePreference = ThemePreference.SYSTEM,
    val adblockEnabled: Boolean = true,
    val blockPopups: Boolean = false,
    val restoreSession: Boolean = true,
    val onlineSuggestions: Boolean = false,
    val defaultDesktopMode: Boolean = false,
)

class SettingsStore(context: Context) {
    private val prefs = context.getSharedPreferences("lumen_settings", Context.MODE_PRIVATE)

    fun load(): BrowserSettings = BrowserSettings(
        searchEngine = SearchEngine.fromKey(prefs.getString("search_engine", null)),
        theme = ThemePreference.fromKey(prefs.getString("theme", null)),
        adblockEnabled = prefs.getBoolean("adblock_enabled", true),
        blockPopups = prefs.getBoolean("block_popups", false),
        restoreSession = prefs.getBoolean("restore_session", true),
        onlineSuggestions = prefs.getBoolean("online_suggestions", false),
        defaultDesktopMode = prefs.getBoolean("default_desktop_mode", false),
    )

    fun save(settings: BrowserSettings) {
        prefs.edit()
            .putString("search_engine", settings.searchEngine.key)
            .putString("theme", settings.theme.key)
            .putBoolean("adblock_enabled", settings.adblockEnabled)
            .putBoolean("block_popups", settings.blockPopups)
            .putBoolean("restore_session", settings.restoreSession)
            .putBoolean("online_suggestions", settings.onlineSuggestions)
            .putBoolean("default_desktop_mode", settings.defaultDesktopMode)
            .apply()
    }

    fun getDisabledShieldHosts(): Set<String> =
        prefs.getStringSet("shield_disabled_hosts", emptySet())?.toSet() ?: emptySet()

    fun setHostShieldEnabled(host: String, enabled: Boolean) {
        val norm = host.lowercase().removePrefix("www.")
        val current = getDisabledShieldHosts().toMutableSet()
        if (enabled) current.remove(norm) else current.add(norm)
        prefs.edit().putStringSet("shield_disabled_hosts", current).apply()
    }

    fun saveLastSession(urls: List<String>) {
        val safe = urls.filter { it.startsWith("http://") || it.startsWith("https://") }.take(20)
        prefs.edit().putString("last_session_urls", safe.joinToString("\n")).apply()
    }

    fun loadLastSession(): List<String> =
        prefs.getString("last_session_urls", "")
            .orEmpty()
            .lineSequence()
            .map { it.trim() }
            .filter { it.startsWith("http://") || it.startsWith("https://") }
            .toList()
}

fun resolveOmniboxInput(raw: String, engine: SearchEngine): String {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return INTERNAL_NEWTAB_URL
    val lower = trimmed.lowercase()
    if (lower == "lumen://newtab" || lower == INTERNAL_NEWTAB_URL) return INTERNAL_NEWTAB_URL
    if (lower.startsWith("javascript:") || lower.startsWith("vbscript:")) return INTERNAL_NEWTAB_URL
    if (lower.startsWith("http://") || lower.startsWith("https://")) return trimmed
    if (!trimmed.any { it.isWhitespace() } && trimmed.contains('.') && !trimmed.startsWith('.')) {
        val host = trimmed.substringBefore('/').substringBefore('?').substringBefore(':')
        if (host.matches(Regex("^[a-zA-Z0-9.-]+$")) && host.substringAfterLast('.').length >= 2) {
            return "https://$trimmed"
        }
    }
    return engine.template + URLEncoder.encode(trimmed, "UTF-8")
}

fun extractHost(url: String): String {
    return try {
        Uri.parse(url).host.orEmpty().lowercase().removePrefix("www.")
    } catch (_: Exception) {
        ""
    }
}
