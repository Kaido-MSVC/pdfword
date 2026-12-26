"""產生 licenses/THIRD-PARTY-NOTICES.txt：列出隨程式散布的 Rust crate 及其授權條文。

只納入 x86_64-pc-windows-msvc 一般相依（不含 build／dev 相依與 proc-macro）。
相同的授權條文只輸出一次，並列出使用該條文的 crate。
用法：python -I scripts/gen-notices.py（在專案根目錄執行）
"""
import hashlib
import json
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.path.join(ROOT, 'licenses', 'THIRD-PARTY-NOTICES.txt')
TARGET = 'x86_64-pc-windows-msvc'
LICENSE_DIR = os.environ.get('PDFWORD_LICENSE_DIR', r'D:\licenses')
# 允許的授權（SPDX 運算式中至少要有一個選項在此清單內）
PERMISSIVE = {'MIT', 'Apache-2.0', 'BSD-2-Clause', 'BSD-3-Clause', 'ISC', 'Zlib', '0BSD', 'Unlicense',
              'BSL-1.0', 'CC0-1.0', 'Unicode-3.0', 'Unicode-DFS-2016', 'LicenseRef-Slint-Royalty-free-2.0'}

# 個別套件另外允許的授權，其他套件仍依上方清單檢查
PACKAGE_LICENSES = {'jpeg-encoder': {'IJG'}}
# 套件把部分授權聲明放在原始碼開頭的註解，需一併收錄
SOURCE_NOTICES = {'jpeg-encoder': ('src/fdct.rs', "Independent JPEG Group")}
# 同一倉庫的子套件沒有自己的授權檔，採用倉庫根目錄的條文
LICENSE_FROM = {'stardust-sea-pdf-engine': os.path.join('..', '..')}


def run(*args):
    return subprocess.run(args, cwd=ROOT, capture_output=True, text=True, encoding='utf-8', check=True).stdout


def shipped_packages():
    out = run('cargo', 'tree', '--locked', '--offline', '-e', 'normal,no-proc-macro',
              '--target', TARGET, '--prefix', 'none', '-f', '{p}')
    packages = set()
    for line in out.splitlines():
        match = re.match(r'(\S+) v(\S+)', line.strip())
        if match and match.group(1) != 'pdfword':
            packages.add((match.group(1), match.group(2)))
    return sorted(packages)


def license_ok(expr, extra=frozenset()):
    """每個 AND 子句都至少要有一個允許的選項"""
    if not expr:
        return False
    expr = expr.replace('/', ' OR ').replace('(', ' ').replace(')', ' ')
    for clause in re.split(r'\s+AND\s+', expr):
        opts = [o.strip() for o in re.split(r'\s+OR\s+', clause) if o.strip()]
        opts = [re.sub(r'\s+WITH\s+.*', '', o) for o in opts]
        if not any(o in PERMISSIVE or o in extra for o in opts):
            return False
    return True


