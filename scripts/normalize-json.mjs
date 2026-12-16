#!/usr/bin/env node
/* JSON 归一化：把任意来源的 JSON 统一成 prettier 的口径（2 空格缩进、冒号后单空格、LF 结尾、无 BOM）。
 *
 * 为什么需要它：
 *   · PowerShell 的 ConvertTo-Json 默认输出 4 空格缩进 + 冒号后两个空格 + CRLF；
 *   · PowerShell 5.1 的 Set-Content -Encoding UTF8 还会写 BOM；
 *   · 这些产物（客户端下载清单）会被 pre-commit 的 prettier --check 拦下，
 *     也会让部分 JSON 解析器直接报 "Unexpected UTF-8 BOM"。
 *
 * 用法：
 *   ... | node scripts/normalize-json.mjs <输出文件>   # 写文件
 *   ... | node scripts/normalize-json.mjs              # 输出到 stdout
 */
import fs from 'node:fs';

const BOM = 0xfeff;
const chunks = [];
for await (const chunk of process.stdin) chunks.push(chunk);
let text = Buffer.concat(chunks).toString('utf8');

// 去掉可能出现在开头（PowerShell 读 BOM 文件时会把 BOM 当成一个字符）的 BOM
while (text.length > 0 && text.charCodeAt(0) === BOM) text = text.slice(1);
text = text.replace(/^\s+/, '');

let parsed;
try {
  parsed = JSON.parse(text);
} catch (error) {
  console.error('normalize-json: 输入不是合法 JSON：' + error.message);
  process.exit(1);
}

const out = JSON.stringify(parsed, null, 2) + '\n';
const target = process.argv[2];
if (target) {
  fs.writeFileSync(target, out, 'utf8');
} else {
  process.stdout.write(out);
}
