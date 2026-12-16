// 让 TypeScript 认识 .vue 单文件组件：tsc 不解析 SFC，
// 这里只给出最宽松的组件类型，保证 .ts/.js 里 import *.vue 不会报 TS2307。
declare module '*.vue' {
  import type { DefineComponent } from 'vue'
  const component: DefineComponent<Record<string, unknown>, Record<string, unknown>, unknown>
  export default component
}

// 构建期由 Vite 注入的版本号（见 apps/web/vite.config.js 的 define）。
// 源码统一用 typeof 判断是否可用，注入不到时退回各自的兜底值。
declare const __APP_VERSION__: string
