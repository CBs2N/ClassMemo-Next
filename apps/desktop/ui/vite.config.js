import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'

// Tauri 启动器：产物由 src-tauri 的 frontendDist 引用
export default defineConfig({
  plugins: [vue()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: { outDir: 'dist', emptyOutDir: true },
})
