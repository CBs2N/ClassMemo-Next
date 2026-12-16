#!/usr/bin/env node
/* 前端源码的「相对 import 可解析性」检查。
 *
 * 为什么要有它：
 * 之前 Vue3 迁移只做了一半 —— src/views/ 下有一批 SFC import 了**根本不存在**的模块
 * （./memo/subjects、./memo/done、OverridePanel.vue、9 个后台标签页…）。
 * 但这个缺陷四道质量门全都看不见：
 *   · tsconfig.json 的 include 只列了 4 个文件，根本不覆盖 .vue；
 *   · ESLint 没开 import/no-unresolved；
 *   · Vite 只打包「从入口可达」的模块，这些 SFC 没挂路由，压根不会进构建；
 *   · vitest 只 import 了 utils/richtext.js 与 api/compat.js。
 * 于是「文件不存在」能一路混进仓库，直到有人把路由切过去才炸。
 *
 * 这个脚本把这类问题变成一道**没有依赖、跑得飞快、CI 里必过**的检查：
 * 扫出所有 .vue/.js/.ts 源码里的相对 import，逐个断言目标文件真实存在。
 *
 * 用法：
 *   node scripts/check-web-imports.mjs                 # 检查默认的目录
 *   node scripts/check-web-imports.mjs apps/web/src    # 只检查指定目录
 *
 * 退出码：0 = 全部可解析；1 = 有缺失（并逐条打印 文件:行）。
 */
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')

/** 要检查的目录（相对仓库根） */
const DEFAULT_ROOTS = ['apps/web/src', 'apps/desktop/ui/src']

/** 源码扩展名 */
const SOURCE_EXT = new Set(['.vue', '.js', '.mjs', '.ts', '.tsx', '.jsx'])

/** 解析目标时依次尝试的后缀（'' = 原样） */
const RESOLVE_EXT = ['', '.js', '.mjs', '.ts', '.tsx', '.jsx', '.vue', '.json']

/** 当目标是目录时，尝试的入口文件名 */
const INDEX_FILES = ['index.js', 'index.mjs', 'index.ts', 'index.tsx', 'index.vue']

/** 匹配 import/export-from/动态 import 的说明符 */
const IMPORT_RE = /(?:\bfrom\s*|\bimport\s*\(\s*|\bimport\s+)(['"])([^'"]+)\1/g

/** 这些不是相对路径，直接跳过 */
function isBare(spec) {
  return (
    !spec.startsWith('.') &&
    !spec.startsWith('/') &&
    !spec.startsWith('@/')
  )
}

function walk(dir, out = []) {
  let entries
  try {
    entries = fs.readdirSync(dir, { withFileTypes: true })
  } catch {
    return out
  }
  for (const entry of entries) {
    const full = path.join(dir, entry.name)
    if (entry.isDirectory()) {
      if (entry.name === 'node_modules' || entry.name === 'dist') continue
      walk(full, out)
    } else if (SOURCE_EXT.has(path.extname(entry.name))) {
      out.push(full)
    }
  }
  return out
}

/** 找到别名 @/ 对应的源码根 */
function aliasBaseFor(file) {
  const rel = path.relative(ROOT, file)
  if (rel.startsWith('apps' + path.sep + 'web' + path.sep)) {
    return path.join(ROOT, 'apps', 'web', 'src')
  }
  if (rel.startsWith('apps' + path.sep + 'desktop' + path.sep + 'ui' + path.sep)) {
    return path.join(ROOT, 'apps', 'desktop', 'ui', 'src')
  }
  return null
}

function resolveSpec(spec, fromFile) {
  let target
  if (spec.startsWith('@/')) {
    const base = aliasBaseFor(fromFile)
    if (!base) return null
    target = path.join(base, spec.slice(2))
  } else if (spec.startsWith('/')) {
    target = path.join(ROOT, spec.slice(1))
  } else {
    target = path.resolve(path.dirname(fromFile), spec)
  }
  for (const ext of RESOLVE_EXT) {
    const candidate = target + ext
    try {
      if (fs.statSync(candidate).isFile()) return candidate
    } catch {
      /* 继续试下一个 */
    }
  }
  for (const index of INDEX_FILES) {
    const candidate = path.join(target, index)
    try {
      if (fs.statSync(candidate).isFile()) return candidate
    } catch {
      /* 继续试下一个 */
    }
  }
  return null
}

function rel(file) {
  return path.relative(ROOT, file).split(path.sep).join('/')
}

function main() {
  const roots = process.argv.slice(2).length ? process.argv.slice(2) : DEFAULT_ROOTS
  const missing = []
  let scanned = 0
  let checked = 0

  for (const root of roots) {
    const abs = path.isAbsolute(root) ? root : path.join(ROOT, root)
    if (!fs.existsSync(abs)) {
      console.error('目录不存在：' + root)
      process.exit(2)
    }
    for (const file of walk(abs)) {
      scanned++
      const text = fs.readFileSync(file, 'utf8')
      IMPORT_RE.lastIndex = 0
      let match
      while ((match = IMPORT_RE.exec(text)) !== null) {
        const spec = match[2]
        if (isBare(spec)) continue
        checked++
        if (!resolveSpec(spec, file)) {
          const line = text.slice(0, match.index).split('\n').length
          missing.push({ file: rel(file), line, spec })
        }
      }
    }
  }

  if (missing.length) {
    console.error('发现 ' + missing.length + ' 条无法解析的相对 import：')
    for (const item of missing) {
      console.error('  ' + item.file + ':' + item.line + "  ->  " + item.spec)
    }
    console.error('')
    console.error('这些模块文件不存在。修好之前不要把引用它们的页面挂上路由 ——')
    console.error('Vite 只打包「从入口可达」的模块，挂上路由才会暴露构建失败。')
    process.exit(1)
  }
  console.log(
    '相对 import 检查通过：扫描 ' + scanned + ' 个源文件，校验 ' + checked + ' 条相对 import，全部可解析。'
  )
}

main()
