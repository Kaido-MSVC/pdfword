"""產生 licenses/THIRD-PARTY-NOTICES.txt：列出隨程式散布的 Rust crate 及其授權條文。

只納入 x86_64-pc-windows-msvc 一般相依（不含 build／dev 相依與 proc-macro）。
相同的授權條文只輸出一次，並列出使用該條文的 crate。
套件內有名稱像授權聲明、但沒有收錄也沒有列在 EXCLUDED_FILES 的檔案時中止，由人判斷是否需要收錄。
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

# 套件根目錄中要收錄的檔名開頭（不分大小寫）
NOTICE_PREFIXES = ('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'UNLICENSE', 'COPYRIGHT', 'AUTHORS', 'THIRD-PARTY')
# 名稱像授權聲明的檔案，用來找出沒有收錄的項目
NOTICE_LIKE = re.compile(r'licen[sc]e|copying|copyright|notice|third.?party|patents|credits|authors|attribution|'
                         r'(^|[\\/._-])ofl([\\/._-]|$)', re.I)
# 程式與資料檔，不是授權聲明
NOT_NOTICES = ('.rs', '.py', '.toml', '.json', '.slint', '.svg', '.png')
_SLINT_OPTION = '本專案採用 Royalty-free 授權，不採用 Slint 的這個選項'
_JPEG_DECODER = '聲明已包含在 stardust-sea-pdf 的 THIRD-PARTY-NOTICES.md，採用 MIT'
# 確認過不需要收錄的檔案：(套件, 相對路徑) → 理由。套件為 '*' 時適用於名稱含 slint 的所有套件
EXCLUDED_FILES = {
    ('*', 'LICENSES/GPL-3.0-only.txt'): _SLINT_OPTION,
    ('*', 'LICENSES/LicenseRef-Slint-Software-3.0.md'): _SLINT_OPTION,
    ('i-slint-common', 'sharedfontique/Inter-VariableFont.ttf.license'):
        'Inter 字型只用於 WebAssembly 與 QNX，Windows 執行檔不含',
    ('fontdb', 'tests/fonts/LICENSE.txt'): '測試用字型，沒有編入執行檔',
    ('keyboard-types', 'docs/ATTRIBUTION.md'): '說明文件的圖片，沒有編入執行檔',
    ('winit', 'docs/res/ATTRIBUTION.md'): '說明文件的圖片，沒有編入執行檔',
    ('rfd', 'src/backend/xdg_desktop_portal/window_identifier/LICENSE'): '只用於 Linux',
    ('tracing-core', 'src/spin/LICENSE'): '只用於停用 std 功能時，本專案啟用 std',
    ('stardust-sea-pdf', 'vendor/jpeg-decoder/LICENSE-APACHE'): _JPEG_DECODER,
    ('stardust-sea-pdf', 'vendor/jpeg-decoder/LICENSE-MIT'): _JPEG_DECODER,
}

# 「關於」視窗顯示的 Adobe 聲明，由 stardust-sea-pdf 的聲明擷取，編入執行檔
ADOBE_OUT = os.path.join(ROOT, 'licenses', 'ADOBE-NOTICES.txt')
ADOBE_SECTIONS = ('Adobe Core 14 font metrics', 'Adobe Glyph List', 'Adobe CMap resources',
                  'Adobe mapping resources for PDF')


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
    """套件根目錄中名稱符合 NOTICE_PREFIXES 的檔案，以及 LICENSES/ 子資料夾內的檔案"""
    # 結尾的分隔符號會讓 basename 變成空字串，下方的 Slint 篩選因此失效
    pkg_dir = os.path.normpath(pkg_dir)
    paths = []
    for f in sorted(os.listdir(pkg_dir)):
        full = os.path.join(pkg_dir, f)
        if os.path.isfile(full) and f.upper().startswith(NOTICE_PREFIXES) \
                and not f.lower().endswith(NOT_NOTICES):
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


def unhandled_files(name, pkg_dir, collected):
    """名稱像授權聲明，但沒有收錄也沒有排除理由的檔案"""
    found = []
    for folder, _, files in os.walk(pkg_dir):
        for f in files:
            full = os.path.join(folder, f)
            relative = os.path.relpath(full, pkg_dir).replace(os.sep, '/')
            if not NOTICE_LIKE.search(relative) or f.lower().endswith(NOT_NOTICES):
                continue
            if (name, relative) in EXCLUDED_FILES or 'slint' in name and ('*', relative) in EXCLUDED_FILES:
                continue
            with open(full, encoding='utf-8', errors='replace') as fh:
                if fh.read().strip() not in collected:
                    found.append(relative)
    return found


def adobe_notices(pkg_dir):
    """ssp 聲明中的 Adobe 各節；缺少任何一節，或出現未處理的新章節時中止"""
    with open(os.path.join(pkg_dir, 'THIRD-PARTY-NOTICES.md'), encoding='utf-8') as fh:
        sections = re.split(r'^## ', fh.read(), flags=re.M)[1:]
    adobe = {s.split('\n', 1)[0].strip(): s for s in sections if 'adobe' in s.split('\n', 1)[0].lower()}
    if set(adobe) != set(ADOBE_SECTIONS):
        sys.exit(f'stardust-sea-pdf 的 Adobe 聲明與 ADOBE_SECTIONS 不符：{sorted(adobe)}')
    texts = (re.sub(r'^```.*\n', '', adobe[title] + '\n', flags=re.M).strip() for title in ADOBE_SECTIONS)
    return '\n\n'.join(texts) + '\n'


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
    unhandled = []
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
        unhandled += [f'{name} {ver}: {f}' for f in unhandled_files(name, pkg_dir, set(texts))]
        if name == 'stardust-sea-pdf':
            adobe = adobe_notices(pkg_dir)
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
    if unhandled:
        print('發現未處理的授權檔案，請確認後收錄或加入 EXCLUDED_FILES：', *unhandled, sep='\n  ')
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
    current = None
    if os.path.exists(ADOBE_OUT):
        with open(ADOBE_OUT, encoding='utf-8') as f:
            current = f.read()
    if current != adobe:
        with open(ADOBE_OUT, 'w', encoding='utf-8', newline='\n') as f:
            f.write(adobe)
        sys.exit(f'已更新 {ADOBE_OUT}。它會編入執行檔，請重新建置')

    print(f'已寫入 {OUT}：{len(shipped)} 個 crate、{len(groups)} 種條文、{len(no_text)} 個未附授權檔')


if __name__ == '__main__':
    main()
