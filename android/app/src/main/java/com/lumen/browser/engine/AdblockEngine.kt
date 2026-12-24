package com.lumen.browser.engine

import android.net.Uri
import android.webkit.WebResourceResponse
import com.lumen.browser.data.SettingsStore
import java.io.ByteArrayInputStream

class AdblockEngine(private val settingsStore: SettingsStore) {
    @Volatile
    var globalEnabled: Boolean = settingsStore.load().adblockEnabled

    private val blockedHosts = setOf(
        "doubleclick.net",
        "googlesyndication.com",
        "googleadservices.com",
        "adservice.google.com",
        "pagead2.googlesyndication.com",
        "tpc.googlesyndication.com",
        "google-analytics.com",
        "googletagmanager.com",
        "adnxs.com",
        "adsrvr.org",
        "criteo.com",
        "criteo.net",
        "taboola.com",
        "outbrain.com",
        "pubmatic.com",
        "rubiconproject.com",
        "openx.net",
        "scorecardresearch.com",
        "quantserve.com",
        "zedo.com",
        "popads.net",
        "popcash.net",
        "propellerads.com",
        "mgid.com",
        "moatads.com",
        "amazon-adsystem.com",
        "facebook.net",
    )

    private val blockedSubstrings = listOf(
        "/pagead/",
        "/ads/pagead/",
        "/doubleclick/",
        "/adservice/",
        "/youtubei/v1/player/ad_break",
        "youtube.com/api/stats/ads",
        "youtube.com/ptracking",
        "&adformat=",
        "&ad_type=",
    )

    fun isEnabledForHost(pageHost: String): Boolean {
        if (!globalEnabled) return false
        val norm = pageHost.lowercase().removePrefix("www.")
        if (norm.isEmpty()) return true
        return norm !in settingsStore.getDisabledShieldHosts()
    }

    fun shouldBlock(requestUrl: String, pageHost: String): Boolean {
        if (!isEnabledForHost(pageHost)) return false
        val uri = try {
            Uri.parse(requestUrl)
        } catch (_: Exception) {
            return false
        }
        val reqHost = uri.host.orEmpty().lowercase()
        if (reqHost.isEmpty()) return false

        // Never break Google Mail / OAuth login or YouTube media streams.
        if (reqHost.endsWith("googlevideo.com") && YouTubeShield.isYouTubeHost(pageHost)) return false
        if (reqHost == "accounts.google.com" || reqHost == "mail.google.com") return false

        val hostBlocked = blockedHosts.any { bad ->
            reqHost == bad || reqHost.endsWith(".$bad")
        }
        if (hostBlocked) return true

        val lowerUrl = requestUrl.lowercase()
        return blockedSubstrings.any { lowerUrl.contains(it) }
    }

    fun emptyResponse(): WebResourceResponse =
        WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))
}
