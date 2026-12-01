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

export function subjectIcon(name) {
  return ICONS[String(name || '').trim()] || '📌'
}
