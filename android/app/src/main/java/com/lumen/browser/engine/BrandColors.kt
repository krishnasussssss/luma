package com.lumen.browser.engine

import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color

object BrandColors {
    private val map: List<Pair<String, Pair<Long, Long>>> = listOf(
        "youtube.com" to (0xFFE62117L to 0xFF7A0D0DL),
        "youtu.be" to (0xFFE62117L to 0xFF7A0D0DL),
        "mail.google.com" to (0xFFEA4335L to 0xFF96221AL),
        "google." to (0xFF4285F4L to 0xFF1A4BA8L),
        "github.com" to (0xFF2D333BL to 0xFF12151AL),
        "reddit.com" to (0xFFFF4500L to 0xFF9E2600L),
        "twitter.com" to (0xFF1D9BF0L to 0xFF0C4F82L),
        "x.com" to (0xFF272C33L to 0xFF0D1014L),
        "instagram.com" to (0xFFD62976L to 0xFF6A2B9BL),
        "discord.com" to (0xFF5865F2L to 0xFF2C3591L),
        "spotify.com" to (0xFF1DB954L to 0xFF0E612BL),
        "netflix.com" to (0xFFE50914L to 0xFF6E050BL),
        "twitch.tv" to (0xFF9146FFL to 0xFF461E8CL),
        "linkedin.com" to (0xFF0A66C2L to 0xFF063569L),
        "amazon." to (0xFFF59E0BL to 0xFF9A4E04L),
        "wikipedia.org" to (0xFF3B5998L to 0xFF1F2E4DL),
        "figma.com" to (0xFFA259FFL to 0xFF3A1F66L),
        "notion.so" to (0xFF37352FL to 0xFF191917L),
        "stackoverflow.com" to (0xFFF48024L to 0xFF994508L),
        "developer.mozilla.org" to (0xFF1B6EF3L to 0xFF0C2D6BL),
        "rust-lang.org" to (0xFFCE422BL to 0xFF6B1F13L),
        "vercel.com" to (0xFF2A2A2EL to 0xFF0E0E10L),
        "linear.app" to (0xFF5E6AD2L to 0xFF282F6EL),
        "openai.com" to (0xFF10A37FL to 0xFF074F3EL),
        "chatgpt.com" to (0xFF10A37FL to 0xFF074F3EL),
        "claude.ai" to (0xFFD97757L to 0xFF7A3923L),
        "apple.com" to (0xFF3A3A3EL to 0xFF18181AL),
        "microsoft.com" to (0xFF00A4EFL to 0xFF005582L),
        "steampowered.com" to (0xFF1B4E73L to 0xFF0E1D2BL),
        "duckduckgo.com" to (0xFFDE5833L to 0xFF7F2A14L),
        "whatsapp.com" to (0xFF25D366L to 0xFF0D6E33L),
        "telegram.org" to (0xFF26A5E4L to 0xFF10557AL),
        "slack.com" to (0xFF611F69L to 0xFF2F0E33L),
        "crates.io" to (0xFFC99B3BL to 0xFF6B4E14L),
    )

    fun gradientForHost(host: String): Brush {
        val norm = host.lowercase().removePrefix("www.")
        val pair = map.firstOrNull { (needle, _) ->
            norm == needle || norm.contains(needle)
        }?.second ?: (0xFF334155L to 0xFF0F172AL)
        return Brush.linearGradient(
            colors = listOf(Color(pair.first), Color(pair.second)),
        )
    }
}
