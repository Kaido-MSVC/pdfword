"""產生英文 MSI 授權頁，保留專案原有授權條文與第三方聲明。"""
import os

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))

TEXT = """pdfword

The following MIT License applies to the pdfword project code.

{project_license}

Third-party software is subject to its own license terms. This package includes Slint 1.18.1 under the Slint Royalty-free License 2.0, PDFium ({pdfium_version}), and Rust libraries.
Their license terms and copyright notices are supplied in the licenses directory."""


def esc(s):
    out = []
    for ch in s:
        o = ord(ch)
        if ch == '\n':
            out.append('\\par\n')
        elif ch in '\\{}':
            out.append('\\' + ch)
        elif o < 128:
            out.append(ch)
        else:
            out.append('\\u%d?' % (o if o < 32768 else o - 65536))
    return ''.join(out)


with open(os.path.join(ROOT, 'LICENSE'), encoding='utf-8') as file:
    project_license = file.read().strip()
with open(os.path.join(ROOT, 'vendor', 'pdfium', 'VERSION'), encoding='ascii') as file:
    version = dict(line.strip().split('=', 1) for line in file if '=' in line)
pdfium_version = '.'.join(version[part] for part in ('MAJOR', 'MINOR', 'BUILD', 'PATCH'))
text = TEXT.format(project_license=project_license, pdfium_version=pdfium_version)
rtf = '{\\rtf1\\ansi\\ansicpg1252\\deff0{\\fonttbl{\\f0 Segoe UI;}}\\f0\\fs18\n' + esc(text) + '\\par\n}'
path = os.path.join(ROOT, 'installer', 'license.rtf')
with open(path, 'w', encoding='ascii') as f:
    f.write(rtf)
