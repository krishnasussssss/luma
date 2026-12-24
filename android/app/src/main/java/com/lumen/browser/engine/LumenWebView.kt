package com.lumen.browser.engine

import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Message
import android.view.View
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewFeature
import com.lumen.browser.data.extractHost

private const val DESKTOP_USER_AGENT =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"

class LumenWebViewCallbacks(
    val onPageStarted: (String) -> Unit,
    val onPageFinished: (String, String) -> Unit,
    val onProgressChanged: (Int) -> Unit,
    val onTitleChanged: (String) -> Unit,
    val onAdBlocked: () -> Unit,
    val onDownloadRequested: (url: String, userAgent: String, contentDisposition: String, mimeType: String) -> Unit,
    val onPopupRequested: (resultMsg: Message) -> Unit,
    val onShowCustomView: (View, WebChromeClient.CustomViewCallback) -> Unit,
    val onHideCustomView: () -> Unit,
    val onFileChooser: (ValueCallback<Array<Uri>>, WebChromeClient.FileChooserParams) -> Boolean,
    val onPermissionRequest: (PermissionRequest) -> Unit,
    val onGeolocationPrompt: (String, GeolocationPermissions.Callback) -> Unit,
    val onFocused: () -> Unit,
)

@SuppressLint("SetJavaScriptEnabled")
fun createLumenWebView(
    context: Context,
    adblock: AdblockEngine,
    isPrivate: Boolean,
    isDark: Boolean,
    isDesktopSite: Boolean,
    callbacks: LumenWebViewCallbacks,
): WebView {
    val wv = WebView(context)
    val defaultUa = wv.settings.userAgentString
    wv.tag = defaultUa
    wv.setLayerType(View.LAYER_TYPE_HARDWARE, null)
    wv.isFocusable = true
    wv.isFocusableInTouchMode = true

    wv.settings.apply {
        javaScriptEnabled = true
        domStorageEnabled = !isPrivate
        databaseEnabled = !isPrivate
        cacheMode = if (isPrivate) WebSettings.LOAD_NO_CACHE else WebSettings.LOAD_DEFAULT
        setSupportMultipleWindows(true)
        javaScriptCanOpenWindowsAutomatically = true
        loadWithOverviewMode = true
        useWideViewPort = true
        builtInZoomControls = true
        displayZoomControls = false
        setSupportZoom(true)
        mediaPlaybackRequiresUserGesture = false
        mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
        safeBrowsingEnabled = true
        allowFileAccess = false
        allowContentAccess = true
        userAgentString = if (isDesktopSite) DESKTOP_USER_AGENT else defaultUa
    }

    if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
        WebSettingsCompat.setAlgorithmicDarkeningAllowed(wv.settings, isDark)
    }

    val cookies = CookieManager.getInstance()
    cookies.setAcceptCookie(!isPrivate)
    cookies.setAcceptThirdPartyCookies(wv, !isPrivate)

    wv.setOnFocusChangeListener { _, hasFocus ->
        if (hasFocus) callbacks.onFocused()
    }
    wv.setOnTouchListener { _, _ ->
        callbacks.onFocused()
        false
    }

    wv.setDownloadListener { url, userAgent, contentDisposition, mimeType, _ ->
        callbacks.onDownloadRequested(url, userAgent, contentDisposition, mimeType)
    }

    wv.webViewClient = object : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val uri = request.url ?: return false
            val scheme = uri.scheme.orEmpty().lowercase()
            if (scheme == "http" || scheme == "https" || scheme == "about") {
                return false
            }
            if (scheme == "javascript" || scheme == "vbscript" || scheme == "file") {
                return true
            }
            return try {
                val intent = Intent(Intent.ACTION_VIEW, uri).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                context.startActivity(intent)
                true
            } catch (_: Exception) {
                true
            }
        }

        override fun shouldInterceptRequest(
            view: WebView,
            request: WebResourceRequest,
        ): WebResourceResponse? {
            if (request.isForMainFrame) return null
            val reqUrl = request.url?.toString().orEmpty()
            val pageHost = extractHost(request.requestHeaders["Referer"].orEmpty())
                .ifEmpty { extractHost(view.url.orEmpty()) }
            if (adblock.shouldBlock(reqUrl, pageHost)) {
                view.post { callbacks.onAdBlocked() }
                return adblock.emptyResponse()
            }
            return null
        }

        override fun onPageStarted(view: WebView, url: String?, favicon: android.graphics.Bitmap?) {
            super.onPageStarted(view, url, favicon)
            if (!url.isNullOrBlank()) {
                callbacks.onPageStarted(url)
            }
        }

        override fun onPageFinished(view: WebView, url: String?) {
            super.onPageFinished(view, url)
            val finalUrl = url.orEmpty()
            val host = extractHost(finalUrl)
            if (YouTubeShield.isYouTubeHost(host) && adblock.isEnabledForHost(host)) {
                view.evaluateJavascript(YouTubeShield.INJECT_JS, null)
            }
            callbacks.onPageFinished(finalUrl, view.title.orEmpty())
        }
    }

    wv.webChromeClient = object : WebChromeClient() {
        override fun onProgressChanged(view: WebView?, newProgress: Int) {
            callbacks.onProgressChanged(newProgress)
        }

        override fun onReceivedTitle(view: WebView?, title: String?) {
            if (!title.isNullOrBlank()) callbacks.onTitleChanged(title)
        }

        override fun onCreateWindow(
            view: WebView?,
            isDialog: Boolean,
            isUserGesture: Boolean,
            resultMsg: Message?,
        ): Boolean {
            if (resultMsg == null) return false
            callbacks.onPopupRequested(resultMsg)
            return true
        }

        override fun onShowCustomView(view: View?, callback: CustomViewCallback?) {
            if (view != null && callback != null) {
                callbacks.onShowCustomView(view, callback)
            }
        }

        override fun onHideCustomView() {
            callbacks.onHideCustomView()
        }

        override fun onShowFileChooser(
            webView: WebView?,
            filePathCallback: ValueCallback<Array<Uri>>?,
            fileChooserParams: FileChooserParams?,
        ): Boolean {
            if (filePathCallback == null || fileChooserParams == null) return false
            return callbacks.onFileChooser(filePathCallback, fileChooserParams)
        }

        override fun onPermissionRequest(request: PermissionRequest?) {
            if (request != null) callbacks.onPermissionRequest(request)
        }

        override fun onGeolocationPermissionsShowPrompt(
            origin: String?,
            callback: GeolocationPermissions.Callback?,
        ) {
            if (origin != null && callback != null) {
                callbacks.onGeolocationPrompt(origin, callback)
            }
        }
    }

    return wv
}

fun applyDesktopMode(webView: WebView, enabled: Boolean) {
    val defaultUa = webView.tag as? String ?: webView.settings.userAgentString
    webView.settings.userAgentString = if (enabled) DESKTOP_USER_AGENT else defaultUa
    webView.reload()
}

fun applyAlgorithmicDarkening(webView: WebView, isDark: Boolean) {
    if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
        WebSettingsCompat.setAlgorithmicDarkeningAllowed(webView.settings, isDark)
    }
}
