// 桌面端（Tauri）调用封装：浏览器里一律静默失败，不影响网页版。
export function isTauri(): boolean {
  return typeof window !== 'undefined' && !!window.__TAURI_INTERNALS__?.invoke
}

export async function invokeSafe<T = unknown>(
  cmd: string,
  args: Record<string, unknown> = {},
): Promise<T | null> {
  try {
    const invoke = window.__TAURI_INTERNALS__?.invoke
    return invoke ? ((await invoke(cmd, args)) as T) : null
  } catch {
    return null
  }
}

export interface ClientUpdateStatus {
  latest: string
  hasUpdate: boolean
  downloaded: boolean
  path: string
}
