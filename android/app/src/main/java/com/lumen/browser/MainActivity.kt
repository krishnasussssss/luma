package com.lumen.browser

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.lumen.browser.ui.LumenApp

class MainActivity : ComponentActivity() {
    private var pendingFileCallback: ValueCallback<Array<Uri>>? = null

    private val filePickerLauncher =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            val cb = pendingFileCallback
            pendingFileCallback = null
            if (cb == null) return@registerForActivityResult
            val uris = WebChromeClient.FileChooserParams.parseResult(result.resultCode, result.data)
            cb.onReceiveValue(uris)
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        val initialUrl = intent?.takeIf { it.action == Intent.ACTION_VIEW }?.dataString
            ?.takeIf { it.startsWith("http://") || it.startsWith("https://") }

        setContent {
            LumenApp(
                initialUrl = initialUrl,
                onFileChooser = { callback, params ->
                    pendingFileCallback?.onReceiveValue(null)
                    pendingFileCallback = callback
                    try {
                        filePickerLauncher.launch(params.createIntent())
                        true
                    } catch (_: Exception) {
                        pendingFileCallback = null
                        false
                    }
                },
                onSetFullscreen = { fullscreen ->
                    val controller = WindowCompat.getInsetsController(window, window.decorView)
                    controller.systemBarsBehavior =
                        WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                    if (fullscreen) {
                        controller.hide(WindowInsetsCompat.Type.systemBars())
                    } else {
                        controller.show(WindowInsetsCompat.Type.systemBars())
                    }
                },
                onExitApp = { finish() },
            )
        }
    }
}
