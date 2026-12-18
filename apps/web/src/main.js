// 旧内核兜底必须最先执行：要在 Vue / 路由懒加载之前补上缺失 API（如 Promise.allSettled）
import './polyfills.js'
import { createApp } from 'vue'
import { createPinia } from 'pinia'
import App from './App.vue'
import router from './router'

import './styles/production.css'
import './legacy/styles.js'
import './styles/avatar.css'
import './styles/perf.css'
// 手表屏幕（≤359px）适配层：必须最后引入，覆盖上面的通用与 legacy 样式
import './styles/watch.css'

createApp(App).use(createPinia()).use(router).mount('#app')

// 离线能力只在生产构建里注册（开发服务器带 HMR，缓存会碍事）。
// 注册失败要留痕：老 WebView / 非安全上下文都会直接拒绝，静默吞掉会让人查不到原因。
if (import.meta.env.PROD && 'serviceWorker' in navigator) {
  navigator.serviceWorker
    .register(`${import.meta.env.BASE_URL}sw.js`)
    .catch((err) => console.warn('[sw] 注册失败', err))
}
