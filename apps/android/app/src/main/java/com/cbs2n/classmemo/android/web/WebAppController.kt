package com.cbs2n.classmemo.android.web

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.net.http.SslError
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.webkit.CookieManager
import android.webkit.JavascriptInterface
import android.webkit.SslErrorHandler
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.core.content.ContextCompat
import com.cbs2n.classmemo.android.BuildConfig
import com.cbs2n.classmemo.android.R
import com.cbs2n.classmemo.android.core.AppConfig
import com.cbs2n.classmemo.android.core.ExternalLinkHandler
import com.cbs2n.classmemo.android.core.FileChooserHandler
import com.cbs2n.classmemo.android.core.UrlPolicy
import com.cbs2n.classmemo.android.download.DownloadHandler

/**
 * WebView 的唯一装配点。
 *
 * Activity 只关心“显示/隐藏离线页”等界面状态，安全策略、链接分流、
 * 下载和文件选择都在这里完成，避免以后又长成一个巨型 Activity。
 */
class WebAppController(
    context: Context,
    private val webView: WebView,
    config: AppConfig,
    private val fileChooser: FileChooserHandler,
    private val downloads: DownloadHandler,
    private val externalLinks: ExternalLinkHandler,
    private val listener: Listener,
) {
    interface Listener {
        fun onPageStarted()
        fun onProgress(percent: Int)
        fun onPageReady()
        fun onLoadError(message: String)
        fun onSecurityError(message: String)
    }

    private val appContext = context.applicationContext

    /** 服务器地址可以在运行时变更（见 [updateServer]），所以这里不是 val。 */
    private var config: AppConfig = config
    private var policy: UrlPolicy = config.urlPolicy
    private val mainHandler = Handler(Looper.getMainLooper())
    private var mainFrameFailed = false
    private var destroyed = false
    private var pageGeneration = 0
    private var scrollCheckGeneration = 0
    private var scrollCheckPending = false
    private var cachedCanScrollUp: Boolean? = null

    init {
        configureWebView()
        // 这个桥只负责让页面通知“DOM 滚动状态可能变了”，不接收页面数据、不提供业务能力。
        webView.addJavascriptInterface(ScrollStateBridge(), "ClassMemoAndroidScroll")
        webView.webViewClient = AppWebViewClient()
        webView.webChromeClient = AppChromeClient()
        webView.setDownloadListener { url, userAgent, contentDisposition, mimeType, _ ->
            downloads.download(url, userAgent, contentDisposition, mimeType)
        }
    }

    fun loadHome() {
        webView.loadUrl(config.homeUrl)
    }

    fun reload() {
        if (webView.url.isNullOrBlank()) loadHome() else webView.reload()
    }

    /**
     * 【P2-9】服务器地址变更：切到新站点并重新加载首页。
     *
     * 只换配置与策略，不重建 WebView —— 重建会丢掉 Cookie 之外的页面状态，
     * 而下载策略也必须一起换，否则新站点的附件会被当成站外链接拦掉。
     */
    fun updateServer(config: AppConfig) {
        this.config = config
        policy = config.urlPolicy
        downloads.updateConfig(config)
        loadHome()
    }

    fun canGoBack(): Boolean = webView.canGoBack()

    fun goBack() {
        if (webView.canGoBack()) webView.goBack()
    }

    /**
     * SwipeRefreshLayout 的判定是同步的，DOM 查询是异步的：
     * 已有本次页面内、未被 DOM/scroll 事件作废的缓存就复用；没有缓存时保守返回 true，禁止下拉。
     * 每次手势仍会发起一次带坐标的复查，旧页面/旧手势的回调不能覆盖新结果。
     */
    fun canScrollUp(): Boolean {
        if (destroyed || webView.scrollY > 0) return true
        requestScrollCheck()
        return cachedCanScrollUp ?: true
    }

    fun beginScrollGesture(x: Float, y: Float) {
        if (destroyed) return
        // 新手势必须查询自己的落点；旧缓存和上一手势/预热中尚未返回的检查都不能复用。
        cachedCanScrollUp = null
        scrollCheckPending = false
        scrollCheckGeneration++
        requestScrollCheck(x, y)
    }

    fun endScrollGesture() {
        // 手势结束时补一次缓存，避免一次动态渲染后第一下下拉被永久禁用。
        requestScrollCheck()
    }

    private fun requestScrollCheck(x: Float? = null, y: Float? = null) {
        if (destroyed || scrollCheckPending) return
        val page = pageGeneration
        val check = ++scrollCheckGeneration
        scrollCheckPending = true
        val point = if (x != null && y != null) "$x,$y" else ""
        val script = SCROLL_CHECK_SCRIPT.replace("__POINT__", point)
        webView.evaluateJavascript(script) { result ->
            if (destroyed || page != pageGeneration || check != scrollCheckGeneration) return@evaluateJavascript
            scrollCheckPending = false
            // JS 返回布尔值；evaluateJavascript 以 JSON 文本回调，只接受严格 JSON 布尔值。
            // 执行失败/空结果/非布尔值时不能误判为顶部；下次手势继续复查。
            cachedCanScrollUp = when (result?.trim()) {
                "true" -> true
                "false" -> false
                else -> null
            }
        }
    }

    private fun invalidateScrollState() {
        if (destroyed) return
        cachedCanScrollUp = null
        scrollCheckPending = false
        scrollCheckGeneration++
    }

    private fun installScrollStateWatcher() {
        if (destroyed) return
        invalidateScrollState()
        webView.evaluateJavascript(SCROLL_WATCHER_SCRIPT, null)
        requestScrollCheck()
    }

    fun saveState(outState: Bundle) {
        webView.saveState(outState)
    }

    fun restoreState(state: Bundle?): Boolean {
        if (state == null) return false
        return webView.restoreState(state) != null
    }

    fun pause() {
        webView.onPause()
        webView.pauseTimers()
    }

    fun resume() {
        webView.resumeTimers()
        webView.onResume()
    }

    fun destroy() {
        destroyed = true
        pageGeneration++
        invalidateScrollState()
        fileChooser.cancelPending()
        webView.removeJavascriptInterface("ClassMemoAndroidScroll")
        webView.stopLoading()
        webView.webChromeClient = null
        webView.webViewClient = WebViewClient()
        webView.destroy()
    }

    @SuppressLint("SetJavaScriptEnabled")
    private fun configureWebView() {
        webView.setBackgroundColor(ContextCompat.getColor(appContext, R.color.app_background))

        webView.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            allowFileAccess = false
            allowContentAccess = false
            setGeolocationEnabled(false)
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            mediaPlaybackRequiresUserGesture = true
            javaScriptCanOpenWindowsAutomatically = false
            setSupportMultipleWindows(false)
            builtInZoomControls = false
            displayZoomControls = false
            cacheMode = WebSettings.LOAD_DEFAULT
            userAgentString = "$userAgentString ClassMemoAndroid/${BuildConfig.VERSION_NAME}"
        }

        CookieManager.getInstance().apply {
            setAcceptCookie(true)
            setAcceptThirdPartyCookies(webView, false)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O_MR1) {
            // 部分国产 ROM / 旧 WebView 在首次初始化 Safe Browsing 时会抛异常，
            // 不能让这一个可选能力把整个 App 带崩。
            runCatching {
                WebView.startSafeBrowsing(appContext) { success ->
                    if (!success) Log.w(TAG, "WebView Safe Browsing 初始化失败")
                }
            }.onFailure { Log.w(TAG, "Safe Browsing 不可用", it) }
        }
        runCatching { WebView.setWebContentsDebuggingEnabled(BuildConfig.DEBUG) }
    }

    private inner class ScrollStateBridge {
        @JavascriptInterface
        fun invalidate() {
            // JavascriptInterface 在 WebView 的绑定线程回调，缓存和代数只在 UI 线程改。
            mainHandler.post {
                if (!destroyed) invalidateScrollState()
            }
        }
    }

    private inner class AppWebViewClient : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
            val uri = request.url
            val raw = uri.toString()
            if (uri.scheme.equals("http", true) || uri.scheme.equals("https", true)) {
                if (policy.isInternal(raw)) return false
                externalLinks.open(uri)
                return true
            }
            return when (uri.scheme?.lowercase()) {
                "mailto", "tel" -> {
                    externalLinks.open(uri)
                    true
                }
                else -> true
            }
        }

        override fun onPageStarted(view: WebView, url: String?, favicon: Bitmap?) {
            super.onPageStarted(view, url, favicon)
            pageGeneration++
            invalidateScrollState()
            mainFrameFailed = false
            listener.onPageStarted()
        }

        override fun onPageFinished(view: WebView, url: String?) {
            super.onPageFinished(view, url)
            // 网络失败后 WebView 仍可能补一次 onPageFinished，不能因此把离线页关掉。
            if (!mainFrameFailed) {
                installScrollStateWatcher()
                listener.onPageReady()
            }
        }

        override fun onReceivedError(
            view: WebView,
            request: WebResourceRequest,
            error: WebResourceError,
        ) {
            super.onReceivedError(view, request, error)
            if (!request.isForMainFrame) return
            mainFrameFailed = true
            listener.onLoadError(error.description?.toString().orEmpty())
        }

        override fun onReceivedHttpError(
            view: WebView,
            request: WebResourceRequest,
            errorResponse: WebResourceResponse,
        ) {
            super.onReceivedHttpError(view, request, errorResponse)
            if (!request.isForMainFrame) return
            if (errorResponse.statusCode >= 500) {
                mainFrameFailed = true
                listener.onLoadError("服务器暂时不可用（HTTP ${errorResponse.statusCode}）")
            }
        }

        override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
            // 证书错误一律取消。绝不能为了“先能用”调用 handler.proceed()。
            handler.cancel()
            mainFrameFailed = true
            listener.onSecurityError("服务器证书校验失败，已停止加载")
        }
    }

    private inner class AppChromeClient : WebChromeClient() {
        override fun onProgressChanged(view: WebView, newProgress: Int) {
            listener.onProgress(newProgress)
        }

        override fun onShowFileChooser(
            webView: WebView,
            filePathCallback: android.webkit.ValueCallback<Array<Uri>>,
            fileChooserParams: FileChooserParams,
        ): Boolean = fileChooser.show(fileChooserParams, filePathCallback)

        override fun onConsoleMessage(message: android.webkit.ConsoleMessage): Boolean {
            if (BuildConfig.DEBUG) {
                Log.d(TAG, "${message.sourceId()}:${message.lineNumber()} ${message.message()}")
            }
            return true
        }
    }

    private companion object {
        const val TAG = "ClassMemoWeb"

        // 返回 true = 禁止 SwipeRefreshLayout 下拉。除了页面滚动，还要看手势落点所在的
        // .modal/.box/.body、.card 等内层滚动链；弹窗、编辑和上传中一律禁用刷新。
        val SCROLL_CHECK_SCRIPT = """
            (function () {
              const visible = (el) => {
                if (!el || !el.getClientRects().length) return false;
                const s = getComputedStyle(el);
                if (s.display === 'none' || s.visibility === 'hidden' || s.opacity === '0') return false;
                const r = el.getBoundingClientRect();
                return r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth;
              };
              const selector =
                '.mask,.modal,.modal-backdrop,[role="dialog"],[aria-modal="true"],dialog[open],' +
                '.ant-modal,.el-dialog,.v-modal,[contenteditable]:not([contenteditable="false"]),' +
                'input:focus,textarea:focus,[data-publishing="true"],[data-uploading="true"],' +
                'input[type="file"][disabled]';
              if (Array.from(document.querySelectorAll(selector)).some(visible)) return true;

              const up = (el) => !!el && el.scrollTop > 0.5;
              const root = document.scrollingElement || document.documentElement;
              if (up(root) || up(document.body)) return true;

              const point = [__POINT__];
              if (point.length === 2 && point.every(Number.isFinite)) {
                let el = document.elementFromPoint(point[0], point[1]);
                while (el && el !== document.documentElement) {
                  if (up(el)) return true;
                  el = el.parentElement;
                }
              } else {
                // 页面加载完后的预热没有手势坐标：所有当前可见的滚动容器都算可达。
                if (Array.from(document.querySelectorAll('*')).some((el) => visible(el) && up(el))) return true;
              }
              return false;
            })()
        """.trimIndent()

        // DOM/scroll 变化只作废 Kotlin 缓存；真正判定仍由 evaluateJavascript 完成。
        val SCROLL_WATCHER_SCRIPT = """
            (function () {
              if (window.__classMemoAndroidScrollWatcher) return;
              window.__classMemoAndroidScrollWatcher = true;
              const invalidate = () => {
                try { window.ClassMemoAndroidScroll.invalidate(); } catch (_) {}
              };
              new MutationObserver(invalidate).observe(document.documentElement, {
                childList: true,
                subtree: true,
                attributes: true,
                attributeFilter: ['class', 'style', 'hidden', 'open', 'disabled', 'aria-hidden', 'contenteditable', 'data-publishing', 'data-uploading']
              });
              window.addEventListener('scroll', invalidate, true);
              window.addEventListener('focusin', invalidate, true);
              window.addEventListener('focusout', invalidate, true);
              window.addEventListener('resize', invalidate);
            })()
        """.trimIndent()
    }
}
