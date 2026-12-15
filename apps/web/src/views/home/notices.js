import { withBase } from '../../api/client'

const LEVEL_ORDER = { urgent: 0, important: 1, normal: 2 }
const DOC_ICONS = {
  pdf: '📕', doc: '📄', docx: '📄', xls: '📊', xlsx: '📊',
  ppt: '📽️', pptx: '📽️', txt: '📃', md: '📃', zip: '🗜️',
  '7z': '🗜️', rar: '🗜️',
}

export const ANN_LEVELS = {
  urgent: { label: '紧急' },
  important: { label: '重要' },
  normal: { label: '' },
}

export function annLevel(announcement) {
  const level = announcement?.level
  return Object.prototype.hasOwnProperty.call(ANN_LEVELS, level) ? level : 'normal'
}

export function annAttUrl(announcement, attachmentId) {
  return withBase(`/api/announcements/${announcement.id}/attachments/${encodeURIComponent(attachmentId)}`)
}

export function docIcon(name) {
  const extension = String(name || '').split('.').pop().toLowerCase()
  return DOC_ICONS[extension] || '📎'
}

export function fmtSize(size) {
  const value = Number(size) || 0
  if (value <= 0) return ''
  if (value === 0) return '0KB'
  if (value > 1024 * 1024) return `${(value / 1024 / 1024).toFixed(1)}MB`
  return `${Math.max(1, Math.round(value / 1024))}KB`
}

export function sortByLevel(list) {
  return list.slice().sort((a, b) => {
    const level = LEVEL_ORDER[a?.level] ?? LEVEL_ORDER.normal
    const other = LEVEL_ORDER[b?.level] ?? LEVEL_ORDER.normal
    return level - other || String(b?.created_at || '').localeCompare(String(a?.created_at || ''))
  })
}