def license_texts(pkg_dir):
    """套件根目錄的 LICENSE*／COPYING*／NOTICE* 檔，以及 LICENSES/ 子資料夾內的檔案"""
    paths = []
    for f in sorted(os.listdir(pkg_dir)):
        full = os.path.join(pkg_dir, f)
        if os.path.isfile(full) and f.upper().startswith(('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'UNLICENSE')):
            paths.append(full)
        elif os.path.isdir(full) and f.upper() in ('LICENSES', 'LICENSE'):
            for g in sorted(os.listdir(full)):
                # Slint 的 LICENSES 內含 GPL 與商業授權，只取本專案採用的 Royalty-free 條文
                if 'slint' in os.path.basename(pkg_dir).lower() and 'ROYALTY-FREE' not in g.upper():
                    continue
                paths.append(os.path.join(full, g))
    texts = []
    for n in paths:
        with open(n, encoding='utf-8', errors='replace') as fh:
            texts.append(fh.read().strip())
    return texts


def source_notice(name, pkg_dir):
    """原始碼開頭區塊註解內的授權聲明；找不到預期內容時中止，避免漏附"""
    path, marker = SOURCE_NOTICES[name]
    with open(os.path.join(pkg_dir, path), encoding='utf-8') as fh:
        match = re.match(r'/\*(.*?)\*/', fh.read(), re.S)
    if not match or marker not in match.group(1):
        sys.exit(f'{name} 的 {path} 找不到授權聲明')
    return '\n'.join(re.sub(r'^ \* ?', '', line).rstrip() for line in match.group(1).splitlines()).strip()


def standard_license(identifier):
    with open(os.path.join(LICENSE_DIR, f'{identifier}.txt'), encoding='utf-8') as file:
        return file.read().strip()


# 套件發佈檔缺少授權時，保留相同來源提交的著作權資訊。
UPSTREAM_NOTICES = {
    'taffy': 'Contributions remain copyright of their original authors. '
             'Forked from stretch, copyright 2018 Visly Inc.',
}


def main():
    meta = json.loads(run('cargo', 'metadata', '--locked', '--offline', '--format-version', '1', '--filter-platform', TARGET))
    by_id = {(p['name'], p['version']): p for p in meta['packages']}
    shipped = shipped_packages()

    bad = []
    groups = {}       # 條文雜湊 → (條文, [crate])
    no_text = []
    for name, ver in shipped:
        p = by_id.get((name, ver))
        if not p:
            continue
        lic = p.get('license') or ''
        if name.startswith(('slint', 'i-slint')):
            lic_used = 'LicenseRef-Slint-Royalty-free-2.0'
        else:
            lic_used = lic
        if not license_ok(lic_used, PACKAGE_LICENSES.get(name, frozenset())):
            bad.append(f'{name} {ver}: {lic}')
        pkg_dir = os.path.dirname(p['manifest_path'])
        texts = license_texts(os.path.join(pkg_dir, LICENSE_FROM.get(name, '')))
        if name in SOURCE_NOTICES:
            texts.append(source_notice(name, pkg_dir))
        label = f'{name} {ver}（{lic_used}）'
        if not texts:
            authors = UPSTREAM_NOTICES.get(name) or '、'.join(p.get('authors') or []) or '見套件原始碼'
            no_text.append(f'{label} — 著作權人：{authors}')
            continue
        for t in texts:
            h = hashlib.sha256(t.encode()).hexdigest()
            groups.setdefault(h, (t, []))[1].append(label)

    if bad:
        print('發現非寬鬆授權的相依套件：', *bad, sep='\n  ')
        sys.exit(1)

    os.makedirs(os.path.dirname(OUT), exist_ok=True)
    with open(OUT, 'w', encoding='utf-8', newline='\r\n') as f:
        f.write('PDF 轉 Word — 第三方元件授權聲明\n')
        f.write('=' * 60 + '\n\n')
        f.write('本程式使用 Slint 1.19.1，依 Slint Royalty-free License 2.0 授權使用（於「說明 → 關於」顯示 AboutSlint）。\n')
        if any(name == 'jpeg-encoder' for name, _ in shipped):
            f.write('This software is based in part on the work of the Independent JPEG Group.\n')
        f.write('\n')
        f.write(f'以下列出隨程式散布的 {len(shipped)} 個 Rust crate。相同的授權條文只列一次。\n\n')
        if no_text:
            f.write('-' * 60 + '\n套件未附授權檔，授權依其 SPDX 宣告：\n')
            for l in no_text:
                f.write(f'  {l}\n')
            f.write('\n')
        for t, crates in sorted(groups.values(), key=lambda g: -len(g[1])):
            f.write('-' * 60 + '\n適用於：\n')
            for c in sorted(set(crates)):
                f.write(f'  {c}\n')
            f.write('\n' + t + '\n\n')
        f.write('=' * 60 + '\n標準授權條文（供上方「未附授權檔」的套件適用）\n' + '=' * 60 + '\n\n')
        mit = standard_license('MIT').replace('Copyright (c) <year> <copyright holders>',
                                              'Copyright notices: see the applicable package above.')
        f.write(mit + '\n\n')
        f.write('-' * 60 + '\n' + standard_license('BSL-1.0') + '\n\n')
        f.write('-' * 60 + '\n' + standard_license('Apache-2.0') + '\n')
    print(f'已寫入 {OUT}：{len(shipped)} 個 crate、{len(groups)} 種條文、{len(no_text)} 個未附授權檔')


if __name__ == '__main__':
    main()
