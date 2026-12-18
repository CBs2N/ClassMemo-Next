// 界面状态：主题、侧栏开合、全局 toast。逻辑集中在这一个 store，页面不再各造轮子。
import { defineStore } from 'pinia'

export const THEMES = [
  { key: 'glass', name: '液态玻璃', desc: '透光卡片 · 极光随滚动流转' },
  { key: 'frost', name: '磨砂玻璃', desc: '浅色亚克力磨砂' },
  { key: 'flat', name: '简洁平直', desc: '瑞士风 · 硬边框零模糊' },
  { key: 'paper', name: '纸间暖色', desc: '衬线标题 · 暖纸胶囊' },
  { key: 'night', name: '深夜模式', desc: '霓虹微光 · 低刺激' },
  { key: 'darknet', name: '暗网模式', desc: '黑底绿字 · 终端黑客风' },
]

let toastSeq = 0

export const useUiStore = defineStore('ui', {
  state: () => {
    // 非法/过期的存储值回退默认主题；隐私模式/禁用存储时 localStorage 会抛错
    let saved = ''
    try {
      saved = localStorage.getItem('memo-theme') || ''
    } catch {
      /* 忽略 */
    }
    return {
      theme: THEMES.some((t) => t.key === saved) ? saved : 'glass',
      sidebarOpen: false, // 移动端抽屉
      classTitle: '', // 班级标题（后台可改），空则用默认文案
      toasts: [], // {id, kind, text}
      confirmState: null, // {text, danger, resolve}
    }
  },
  actions: {
    setTheme(key) {
      this.theme = key
      try {
        localStorage.setItem('memo-theme', key)
      } catch {
        /* 忽略 */
      }
      this.applyTheme()
    },
    applyTheme() {
      document.documentElement.dataset.theme = this.theme
    },
    toast(text, kind = 'info') {
      const id = ++toastSeq
      this.toasts.push({ id, kind, text })
      setTimeout(() => this.dismiss(id), 3200)
    },
    dismiss(id) {
      this.toasts = this.toasts.filter((t) => t.id !== id)
    },
    /** 全局确认框：页面里 await ui.confirm('删除这条留言？') 即可 */
    confirm(text, danger = false) {
      // 已有弹窗时不覆盖（覆盖会让上一个 await 永远悬着），后来者直接按"取消"处理
      if (this.confirmState) return Promise.resolve(false)
      return new Promise((resolve) => {
        this.confirmState = { text, danger, resolve }
      })
    },
    resolveConfirm(ok) {
      const c = this.confirmState
      this.confirmState = null
      c?.resolve(ok)
    },
  },
})
