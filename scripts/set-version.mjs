#!/usr/bin/env node
/* 版本号同步：把仓库根 version.json 的值写进那些「只能写字面量」的位置。
 *
 * 为什么需要这一步：Rust 代码与前端构建都能在编译/构建时读 version.json
 * （memo-core/build.rs、src-tauri/build.rs、vite.config.js 都直接读它），
 * 但 `Cargo.toml`、`tauri.conf.json`、`package.json`、NSIS 脚本由各自的工具链解析，
 * 塞不进变量 —— 只能把值写进去。
 *
 * 用法：
 *   node scripts/set-version.mjs 3.2.0     # 改版本（同时更新 version.json 与全部字面量位置）
 *   node scripts/set-version.mjs           # 只校验，不一致就报错退出（构建前 / CI 用）
 */
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const VERSION_FILE = path.join(ROOT, 'version.json')
const arg = (process.argv[2] || '').trim().replace(/^v/, '')

const read = (p) => fs.readFileSync(p, 'utf8')
const write = (p, t) => fs.writeFileSync(p, t, 'utf8')
const abs = (f) => path.join(ROOT, f)

if (arg && !/^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/.test(arg)) {
  console.error(`版本号格式不对：${arg}（应为 3.2.0 这种）`)
  process.exit(2)
}

const current = (read(VERSION_FILE).match(/"version"\s*:\s*"([^"]+)"/) || [])[1]
if (!current) {
  console.error('version.json 里没有 version 字段')
  process.exit(2)
}
const target = arg || current

/** 文本类配置：只改第一处匹配的版本值 */
const textSpots = [
  ['Cargo.toml', /(\[workspace\.package\][\s\S]*?\nversion\s*=\s*")[^"]+(")/],
  ['apps/desktop/src-tauri/Cargo.toml', /(^version\s*=\s*")[^"]+(")/m],
  ['apps/desktop/src-tauri/tauri.conf.json', /("version"\s*:\s*")[^"]+(")/],
  ['apps/desktop/installer/setup.nsi', /(!define\s+APPVERSION\s+")[^"]+(")/],
]

/** JSON 类文件：按结构改，避免正则碰到依赖的 version 字段 */
const jsonSpots = [
  'apps/web/package.json',
  'apps/web/package-lock.json',
  'apps/desktop/ui/package.json',
  'apps/desktop/ui/package-lock.json',
]

/** 只校验、不改写的锁文件。
 *  Cargo.lock 的版本由 cargo 自己维护（cargo update / 构建时写），脚本硬改会和
 *  依赖图、校验和脱节，所以这里仅比对，不一致时打警告 —— 不能因此阻塞构建：
 *  桌面端 Cargo.lock 长期落后于 workspace 版本，卡住就谁都发不了版。 */
const warnSpots = [
  ['Cargo.lock', ['memo-core', 'memo-server', 'memo-cli']],
  ['apps/desktop/src-tauri/Cargo.lock', ['classmemo-desktop']],
]

let changed = 0
const mismatched = []
const warnings = []

for (const [file, re] of textSpots) {
  const p = abs(file)
  if (!fs.existsSync(p)) continue
  const before = read(p)
  const after = arg ? before.replace(re, `$1${target}$2`) : before
  if (arg && after !== before) {
    write(p, after)
    changed++
  }
  const m = (arg ? after : before).match(re)
  const found = m ? m[0].slice(m[1].length, m[0].length - m[2].length) : ''
  if (found && found !== target) mismatched.push(`${file}: ${found}`)
}

for (const file of jsonSpots) {
  const p = abs(file)
  if (!fs.existsSync(p)) continue
  const before = JSON.parse(read(p))
  const after = JSON.parse(read(p))
  after.version = target
  // package-lock 的 packages[""] 是同一个包自己的元数据，也要跟
  if (after.packages && after.packages[''] && 'version' in after.packages['']) {
    after.packages[''].version = target
  }
  const changedHere = JSON.stringify(before) !== JSON.stringify(after)
  if (arg && changedHere) {
    write(p, JSON.stringify(after, null, 2) + '\n')
    changed++
  }
  const now = arg ? after : before
  if (now.version !== target) mismatched.push(`${file}: ${now.version}`)
  const rootPkg = now.packages && now.packages['']
  if (rootPkg && 'version' in rootPkg && rootPkg.version !== target) {
    mismatched.push(`${file} (packages[""]): ${rootPkg.version}`)
  }
}

for (const [file, pkgs] of warnSpots) {
  const p = abs(file)
  if (!fs.existsSync(p)) continue
  const text = read(p)
  for (const pkg of pkgs) {
    const re = new RegExp(`\\[\\[package\\]\\]\\r?\\nname = "${pkg}"\\r?\\nversion = "([^"]+)"`)
    const m = text.match(re)
    if (!m) {
      warnings.push(`${file}: 找不到 ${pkg} 的 version 字段`)
      continue
    }
    if (m[1] !== target) warnings.push(`${file}: ${pkg} 仍为 ${m[1]}（下次 cargo 构建会重写，别手工改）`)
  }
}

if (arg) {
  write(VERSION_FILE, JSON.stringify({ version: target }, null, 2) + '\n')
  console.log(`version.json → ${target}（同步了 ${changed} 个文件）`)
}

if (mismatched.length) {
  console.error('版本号不一致：')
  for (const m of mismatched) console.error('  - ' + m)
  console.error('修正：node scripts/set-version.mjs <版本>')
  process.exit(1)
}
for (const w of warnings) console.warn('警告（不阻塞构建）: ' + w)
console.log(`版本号一致：${target}`)
