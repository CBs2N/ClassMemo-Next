#!/usr/bin/env node
/* 版本号同步：version.json 是唯一真相源，其余位置只保存工具链要求的字面量。
 *
 * 用法：
 *   node scripts/set-version.mjs                          # 只校验，绝不写文件
 *   node scripts/set-version.mjs 3.2.0                    # 同步新版本
 *   node scripts/set-version.mjs 3.2.0 --increment-android # 同时递增 Android versionCode
 *   node scripts/set-version.mjs --increment-android       # 只递增 versionCode
 */
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const VERSION_FILE = path.join(ROOT, 'version.json')
const args = process.argv.slice(2)
const versionArgs = args.filter((arg) => !arg.startsWith('--'))
const incrementAndroid = args.includes('--increment-android')
const unknownArgs = args.filter((arg) => arg.startsWith('--') && arg !== '--increment-android')

if (unknownArgs.length || versionArgs.length > 1) {
  console.error('用法：node scripts/set-version.mjs [版本号] [--increment-android]')
  process.exit(2)
}

const read = (file) => fs.readFileSync(file, 'utf8')
const write = (file, text) => fs.writeFileSync(file, text, 'utf8')
const abs = (file) => path.join(ROOT, file)
const validVersion = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/
const current = (read(VERSION_FILE).match(/"version"\s*:\s*"([^"]+)"/) || [])[1]

if (!current || !validVersion.test(current)) {
  console.error('version.json 里没有合法的 version 字段')
  process.exit(2)
}

const requestedVersion = versionArgs[0]?.trim().replace(/^v/, '') || ''
if (requestedVersion && !validVersion.test(requestedVersion)) {
  console.error('版本号格式不对（应为 3.2.0 这种）')
  process.exit(2)
}

const target = requestedVersion || current
const mutateVersions = Boolean(requestedVersion)
const mutate = mutateVersions || incrementAndroid
let changed = 0
const mismatched = []
const warnings = []

function syncText(file, re, value, shouldWrite) {
  const filePath = abs(file)
  if (!fs.existsSync(filePath)) return
  const before = read(filePath)
  const match = before.match(re)
  if (!match) {
    mismatched.push(`${file}: 找不到版本字段`)
    return
  }
  if (!shouldWrite && match[2] !== value) mismatched.push(`${file}: ${match[2]}`)
  if (!shouldWrite || match[2] === value) return
  const after = before.replace(re, (_all, prefix, _version, suffix) => `${prefix}${value}${suffix}`)
  write(filePath, after)
  changed++
}

