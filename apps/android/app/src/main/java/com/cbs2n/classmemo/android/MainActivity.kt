package com.cbs2n.classmemo.android

import android.os.Bundle
import android.view.MotionEvent
import android.view.View
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AppCompatActivity
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.core.view.isVisible
import com.cbs2n.classmemo.android.core.AppConfig
import com.cbs2n.classmemo.android.core.ExternalLinkHandler
import com.cbs2n.classmemo.android.core.FileChooserHandler
import com.cbs2n.classmemo.android.databinding.ActivityMainBinding
import com.cbs2n.classmemo.android.download.DownloadHandler
import com.cbs2n.classmemo.android.update.UpdateChecker
import com.cbs2n.classmemo.android.web.WebAppController

class MainActivity : AppCompatActivity(), WebAppController.Listener {
    private lateinit var binding: ActivityMainBinding
    private lateinit var controller: WebAppController
    private lateinit var updateChecker: UpdateChecker

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val config = AppConfig.production()
        updateChecker = UpdateChecker(this, config)
        val fileChooser = FileChooserHandler(this)
        val downloads = DownloadHandler(this, config)
        val externalLinks = ExternalLinkHandler(this)

        binding = ActivityMainBinding.inflate(layoutInflater)
        setContentView(binding.root)
        applySystemBars()

        controller = WebAppController(
            context = this,
            webView = binding.webView,
            config = config,
            fileChooser = fileChooser,
            downloads = downloads,
            externalLinks = externalLinks,
            listener = this,
        )

        binding.refreshLayout.setColorSchemeColors(getColor(R.color.brand))
        binding.refreshLayout.setProgressBackgroundColorSchemeColor(getColor(R.color.app_background))
        binding.refreshLayout.setOnRefreshListener { controller.reload() }
        binding.refreshLayout.setOnChildScrollUpCallback { _, _ -> controller.canScrollUp() }

        binding.retryButton.setOnClickListener {
            showLoading()
            controller.loadHome()
        }

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (controller.canGoBack()) controller.goBack() else {
                    isEnabled = false
                    onBackPressedDispatcher.onBackPressed()
                }
            }
        })

        val restored = controller.restoreState(savedInstanceState?.getBundle(KEY_WEB_STATE))
        if (!restored) controller.loadHome()
    }

    override fun dispatchTouchEvent(ev: MotionEvent): Boolean {
        if (::controller.isInitialized) {
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> controller.beginScrollGesture(ev.x, ev.y)
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> controller.endScrollGesture()
            }
        }
        return super.dispatchTouchEvent(ev)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        val state = Bundle()
        controller.saveState(state)
        outState.putBundle(KEY_WEB_STATE, state)
    }

    override fun onResume() {
        super.onResume()
        if (::controller.isInitialized) controller.resume()
        // 首次启动时 WebView 初始化、页面加载和更新检查一起抢资源，
        // 低端机会出现「第一次闪退、第二次正常」。把更新检查推迟到页面稳定后。
        binding.root.postDelayed({
            if (!isFinishing && !isDestroyed && ::updateChecker.isInitialized) {
                runCatching { updateChecker.check() }
            }
        }, 2500)
    }

    override fun onPause() {
        if (::controller.isInitialized) controller.pause()
        super.onPause()
    }

    override fun onDestroy() {
        if (::controller.isInitialized) controller.destroy()
        super.onDestroy()
    }

    override fun onPageStarted() {
        showLoading()
    }

    override fun onProgress(percent: Int) {
        binding.progressBar.progress = percent
        binding.progressBar.isVisible = percent in 1..99
    }

    override fun onPageReady() {
        binding.progressBar.isVisible = false
        binding.refreshLayout.isRefreshing = false
        binding.offlinePanel.isVisible = false
    }

    override fun onLoadError(message: String) {
        binding.progressBar.isVisible = false
        binding.refreshLayout.isRefreshing = false
        binding.offlineMessage.text = message.ifBlank { getString(R.string.offline_default_reason) }
        binding.offlineServer.text = getString(R.string.offline_server, AppConfig.production().baseUrl)
        binding.offlinePanel.isVisible = true
    }

    override fun onSecurityError(message: String) {
        onLoadError(message)
    }

    private fun showLoading() {
        binding.offlinePanel.isVisible = false
        binding.progressBar.isVisible = true
        binding.progressBar.progress = 0
    }

    private fun applySystemBars() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, binding.root).apply {
            isAppearanceLightStatusBars = true
            isAppearanceLightNavigationBars = true
        }
        ViewCompat.setOnApplyWindowInsetsListener(binding.root) { view, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars())
            view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
            ViewCompat.setOnApplyWindowInsetsListener(view, null)
            insets
        }
    }

    private companion object {
        const val KEY_WEB_STATE = "web_view_state"
    }
}
