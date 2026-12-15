const key = (username) => 'classmemo.avatar.' + String(username || 'guest')

export function readLocalAvatar(username) {
  try { return localStorage.getItem(key(username)) || '' } catch { return '' }
}

export function writeLocalAvatar(username, dataUrl) {
  try {
    if (dataUrl) localStorage.setItem(key(username), dataUrl)
    else localStorage.removeItem(key(username))
  } catch {}
}

export function fileToDataUrl(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result || ''))
    reader.onerror = () => reject(new Error('图片读取失败'))
    reader.readAsDataURL(file)
  })
}
