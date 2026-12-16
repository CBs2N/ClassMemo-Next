import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

// ---- 版本号唯一真相：仓库根 version.json ----
// 前后端（含桌面端）都读这一份，改版本只改这个文件。
// 用配置文件自身位置定位仓库根，不依赖命令在哪个目录执行。
const ROOT = fileURLToPath(new URL('../..', import.meta.url))
const VERSION_FILE = path.join(ROOT, 'version.json')
const APP_VERSION = (() => {
  const raw = fs.readFileSync(VERSION_FILE, 'utf8')
  const v = (raw.match(/"version"\s*:\s*"([^"]+)"/) || [])[1]
  if (!v) throw new Error(`${VERSION_FILE} 里没有 version 字段`)
  return v
})()

// 构建完写一份 version.json：桌面端启动时会读它，
// 版本号或入口文件 hash 变了就自动重新加载最新界面文件。
/** @returns {import('vite').Plugin} */
function emitVersionJson() {
  return {
    name: 'classmemo-emit-version-json',
    apply: 'build',
    writeBundle(options) {
      const out = options.dir || path.resolve(process.cwd(), 'dist')
      const indexPath = path.join(out, 'index.html')
      if (!fs.existsSync(indexPath)) return
      const html = fs.readFileSync(indexPath, 'utf8')
      // 取 index.html 真正引用的那个入口 js，别写死 "index-" 前缀：
      // 多页面构建后入口名由 rollup 的 input key 决定，前缀变了就会误判成"没有更新"。
      const entry = (html.match(/src="\/?assets\/([A-Za-z0-9_.-]+\.js)"/) || ['', ''])[1]
      fs.writeFileSync(
        path.join(out, 'version.json'),
        JSON.stringify({ version: 'v' + APP_VERSION, entry, builtAt: new Date().toISOString() }, null, 2),
      )
    },
  }
}

/** 把 dist/sw.js 里的 __APP_VERSION__ 占位符换成真实版本号。
 *  public/ 下的文件不经过 rollup，define 不作用到它，只能在构建产物上替换。 */
/** @returns {import('vite').Plugin} */
function injectSwVersion() {
  return {
    name: 'classmemo-inject-sw-version',
    apply: 'build',
    // 用 closeBundle 而不是 writeBundle：public 目录的拷贝在 writeBundle 阶段才落盘，
    // closeBundle 保证 sw.js 已经在 dist 里。
    closeBundle() {
      const out = path.resolve(process.cwd(), 'dist')
      const swPath = path.join(out, 'sw.js')
      if (!fs.existsSync(swPath)) return
      const src = fs.readFileSync(swPath, 'utf8')
      if (!src.includes('__APP_VERSION__')) return
      fs.writeFileSync(swPath, src.replace(/__APP_VERSION__/g, APP_VERSION))
    },
  }
}

// 开发时把 API 与 WebSocket 代理到本机 Rust 后端（默认 3000），保证 cookie 同源
export default defineConfig({
  plugins: [vue(), emitVersionJson(), injectSwVersion()],
  // 版本号注入：src/version.js 只做包装，不在任何源码里写死
  define: { __APP_VERSION__: JSON.stringify(APP_VERSION) },
  server: {
    port: 5173,
    proxy: {
      // 开发代理必须保留原始 Host：后端的 CSRF 校验会比对 Host 与 Origin，
      // 改写 Host 会让浏览器从 5173 发出的登录请求被当成跨站请求拒绝。
      '/api': { target: 'http://127.0.0.1:3000', changeOrigin: false },
      '/ws': { target: 'ws://127.0.0.1:3000', ws: true },
      '/downloads': { target: 'http://127.0.0.1:3000', changeOrigin: false },
    },
  },
  build: {
    outDir: 'dist',
    // 旧版 Android WebView 可能不支持 ?. / ??，降到 es2018 统一转译
    target: 'es2018',
    chunkSizeWarningLimit: 800,
    rollupOptions: {
      // 两个页面：主站 SPA + 桌面端课表悬浮窗（/float.html）。
      // 悬浮窗与主站同域，共用登录 cookie 与同一份 api 层、课表常量。
      input: {
        index: path.resolve(process.cwd(), 'index.html'),
        float: path.resolve(process.cwd(), 'float.html'),
      },
    },
  },
})
