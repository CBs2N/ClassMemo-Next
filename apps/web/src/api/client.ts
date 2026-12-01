import { ofetch, type FetchOptions } from 'ofetch';

const SERVER_URL_KEY = 'class_portal_server_url';

type ApiOptions = FetchOptions<'json'>;

function normalizeUrl(value: string): string {
  const trimmed = value.trim().replace(/\/+$/, '');
  const parsed = new URL(trimmed);
  if (!['http:', 'https:'].includes(parsed.protocol)) {
    throw new Error('服务器地址必须使用 http 或 https');
  }
  return trimmed.replace(/\/api$/, '');
}

export function getServerUrl(): string {
  if (typeof window === 'undefined') return '';
  const saved = localStorage.getItem(SERVER_URL_KEY);
  if (saved) return saved;
  const configured = (import.meta.env.VITE_API_BASE || '').trim();
  if (configured) return configured.replace(/\/api\/?$/, '').replace(/\/+$/, '');
  if ('__TAURI_INTERNALS__' in window) return 'http://localhost:3000';
  return '';
}

export function setServerUrl(url: string): void {
  if (!url.trim()) {
    localStorage.removeItem(SERVER_URL_KEY);
    return;
  }
  localStorage.setItem(SERVER_URL_KEY, normalizeUrl(url));
}

export function getApiBase(): string {
  const serverUrl = getServerUrl();
  return serverUrl ? `${serverUrl}/api` : '/api';
}

type TokenPair = { token: string; refreshToken: string };

let refreshPromise: Promise<string> | null = null;

async function refreshAccessToken(): Promise<string> {
  if (refreshPromise) return refreshPromise;

  const refreshToken = localStorage.getItem('refresh_token');
  if (!refreshToken) throw new Error('缺少刷新令牌');

  refreshPromise = ofetch<TokenPair>(`${getApiBase()}/auth/refresh`, {
    method: 'POST',
    body: { refreshToken },
  })
    .then((result) => {
      localStorage.setItem('access_token', result.token);
      localStorage.setItem('refresh_token', result.refreshToken);
      return result.token;
    })
    .finally(() => {
      refreshPromise = null;
    });

  return refreshPromise;
}

function clearSession(): void {
  localStorage.removeItem('access_token');
  localStorage.removeItem('refresh_token');
}

export const api = ofetch.create({
  credentials: 'include',
  retry: 0,
  onRequest({ options }) {
    const token = localStorage.getItem('access_token');
    if (!token) return;
    const headers =
      options.headers instanceof Headers
        ? options.headers
        : new Headers(options.headers as Record<string, string> | undefined);
    headers.set('Authorization', `Bearer ${token}`);
    options.headers = headers;
  },
});

async function request<T>(path: string, options: ApiOptions = {}): Promise<T> {
  const normalizedPath = path.startsWith('/') ? path : `/${path}`;
  const url = `${getApiBase()}${normalizedPath}`;
  const send = () => api<T>(url, options);

  try {
    return await send();
  } catch (error) {
    const status = (error as { response?: { status?: number } }).response?.status;
    const shouldRefresh =
      status === 401 &&
      !normalizedPath.startsWith('/auth/') &&
      normalizedPath !== '/login' &&
      normalizedPath !== '/logout';

    if (!shouldRefresh) throw error;

    try {
      await refreshAccessToken();
      return await send();
    } catch (refreshError) {
      clearSession();
      if (typeof window !== 'undefined' && window.location.pathname !== '/login') {
        window.location.href = `/login?redirect=${encodeURIComponent(window.location.pathname)}`;
      }
      throw refreshError;
    }
  }
}

export function apiGet<T>(url: string, params?: Record<string, unknown>) {
  return request<T>(url, { method: 'GET', params });
}

export function apiPost<T>(url: string, body?: unknown) {
  return request<T>(url, { method: 'POST', body });
}

export function apiPut<T>(url: string, body: unknown) {
  return request<T>(url, { method: 'PUT', body });
}

export function apiPatch<T>(url: string, body: unknown) {
  return request<T>(url, { method: 'PATCH', body });
}

export function apiDelete<T>(url: string) {
  return request<T>(url, { method: 'DELETE' });
}

export function apiForm<T>(url: string, formData: FormData) {
  return request<T>(url, { method: 'POST', body: formData });
}

/**
 * 下载二进制（备份文件、导出包）。
 * 不能用 ofetch 的 JSON 解析，否则 Blob 会被字符串化。
 */
export async function apiBlob(path: string): Promise<Blob> {
  const url = `${getApiBase()}${path.startsWith('/') ? path : `/${path}`}`;
  const headers = new Headers();
  const token = localStorage.getItem('access_token');
  if (token) headers.set('Authorization', `Bearer ${token}`);

  let response = await fetch(url, { headers, credentials: 'include' });
  if (response.status === 401) {
    await refreshAccessToken();
    const retryToken = localStorage.getItem('access_token');
    if (retryToken) headers.set('Authorization', `Bearer ${retryToken}`);
    response = await fetch(url, { headers, credentials: 'include' });
  }
  if (!response.ok) throw new Error(`下载失败（HTTP ${response.status}）`);
  return response.blob();
}
