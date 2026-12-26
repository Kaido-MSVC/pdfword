"""由 jpeg2000.pdf 與 aes-256.pdf 產生不支援的變化。用法：python unsupported.py <stardust 資料夾>

只改寫標記，長度不變。只用 Python 標準函式庫，重跑得到相同檔案。
"""

import sys
from pathlib import Path


def main(folder: Path) -> None:
    image = bytearray((folder / "jpeg2000.pdf").read_bytes())
    # COD 標記的第 12 位元組是碼塊的編碼方式，0x40 為高通量編碼（HTJ2K）
    image[image.index(b"\xff\x52\x00\x0c") + 12] |= 0x40
    (folder / "jpeg2000-high-throughput.pdf").write_bytes(image)

    sealed = (folder / "aes-256.pdf").read_bytes()
    assert sealed.count(b"/Filter /Standard") == 1, "應只有一個加密字典"
    # 自訂的安全處理程式
    (folder / "custom-security.pdf").write_bytes(sealed.replace(b"/Filter /Standard", b"/Filter /Synthetc"))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
