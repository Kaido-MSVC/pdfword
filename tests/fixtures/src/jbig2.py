"""產生 JBIG2 掃描檔的合成 PDF，影像為自製的雜訊圖樣。用法：python jbig2.py <輸出資料夾>

影像資料取自 stardust-sea-pdf 的合成樣本 generic-t0（算術編碼的一般區域，77 × 53 像素）。
只用 Python 標準函式庫，重跑得到相同檔案。
"""

import base64
import struct
import sys
from pathlib import Path

WIDTH, HEIGHT = 77, 53
SCAN = base64.b64decode(
    "AAAAADAAAQAAABMAAABNAAAANQAAAAAAAAAAAAAAAAAAASYAAQAAASoAAABNAAAANQAAAAAAAAAAAAAD//3/Av7+/lihT6Nq"
    "Zjh6CL2g75c/+blnMxMU7Iu1v1eLYlj6qjBIOhwI+9Tx9I7VdswmZR38G/39qO4MsMaym5aWTEELPYzmUxXXKe389f9dllU4"
    "uTDeF3EdsUm8vCueE3QS8JrgVRqde4YTQPyXwowD+WR3a3XTEWj34RrhfildVRIc2Rci5hNRHnafNjHNNSXpV6sExekgLAcc"
    "uFeX/KG/CtHuyVX9AlzMuF+9UO+WuDHAJqzHgaENoFJ6MYdw4bVeyS8HzwvB5XbhIF20ktn5DIfL7GFC6n1vW41RBtx37Ng/"
    "rSh4EDpsl8bw/zjLMKcGtkt/En9Zc1olABsRlVDiRSjR5LJ4/ETuCiafkRz3wGS9f/+s"
)
# 第二個區段（一般區域）的旗標位置：頁面區段 30 個位元組、區段標頭 11 個、區域資訊 17 個
FLAGS = 30 + 11 + 17
# T.88 於 2003 年後增補的 12 個 AT 像素範本，stardust-sea-pdf 不支援
EXTENDED = 0x10
# 取預設位置時，參考的像素與範本 0 相同，因此算術編碼的資料不變
ADAPTIVE = [
    (-2, 0), (0, -2), (-2, -1), (-1, -2), (1, -2), (2, -1),
    (-3, 0), (-4, 0), (2, -2), (3, -1), (-2, -2), (-3, -1),
]
# 第二個區段標頭內的資料長度
LENGTH = 30 + 7


def pdf(image: bytes) -> bytes:
    """一頁只有一張滿版圖片，沒有文字層。"""
    content = b"q 612 0 0 792 0 0 cm /I Do Q"
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R"
        b" /Resources << /XObject << /I 5 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n%s\nendstream" % (len(content), content),
        b"<< /Type /XObject /Subtype /Image /Width %d /Height %d /ColorSpace /DeviceGray"
        b" /BitsPerComponent 1 /Filter /JBIG2Decode /Length %d >>\nstream\n%s\nendstream"
        % (WIDTH, HEIGHT, len(image), image),
    ]
    output = bytearray(b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for number, body in enumerate(objects, 1):
        offsets.append(len(output))
        output += b"%d 0 obj\n%s\nendobj\n" % (number, body)
    xref = len(output)
    output += b"xref\n0 %d\n0000000000 65535 f \n" % (len(objects) + 1)
    output += b"".join(b"%010d 00000 n \n" % offset for offset in offsets)
    output += b"trailer\n<< /Size %d /Root 1 0 R >>\n" % (len(objects) + 1)
    output += b"startxref\n%d\n%%%%EOF\n" % xref
    return bytes(output)


def main(target: Path) -> None:
    assert SCAN[FLAGS] == 0, "一般區域的旗標應為範本 0"
    # 旗標之後原本是 4 個 AT 像素，每個 2 位元組
    pixels = b"".join(struct.pack("bb", *pixel) for pixel in ADAPTIVE)
    extended = bytearray(SCAN[:FLAGS] + bytes([EXTENDED]) + pixels + SCAN[FLAGS + 9 :])
    length = int.from_bytes(SCAN[LENGTH : LENGTH + 4], "big") + len(pixels) - 8
    extended[LENGTH : LENGTH + 4] = length.to_bytes(4, "big")
    (target / "jbig2-scan.pdf").write_bytes(pdf(SCAN))
    (target / "jbig2-extended.pdf").write_bytes(pdf(bytes(extended)))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
