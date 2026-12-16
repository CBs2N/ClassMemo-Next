package com.cbs2n.classmemo.android

import android.os.Bundle
import android.view.MotionEvent
import android.widget.EditText
import android.widget.Toast
import androidx.activity.OnBackPressedCallback
import androidx.appcompat.app.AlertDialog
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
    // 首次填写地址时 Activity 已经进入 RESUMED，不能等到点击保存再注册结果回调。
    private val fileChooser = FileChooserHandler(this)
    private val downloads = DownloadHandler(this)
    private var config: AppConfig? = null

    private val updateCheckRunnable = Runnable {
        if (!isFinishing && !isDestroyed && ::updateChecker.isInitialized) {
            runCatching { updateChecker.check() }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityMainBinding.inflate(layoutInflater)
        setContentView(binding.root)
        applySystemBars()

        // 【P3-9】地址非法时必须把原因显示出来：
        // 旧实现只判断 "AppConfig.load() == null"，已保存的非法地址被静默吞掉，
        // 用户只会看到设置页重新弹出，却不知道自己的地址哪里不对。
        when (val loaded = AppConfig.load(this)) {
            is AppConfig.LoadResult.Ok ->
                startWebApp(loaded.config, savedInstanceState?.getBundle(KEY_WEB_STATE))
            is AppConfig.LoadResult.Missing ->
                showServerSetup(null, null)
            is AppConfig.LoadResult.Invalid ->
                showServerSetup(loaded.reason, loaded.raw)
        }
    }

    /**
     * 显示服务器地址设置面板。
     *
     * @param error 已有地址非法时的原因，直接显示给用户
     * @param raw 已保存的原始地址，回填到输入框里方便用户改
     */
    private fun showServerSetup(error: String?, raw: String?) {
        binding.refreshLayout.isVisible = false
        binding.offlinePanel.isVisible = false
        binding.progressBar.isVisible = false
        binding.serverSetupPanel.isVisible = true
        binding.serverSettingsButton.isVisible = false
        if (!raw.isNullOrBlank()) binding.serverAddressInput.setText(raw)
        // 【P3-9】把「为什么这个地址不能用」直接显示出来，
        // 否则用户只会看到设置页重新弹出，完全不知道要改哪里。
        if (!error.isNullOrBlank()) {
            binding.serverError.text = error
            binding.serverError.isVisible = true
        } else {
            binding.serverError.isVisible = false
        }
        binding.saveServerButton.setOnClickListener {
            binding.serverError.isVisible = false
            binding.saveServerButton.isEnabled = false
            try {
                val saved = AppConfig.save(this, binding.serverAddressInput.text.toString())
                binding.serverSetupPanel.isVisible = false
                startWebApp(saved, null)
                scheduleUpdateCheck()
            } catch (e: Exception) {
                binding.serverError.text = e.message ?: getString(R.string.server_setup_invalid)
                binding.serverError.isVisible = true
            } finally {
                binding.saveServerButton.isEnabled = true
            }
        }
    }

    /**
     * 【P2-9】「修改服务器地址」入口。
     *
     * 以前填了合法但错误的 https 域名之后完全没有修改入口，
     * 只能清应用数据重装。这里在页面右上角提供一个不与现有交互冲突的按钮。
     */
    private fun showServerSettingsDialog() {
        val input = EditText(this).apply {
            setText(config?.baseUrl.orEmpty())
            setSelection(text.length)
            setSingleLine()
            setPadding(dp(20), dp(12), dp(20), dp(12))
        }
        AlertDialog.Builder(this)
            .setTitle(R.string.server_settings_title)
            .setMessage(R.string.server_settings_message)
            .setView(input)
            .setPositiveButton(R.string.server_settings_save) { _, _ ->
                applyServerAddress(input.text.toString())
            }
            .setNegativeButton(R.string.server_settings_cancel, null)
            .show()
    }

    /** 保存新的服务器地址并立即切换到新站点。 */
    private fun applyServerAddress(raw: String) {
        val saved = try {
            AppConfig.save(this, raw)
        } catch (e: Exception) {
            Toast.makeText(
                this,
                e.message ?: getString(R.string.server_setup_invalid),
                Toast.LENGTH_LONG,
            ).show()
            return
        }
        config = saved
        binding.offlinePanel.isVisible = false
        binding.serverError.isVisible = false
        showLoading()
        if (::updateChecker.isInitialized) updateChecker.updateConfig(saved)
        if (::controller.isInitialized) {
            controller.updateServer(saved)
        } else {
            startWebApp(saved, null)
        }
        scheduleUpdateCheck()
    }

    private fun dp(value: Int): Int = (value * resources.displayMetrics.density).toInt()

    /** 必须在有效地址持久化之后调用，之前不得创建 WebView 控制器或更新检查器。 */
    private fun startWebApp(savedConfig: AppConfig, webState: Bundle?) {
        if (::controller.isInitialized) return
        config = savedConfig
        binding.refreshLayout.isVisible = true
        binding.serverSetupPanel.isVisible = false
        binding.serverSettingsButton.isVisible = true

        // 用 applicationContext：更新检查器要活得比 Activity 长（下载可能跨进程重启），
        // 而且广播注册用 Activity context 会一直持有 Activity。
        updateChecker = UpdateChecker(applicationContext, savedConfig)
        downloads.updateConfig(savedConfig)
        val externalLinks = ExternalLinkHandler(this)
        controller = WebAppController(
            context = this,
            webView = binding.webView,
            config = savedConfig,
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
        binding.serverSettingsButton.setOnClickListener { showServerSettingsDialog() }

        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (controller.canGoBack()) controller.goBack() else {
                    isEnabled = false
                    onBackPressedDispatcher.onBackPressed()
                }
            }
        })

        val restored = controller.restoreState(webState)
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
        if (!::controller.isInitialized) return
        val state = Bundle()
        controller.saveState(state)
        outState.putBundle(KEY_WEB_STATE, state)
    }

    override fun onResume() {
        super.onResume()
        if (::controller.isInitialized) controller.resume()
        scheduleUpdateCheck()
    }

    private fun scheduleUpdateCheck() {
        if (!::updateChecker.isInitialized) return
        binding.root.removeCallbacks(updateCheckRunnable)
        binding.root.postDelayed(updateCheckRunnable, 2500)
    }

    override fun onPause() {
        if (::controller.isInitialized) controller.pause()
        super.onPause()
    }

    override fun onDestroy() {
        if (::binding.isInitialized) binding.root.removeCallbacks(updateCheckRunnable)
        if (::controller.isInitialized) controller.destroy()
        // 【P2-7】必须注销下载完成广播；广播用 applicationContext 注册，
        // 漏调也不会泄漏 Activity，但显式注销才能真正断开这条链路。
        if (::updateChecker.isInitialized) updateChecker.release()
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
        val baseUrl = config?.baseUrl
        binding.offlineServer.isVisible = !baseUrl.isNullOrEmpty()
        binding.offlineServer.text = getString(R.string.offline_server, baseUrl.orEmpty())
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
