// 桌面端（Tauri）调用封装：浏览器里一律静默失败，不影响网页版。
export function isTauri(): boolean {
  return typeof window !== 'undefined' && !!window.__TAURI_INTERNALS__?.invoke
}

/** 和 invokeSafe 一样不抛异常，但把失败原因带回来，供更新流程兜底提示。 */
export async function invokeResult<T = unknown>(
  cmd: string,
  args: Record<string, unknown> = {},
): Promise<{ ok: true; value: T | null } | { ok: false; error: string }> {
  try {
    const invoke = window.__TAURI_INTERNALS__?.invoke
    if (!invoke) return { ok: false, error: '当前不在桌面客户端内' }
    return { ok: true, value: (await invoke(cmd, args)) as T }
  } catch (cause) {
    return { ok: false, error: cause instanceof Error ? cause.message : String(cause) }
  }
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
