import { execFileSync } from 'node:child_process'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { expect, it } from 'vitest'

it('种子脚本在非空目录生成独立数据，原文件不变，账号序号覆盖最大 ID', () => {
  const dir = mkdtempSync(join(tmpdir(), 'classmemo-seed-'))
  try {
    const original = join(dir, 'store.json')
    writeFileSync(original, 'keep')
    const output = execFileSync(process.execPath, [resolve('../../scripts/seed-vue-dev.mjs')], {
      env: { ...process.env, SEED_PASSWORD: 'fixture', SEED_HASH: 'fixture', SEED_DATA_DIR: dir },
      encoding: 'utf8',
      stdio: 'pipe',
    })
    expect(readFileSync(original, 'utf8')).toBe('keep')
    const path = output.trim().replace(/^SEEDED: /, '')
    const data = JSON.parse(readFileSync(path, 'utf8'))
    expect(data.seq.users).toBe(Math.max(...data.users.map((u) => u.id)))
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})
