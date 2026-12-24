package com.lumen.browser.engine

object YouTubeShield {
    private val hosts = listOf("youtube.com", "m.youtube.com", "music.youtube.com", "youtu.be")

    fun isYouTubeHost(host: String): Boolean {
        val norm = host.lowercase().removePrefix("www.")
        return hosts.any { norm == it || norm.endsWith(".$it") }
    }

    const val INJECT_JS: String = """
        (function() {
          if (window.__lumenAndroidYt) return;
          window.__lumenAndroidYt = true;
          var style = document.createElement('style');
          style.textContent = [
            'ytm-promoted-sparkles-web-renderer',
            'ytm-promoted-video-renderer',
            'ytd-ad-slot-renderer',
            'ytd-banner-promo-renderer',
            'ytd-companion-slot-renderer',
            'ytd-display-ad-renderer',
            'ytd-in-feed-ad-layout-renderer',
            'ytd-promoted-sparkles-web-renderer',
            '.video-ads',
            '.ytp-ad-module',
            '.ytp-ad-overlay-container'
          ].join(',') + ' { display: none !important; }';
          (document.head || document.documentElement).appendChild(style);

          function checkAds() {
            var player = document.querySelector('.html5-video-player');
            var video = document.querySelector('video');
            if (player && player.classList.contains('ad-showing') && video) {
              video.muted = true;
              if (isFinite(video.duration) && video.duration > 0) {
                video.currentTime = video.duration;
              }
            }
            var skip = document.querySelector('.ytp-skip-ad-button, .ytp-ad-skip-button, .ytp-ad-skip-button-modern');
            if (skip) { skip.click(); }
          }
          var obs = new MutationObserver(checkAds);
          obs.observe(document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ['class'] });
          checkAds();
        })();
    """
}
