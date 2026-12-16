// 学科图标与日期工具（口径对齐旧版 subjects-DTlJxL8N.js）。
//
// 日期一律用 new Date(s + 'T00:00:00') 本地时区解析：
// new Date('YYYY-MM-DD') 会按 UTC 解析，东八区会差一天，跨月跨年更容易错。

const WEEKDAYS = ['日', '一', '二', '三', '四', '五', '六']

const ICONS = {
  语文: '📖',
  数学: '📐',
  英语: '🔤',
  物理: '⚛️',
  化学: '🧪',
  生物: '🧬',
  地理: '🌍',
  政治: '⚖️',
  历史: '🏛️',
  艺术: '🎨',
  信息: '💻',
  心理: '🧠',
}

/** 学科图标；没有对应图标时用 📌 */
export function subjectIcon(name) {
  return ICONS[name] || '📌'
}

/** 'YYYY-MM-DD' → '2026年12月15日 周二'；解析不了就原样返回 */
export function fmtCnDate(s) {
  const d = new Date(`${s}T00:00:00`)
  if (isNaN(d.getTime())) return s
  return `${d.getFullYear()}年${d.getMonth() + 1}月${d.getDate()}日 周${WEEKDAYS[d.getDay()]}`
}

/** 日期加减天数（跨月跨年都对），返回 'YYYY-MM-DD' */
export function shiftDateStr(s, days) {
  const d = new Date(`${s}T00:00:00`)
  d.setDate(d.getDate() + days)
  const p = (n) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`
}