const textSpots = [
  ['Cargo.toml', /(\[workspace\.package\][\s\S]*?\nversion\s*=\s*")([^"]+)(")/],
  ['apps/desktop/src-tauri/Cargo.toml', /(^version\s*=\s*")([^"]+)(")/m],
  ['apps/desktop/src-tauri/tauri.conf.json', /("version"\s*:\s*")([^"]+)(")/],
  ['apps/desktop/installer/setup.nsi', /(!define\s+APPVERSION\s+")([^"]+)(")/],
  ['apps/web/src/version.js', /(: ')([^']+)('\)\s*)$/m],
  // 遗留编译产物 apps/web/src/legacy/runtime.js 里的版本常量。
  // 该文件是入库的编译产物，读不到 version.json，所以版本改成构建期由
  // __APP_VERSION__ 注入（见 apps/web/vite.config.js 的 define）；
  // 下面这个字面量只是"没有 define 时的兜底"，仍必须与 version.json 保持一致，
  // 否则仓库里会同时存在两套版本号（侧边栏显示的与更新检查用的会对不上）。
  // 正则写死了上下文，只匹配 __APP_VERSION__ 兜底分支里的那一个版本字面量。
  ['apps/web/src/legacy/runtime.js', /(String\(__APP_VERSION__\):")([^"]+)(")/],
]

for (const [file, re] of textSpots) syncText(file, re, target, mutateVersions)

const jsonSpots = [
  'package.json',
  'apps/web/package.json',
  'apps/web/package-lock.json',
  'apps/desktop/package.json',
  'apps/desktop/ui/package.json',
  'apps/desktop/ui/package-lock.json',
]

for (const file of jsonSpots) {
  const filePath = abs(file)
  if (!fs.existsSync(filePath)) continue
  const before = JSON.parse(read(filePath))
  if (!mutateVersions && before.version !== target) mismatched.push(`${file}: ${before.version}`)
  const rootPackage = before.packages?.['']
  if (!mutateVersions && rootPackage && 'version' in rootPackage && rootPackage.version !== target) {
    mismatched.push(`${file} (packages[""]): ${rootPackage.version}`)
  }
  if (!mutateVersions) continue
  const after = JSON.parse(JSON.stringify(before))
  after.version = target
  if (after.packages?.[''] && 'version' in after.packages['']) after.packages[''].version = target
  if (JSON.stringify(before) === JSON.stringify(after)) continue
  write(filePath, JSON.stringify(after, null, 2) + '\n')
  changed++
}

const androidFile = 'apps/android/app/build.gradle.kts'
const androidPath = abs(androidFile)
const androidBefore = read(androidPath)
const nameMatch = androidBefore.match(/(versionName\s*=\s*")([^"]+)(")/)
const codeMatch = androidBefore.match(/(versionCode\s*=\s*)(\d+)()/)
if (!nameMatch || !codeMatch) {
  mismatched.push(`${androidFile}: 找不到 versionName/versionCode`)
} else {
  const oldCode = Number(codeMatch[2])
  const nextCode = incrementAndroid ? oldCode + 1 : oldCode
  if (!Number.isSafeInteger(oldCode) || oldCode < 1 || nextCode > 2100000000) {
    mismatched.push(`${androidFile}: versionCode 必须是 1..2100000000 的整数`)
  }
  if (!mutateVersions && nameMatch[2] !== target) {
    mismatched.push(`${androidFile} versionName: ${nameMatch[2]}`)
  }
  const codeValid = Number.isSafeInteger(oldCode) && oldCode >= 1 && nextCode <= 2100000000
  if (mutate && codeValid) {
    let after = androidBefore.replace(
      /(versionName\s*=\s*")([^"]+)(")/,
      (_all, prefix, _version, suffix) => `${prefix}${target}${suffix}`
    )
    after = after.replace(
      /(versionCode\s*=\s*)(\d+)()/,
      (_all, prefix, _version, suffix) => `${prefix}${nextCode}${suffix}`
    )
    if (after !== androidBefore) {
      write(androidPath, after)
      changed++
    }
  }
}

function syncDownload(file, expected) {
  const filePath = abs(file)
  const before = JSON.parse(read(filePath))
  for (const [key, value] of Object.entries(expected)) {
    if (!mutateVersions && before[key] !== value) mismatched.push(`${file}: ${key} 不符合当前版本或相对路径约定`)
  }
  if (!mutateVersions) return
  const after = { ...before, ...expected }
  if (JSON.stringify(before) === JSON.stringify(after)) return
  write(filePath, JSON.stringify(after, null, 2) + '\n')
  changed++
}

syncDownload('apps/web/public/downloads/latest.json', {
  version: target,
  // 相对路径、不带查询串：桌面端要求安装包与「用户配置的服务器」同源，
  // 写死绝对地址或版本查询串都会让换域名/换协议的用户收不到更新。
  installerUrl: `/downloads/ClassMemo-Setup-${target}.exe`,
  portableUrl: `/downloads/ClassMemo-Desktop-${target}-portable.zip`,
})
syncDownload('apps/web/public/downloads/android.json', {
  version: target,
  url: `/downloads/ClassMemo-Android-${target}.apk`,
})

// Cargo.lock 由 Cargo 维护；这里仅提醒，不手改锁文件，也不阻塞发布。
const warnSpots = [
  ['Cargo.lock', ['memo-core', 'memo-server', 'memo-cli']],
  ['apps/desktop/src-tauri/Cargo.lock', ['classmemo-desktop']],
]
for (const [file, packages] of warnSpots) {
  const filePath = abs(file)
  if (!fs.existsSync(filePath)) continue
  const text = read(filePath)
  for (const pkg of packages) {
    const re = new RegExp(`\\[\\[package\\]\\]\\r?\\nname = "${pkg}"\\r?\\nversion = "([^"]+)"`)
    const match = text.match(re)
    if (!match) warnings.push(`${file}: 找不到 ${pkg} 的 version 字段`)
    else if (match[1] !== target) warnings.push(`${file}: ${pkg} 的锁文件版本待 Cargo 更新`)
  }
}

if (requestedVersion) write(VERSION_FILE, JSON.stringify({ version: target }, null, 2) + '\n')
if (mismatched.length) {
  console.error('版本号或下载地址不一致：')
  for (const mismatch of mismatched) console.error('  - ' + mismatch)
  console.error('修正：node scripts/set-version.mjs <版本> [--increment-android]')
  process.exit(1)
}
for (const warning of warnings) console.warn('警告（不阻塞构建）: ' + warning)
console.log(mutate ? `版本信息已同步：${target}（更新 ${changed} 个文件）` : `版本号一致：${target}`)
