import { createApp } from 'vue'
import FloatView from './FloatView.vue'

// 独立入口：桌面端第二个 WebView 窗口加载 /float.html。
// 与主站同域，直接复用 api 层与登录 cookie，不需要 Rust 侧代理。
//
// 注意：这里刻意不引入主站的主题/基础样式级联——
// base.css 会给 body 铺不透明背景，而悬浮窗窗口是透明的，
// body 必须保持 float.html 里的透明设定，卡片之下不能有任何底色。
createApp(FloatView).mount('#app')
