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
    const idOrder = Number(b?.id) - Number(a?.id)
    return level - other || (Number.isFinite(idOrder) && idOrder !== 0
      ? idOrder
      : String(b?.created_at || '').localeCompare(String(a?.created_at || '')))
  })
}

/** 同步仍在显示的弹窗公告，并把新未读公告追加一次。 */
export function mergePopupNotices(current, fresh, poppedIds) {
  const activeById = new Map(fresh.filter((a) => a.active).map((a) => [a.id, a]))
  const refreshed = current.map((a) => activeById.get(a.id)).filter(Boolean)
  const currentIds = new Set(refreshed.map((a) => a.id))
  const unseen = fresh.filter(
    (a) => a.active && !a.seen && !poppedIds.has(a.id) && !currentIds.has(a.id),
  )
  unseen.forEach((a) => poppedIds.add(a.id))
  return sortByLevel(refreshed.concat(unseen))
}
