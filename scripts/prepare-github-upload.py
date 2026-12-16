#!/usr/bin/env python3
"""生成脱敏导出树，并以导出树复检结果作为最终安全阻断依据。

用法：
  python scripts/prepare-github-upload.py [目标目录]
  python scripts/prepare-github-upload.py --self-test

自定义脱敏规则只从 CLASSMEMO_REDACTIONS（JSON 数组）或
CLASSMEMO_REDACTIONS_FILE（JSON 文件）读取。日志只输出规则编号和安全路径，
绝不回显凭据、匹配片段或自定义规则内容。
"""
import glob
import json
import os
import re
import shutil
import subprocess
import sys

SRC = os.path.realpath(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
DEFAULT_DST = os.path.join(SRC, 'target', 'upload-new')
SENTINEL = '.classmemo-upload-export'

EX_DIRS = {
    '.git', 'node_modules', 'target', '.workbuddy', 'memory', 'deploy',
    '旧版归档_在线平台', '.codeartsdoer', '.resultverify', 'pictures',
    'dist', 'dist-site', 'build', '.gradle', '.idea', 'keystore', 'digitalseven',
    '.arts', '.security',
}
# 只排掉 husky 自己生成的内部目录，保留 .husky/pre-commit ——
# 否则贡献者克隆公开仓库后没有 pre-commit 钩子。
EX_REL_DIRS = {'apps/server/data', '.husky/_'}
EX_FILES = {
    '.env', '.envrc', 'accounts.txt', 'store.json', 'classmemo.sqlite3',
    'keystore.properties', '.jwt-secret', '.jwt-refresh-secret', '.dm-key',
    'local.properties', 'src.tar.gz',
    # 本机生成物与导出标记：带了绝对路径或本地痕迹，不能进公开仓库
    'generate_pages.mjs', '.classmemo-upload-export',
}
# 审阅 / 修复记录类文件：**只留在本地仓库**，不进公开仓库。
# 里面写了线上服务器的真实 IP、真实班级名与运维目录布局，
# 即便 IP 会被通用规则脱敏，班级名与目录结构也不会 —— 不适合公开。
EX_NAME_PREFIXES = ('复审报告_', '修复记录_')

EX_SUFFIX = (
    '.log', '.sqlite', '.sqlite3', '.db', '.key', '.pem', '.pat', '.bak',
    '.jks', '.keystore', '.p12', '.pfx', '.bundle', '.wal', '.shm',
    '-wal', '-shm', '-journal',
    # 客户端发布产物：体积大且应从 GitHub Release 下载，不进源码树
    '.apk', '.exe', '.msi', '.appimage', '.zip',
)


def is_env_file(name):
    lower = name.lower()
    return (
        lower in {'.env', '.envrc'}
        or lower.startswith('.env.')
        or lower.endswith('.env')
        or '.env.' in lower
    )


def looks_like_mojibake_name(name):
    """判断文件名是否是「UTF-8 被按本地代码页（GBK/ANSI）解码」造成的乱码。

    这类名字一旦进了公开仓库，别人看到的就是乱码字节串，而且 Git 里存下来的
    就是坏名字，事后只能改历史才能修。这里在导出阶段直接拦下来。

    命中任一特征即判为乱码：
      1) 含替换字符 U+FFFD：解码时已经丢了字节；
      2) 含私用区字符（U+E000–U+F8FF）：GBK 把 UTF-8 当本地代码页解读时的产物；
      3) 把名字按 Latin-1/CP1252 还原成字节后能解出另一个非 ASCII 名字：
         说明原始字节其实是 UTF-8，名字被按单字节代码页解读过。
    """
    if not any(ord(ch) > 127 for ch in name):
        return False
    if '\ufffd' in name:
        return True
    if any(0xe000 <= ord(ch) <= 0xf8ff for ch in name):
        return True
    for codec in ('latin-1', 'cp1252'):
        try:
            raw = name.encode(codec)
        except (UnicodeError, LookupError):
            continue
        try:
            recovered = raw.decode('utf-8')
        except UnicodeDecodeError:
            continue
        if recovered != name and any(ord(ch) > 127 for ch in recovered):
            return True
    return False


def skip(name, isdir):
    if isdir:
        return name in EX_DIRS
    if name.startswith(EX_NAME_PREFIXES):
        return True
    lower = name.lower()
    return (
        name in EX_FILES
        or is_env_file(name)
        or lower.endswith(EX_SUFFIX)
    )


def is_within(path, parent):
    try:
        return os.path.commonpath([path, parent]) == parent
    except ValueError:
        return False


def normalized_relative(path):
    return os.path.relpath(path, SRC).replace(os.sep, '/')


def excluded_dir(path):
    relative = normalized_relative(path)
    return (
        os.path.basename(path) in EX_DIRS
        or relative in EX_REL_DIRS
        or any(relative.startswith(item + '/') for item in EX_REL_DIRS)
    )


def sensitive_tracked_path(path):
    normalized = path.replace('\\', '/')
    while normalized.startswith('./'):
        normalized = normalized[2:]
    parts = normalized.split('/')
    if not parts:
        return False
    if any(part in {'keystore', '.arts', '.security'} for part in parts[:-1]):
        return True
    if normalized == 'apps/server/data' or normalized.startswith('apps/server/data/'):
        return True
    return skip(parts[-1], False)


def load_rules():
    rules_file = os.environ.get('CLASSMEMO_REDACTIONS_FILE', '').strip()
    rules_raw = os.environ.get('CLASSMEMO_REDACTIONS', '').strip()
    try:
        if rules_file:
            with open(rules_file, encoding='utf-8') as handle:
                raw_rules = json.load(handle)
        elif rules_raw:
            raw_rules = json.loads(rules_raw)
        else:
            raw_rules = []
    except (OSError, UnicodeError, json.JSONDecodeError) as exc:
        raise ValueError('无法读取脱敏规则') from exc

    if not isinstance(raw_rules, list):
        raise ValueError('脱敏规则必须是 JSON 数组')
    rules = []
    for item in raw_rules:
        if not isinstance(item, dict):
            raise ValueError('每条脱敏规则必须是对象')
        find = item.get('find')
        replace = item.get('replace', '<REDACTED>')
        if not isinstance(find, str) or not find or not isinstance(replace, str):
            raise ValueError('脱敏规则需要非空字符串 find 和字符串 replace')
        rules.append({'find': find, 'replace': replace})
    return rules


def redact_assignment(match):
    return match.group(1) + match.group(2) + '<REDACTED>' + match.group(2)


# 名称是稳定的非敏感规则编号，自检日志只输出名称，不输出正则或命中内容。
GENERIC = [
    ('github-fine-grained-pat', re.compile(r'github_pat_[A-Za-z0-9_]{20,}'), '<REDACTED_PAT>'),
    ('github-classic-token', re.compile(r'\bgh[pousr]_[A-Za-z0-9]{20,}'), '<REDACTED_PAT>'),
    ('bcrypt-hash', re.compile(r'\$2[aby]\$\d{2}\$[./A-Za-z0-9]{53}'), '<REDACTED_BCRYPT>'),
    (
        'hardcoded-password',
        re.compile(
            r'(?i)(\b(?:password|passwd|pwd|password_hash|pw|hash)\b\s*[:=]\s*)'
            r'([\'"])[^\'"\r\n<>]{6,}\2'
        ),
        redact_assignment,
    ),
    (
        'private-key',
        re.compile(
            r'-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]{0,16384}?'
            r'-----END [A-Z ]*PRIVATE KEY-----'
        ),
        '<REDACTED_PRIVATE_KEY>',
    ),
    (
        'windows-user-path',
        re.compile(
            r'(?i)\b[A-Za-z]:[\\/]{1,2}Users[\\/]{1,2}'
            r'[A-Za-z0-9_.\-\u0080-\uffff]+'
        ),
        '<REDACTED_LOCAL_PATH>',
    ),
    (
        # 只匹配「绝对路径开头」的用户目录：前面不能是路径字符，
        # 否则 ./views/home/homeData 这类相对导入会被误伤
        # （曾把发布版的导入路径改坏，导致公开仓库的 CI 构建失败）。
        'posix-user-path',
        re.compile(r'(?<![A-Za-z0-9_.\\/-])/(?:home|root|Users)/[A-Za-z0-9_.\-\u0080-\uffff]+'),
        '<REDACTED_LOCAL_PATH>',
    ),
]
CHECK_EXTRA = [
    ('private-key-open', re.compile(r'-----BEGIN [A-Z ]*PRIVATE KEY-----')),
]
IPV4 = re.compile(r'\b(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})\b')


def is_public_ipv4(match):
    a, b, c, d = (int(part) for part in match.groups())
    if max(a, b, c, d) > 255:
        return False
    if a in {0, 10, 127, 255} or a >= 224:
        return False
    if a == 100 and 64 <= b <= 127:
        return False
    if a == 169 and b == 254:
        return False
    if a == 172 and 16 <= b <= 31:
        return False
    if a == 192 and b == 168:
        return False
    if a == 192 and b == 0 and c in {0, 2}:
        return False
    if a == 198 and b in {18, 19}:
        return False
    if (a, b, c) in {(198, 51, 100), (203, 0, 113)}:
        return False
    return True


def scrub_public_ip(text):
    def replace(match):
        if is_public_ipv4(match):
            return '<REDACTED_PUBLIC_IP>'
        return match.group(0)

    return IPV4.sub(replace, text)


def desensitize(text, rules):
    output = text
    for rule in rules:
        output = output.replace(rule['find'], rule['replace'])
    for _name, pattern, replacement in GENERIC:
        output = pattern.sub(replacement, output)
    return scrub_public_ip(output)


def safe_path(path, rules):
    return desensitize(path, rules).replace('\r', '?').replace('\n', '?')


def prepare_destination(dst):
    if os.path.dirname(dst) == dst:
        raise ValueError('目标目录不能是文件系统根目录')
    if is_within(SRC, dst):
        raise ValueError('目标目录不能是源码目录或其上级目录')
    if is_within(dst, SRC):
        first = os.path.relpath(dst, SRC).split(os.sep)[0]
        if first not in {'target', 'build', 'dist'}:
            raise ValueError('源码内目标目录只能位于 target、build 或 dist')

    if os.path.lexists(dst):
        if not os.path.isdir(dst) or os.path.islink(dst):
            raise ValueError('目标路径必须是普通目录')
        sentinel = os.path.join(dst, SENTINEL)
        if os.path.exists(sentinel):
            shutil.rmtree(dst)
        elif os.listdir(dst):
            raise ValueError('拒绝清空非本脚本生成的非空目录')
    os.makedirs(dst, exist_ok=True)
    with open(os.path.join(dst, SENTINEL), 'w', encoding='utf-8') as handle:
        handle.write('classmemo sanitized export\n')


def copy_export(dst, rules):
    copied = 0
    changed = 0
    for root, dirs, files in os.walk(SRC, topdown=True, followlinks=False):
        kept_dirs = []
        for directory in dirs:
            source_dir = os.path.join(root, directory)
            real_dir = os.path.realpath(source_dir)
            if real_dir == dst or os.path.islink(source_dir) or excluded_dir(source_dir):
                continue
            kept_dirs.append(directory)
        dirs[:] = kept_dirs

        relative_root = os.path.relpath(root, SRC)
        relative_root = '' if relative_root == '.' else relative_root
        for name in files:
            if skip(name, False):
                continue
            source = os.path.join(root, name)
            if os.path.islink(source):
                continue
            target = os.path.join(dst, relative_root, name)
            os.makedirs(os.path.dirname(target), exist_ok=True)
            shutil.copy2(source, target)
            copied += 1
            try:
                with open(target, encoding='utf-8', newline='') as handle:
                    text = handle.read()
            except (UnicodeDecodeError, OSError):
                continue
            clean = desensitize(text, rules)
            if clean != text:
                with open(target, 'w', encoding='utf-8', newline='') as handle:
                    handle.write(clean)
                changed += 1

    for pattern in (
        # 根目录的「检查Bug修复与功能…」系列报告含本机路径与线上地址，一律不带出去。
        # 注意通配要覆盖「…功能文档并修复版本问题…」这类后缀变体。
        '检查Bug修复与功能*.md',
        'docs/部署记录-*.md',
        'docs/data-model.md',
        'docs/浮窗重构与缺陷修复-*.md',
        'docs/浮窗对齐老版WPF-*.md',
        'apps/web/public/qr/*',
        # 旧版浮窗的验证截图：画面里有真实班级标题与用户界面，不公开
        'docs/浮窗重构-验证截图/*',
        # 技术对比报告逐字引用了「无许可证」第三方项目的源码、作者与上游 commit，
        # 无许可证等于保留所有权利，绝不能进公开仓库
        'docs/技术对比报告_digitalseven与班级门户_*.md',
    ):
        for path in glob.glob(os.path.join(dst, pattern), recursive=True):
            if os.path.isfile(path):
                os.remove(path)
    return copied, changed


def read_audit_text(path):
    with open(path, 'rb') as handle:
        raw = handle.read()
    text = raw.decode('utf-8', errors='ignore')
    if raw.startswith((b'\xff\xfe', b'\xfe\xff')):
        text += '\n' + raw.decode('utf-16', errors='ignore')
    return text


def audit_text(text, rules):
    labels = []
    for index, rule in enumerate(rules, 1):
        if rule['find'] in text:
            labels.append('rule:' + str(index))
    for name, pattern, _replacement in GENERIC:
        if pattern.search(text):
            labels.append('generic:' + name)
    for name, pattern in CHECK_EXTRA:
        if pattern.search(text):
            labels.append('generic:' + name)
    if any(is_public_ipv4(match) for match in IPV4.finditer(text)):
        labels.append('generic:public-ipv4')
    return labels


def audit_export(dst, rules):
    hits = []
    for root, dirs, files in os.walk(dst):
        dirs[:] = [directory for directory in dirs if not os.path.islink(os.path.join(root, directory))]
        for name in files:
            path = os.path.join(root, name)
            relative = os.path.relpath(path, dst)
            # 脚本自己放的标记文件：只用于识别「这个目录可以安全清空」，
            # 不是内容，发布前会删掉，不参与脱敏复检。
            if relative == SENTINEL:
                continue
            labels = []
            if skip(name, False):
                labels.append('excluded:sensitive-file')
            # 文件名（含目录名）一旦是乱码，公开仓库里就是乱码字节串，直接拦下
            for part in relative.replace('\\', '/').split('/'):
                if looks_like_mojibake_name(part):
                    labels.append('generic:mojibake-filename')
                    break
            try:
                text = relative + '\n' + read_audit_text(path)
            except OSError:
                hits.append((relative, 'unreadable:file'))
                continue
            labels.extend(audit_text(text, rules))
            for label in sorted(set(labels)):
                hits.append((relative, label))
    return hits


def check_tracked():
    try:
        result = subprocess.run(
            ['git', '-c', 'core.quotepath=false', 'ls-files'],
            cwd=SRC,
            capture_output=True,
            text=True,
            timeout=120,
            check=False,
        )
    except (OSError, subprocess.SubprocessError):
        print('GIT_CHECK_UNAVAILABLE 无法执行本地 git 体检；不替代导出树复检')
        return []
    if result.returncode != 0:
        print('GIT_CHECK_UNAVAILABLE 非 git 环境；不替代导出树复检')
        return []

    active = []
    pending_delete = []
    for path in result.stdout.splitlines():
        if not sensitive_tracked_path(path):
            continue
        if os.path.lexists(os.path.join(SRC, path)):
            active.append(path)
        else:
            pending_delete.append(path)
    return active, pending_delete


def self_test():
    rules = [{'find': 'synthetic-secret', 'replace': '<REDACTED_RULE>'}]
    # 样本一律用片段拼接：本文件自身会被发布前的脱敏规则扫描，
    # 若把可命中的字面量直接写进源码，脚本会被自己的规则改写导致自检失效。
    samples = [
        'github_pat_' + 'A' * 24,
        'ghp_' + 'B' * 24,
        '-----BEGIN ' + 'PRIVATE KEY-----\nsynthetic\n-----END ' + 'PRIVATE KEY-----',
        '$2a$10$' + 'C' * 53,
        'password' + ' = "synthetic-password"',
        'C:' + '\\\\Users\\\\synthetic\\\\file.txt',
        '/home' + '/synthetic/file.txt',
        '8.8' + '.8.8',
        'synthetic-secret',
    ]
    for sample in samples:
        if not audit_text(sample, rules):
            raise AssertionError('synthetic input was not detected')
        clean = desensitize(sample, rules)
        if audit_text(clean, rules):
            raise AssertionError('synthetic input was not fully redacted')
    private = '127.0.0.1 192.168.1.10 172.16.0.1 10.0.0.1'
    if desensitize(private, rules) != private:
        raise AssertionError('private addresses must remain unchanged')
    for name, _pattern, _replacement in GENERIC:
        if not name:
            raise AssertionError('generic rules need stable labels')
    # 文件名乱码检测：正常名字不能误伤，典型乱码必须拦住
    for legit in ('公告-3.6.3.md', 'api-contract.md', '技术对比报告_digitalseven与班级门户_v3.6.29.md'):
        if looks_like_mojibake_name(legit):
            raise AssertionError('legit filename was flagged as mojibake')
    utf8_bytes = '公告-3.6.3.md'.encode('utf-8')
    for codec in ('gb18030', 'latin-1'):
        try:
            mangled = utf8_bytes.decode(codec)
        except UnicodeDecodeError:
            continue
        if not looks_like_mojibake_name(mangled):
            raise AssertionError('mojibake filename was not detected')
    if not looks_like_mojibake_name(utf8_bytes.decode('gbk', errors='replace')):
        raise AssertionError('lossy mojibake filename was not detected')
    print('SELF_TEST ok=' + str(len(samples) + 1))


def main(argv):
    if argv == ['--self-test']:
        self_test()
        return 0
    if len(argv) > 1 or (argv and argv[0].startswith('--')):
        print('用法：python scripts/prepare-github-upload.py [目标目录|--self-test]')
        return 2

    try:
        rules = load_rules()
        dst = os.path.realpath(os.path.abspath(argv[0])) if argv else DEFAULT_DST
        prepare_destination(dst)
        copied, changed = copy_export(dst, rules)
        hits = audit_export(dst, rules)
    except ValueError as exc:
        print('EXPORT_FAILED ' + str(exc))
        return 2
    except OSError:
        print('EXPORT_FAILED 文件系统操作失败；未输出路径或异常详情')
        return 2

    display_dst = normalized_relative(dst) if is_within(dst, SRC) else '<external-export-dir>'
    print(f'copied={copied} desensitized={changed} -> {safe_path(display_dst, rules)}')
    print('HITS', len(hits))
    for path, label in hits[:20]:
        print('  ', safe_path(path, rules), label)

    tracked = check_tracked()
    active = tracked[0] if tracked else []
    pending_delete = tracked[1] if tracked else []
    if active:
        print('TRACKED_SENSITIVE', len(active))
        for path in active[:20]:
            print('  ', safe_path(path, rules))
    if pending_delete:
        print('TRACKED_SENSITIVE_PENDING_DELETE', len(pending_delete))
        print('  本地历史敏感文件已删除、待提交清理；不阻断已脱敏导出，仓库历史仍须另行清理')
    if active:
        print('EXPORT_BLOCKED 存在仍被 git 跟踪且未删除的敏感文件')
    elif hits:
        print('EXPORT_BLOCKED 导出树自检未通过')
    else:
        print('EXPORT_OK 导出树已通过最终复检')
    return 1 if hits or active else 0


if __name__ == '__main__':
    try:
        sys.exit(main(sys.argv[1:]))
    except Exception:
        # 防止未预期异常把规则、环境变量或本机路径通过堆栈打印出来。
        print('EXPORT_FAILED 未预期错误；为保护敏感信息未输出堆栈')
        sys.exit(2)
