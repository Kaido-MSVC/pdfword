"""產生權限測試用的合成 PDF，內容為自製的一行文字。用法：python permissions.py <輸出資料夾>

使用者密碼為空，擁有者密碼不公開也不需要。只用 Python 標準函式庫，金鑰與 IV 固定，重跑得到相同檔案。
"""

import hashlib
import sys
from pathlib import Path

PAD = bytes.fromhex("28bf4e5e4e758a4164004e56fffa01082e2e00b6d0683e802f0ca9fe6453697a")
FILE_ID = bytes(range(16))
CONTENT = b"BT /F1 18 Tf 72 700 Td (Synthetic permission sample text) Tj ET"
# 第 5 位元為複製，第 3 與第 12 位元為列印。其餘權限（包含第 10 位元的無障礙存取）保持開放。
NO_COPY = -4 & ~(1 << 4)
NO_PRINT = -4 & ~(1 << 2) & ~(1 << 11)
ALLOW_ALL = -4


def rc4(key: bytes, data: bytes) -> bytes:
    state = list(range(256))
    j = 0
    for i in range(256):
        j = (j + state[i] + key[i % len(key)]) % 256
        state[i], state[j] = state[j], state[i]
    output = bytearray()
    i = j = 0
    for byte in data:
        i = (i + 1) % 256
        j = (j + state[i]) % 256
        state[i], state[j] = state[j], state[i]
        output.append(byte ^ state[(state[i] + state[j]) % 256])
    return bytes(output)


def double(value: int) -> int:
    return (value << 1) ^ (0x11B if value & 0x80 else 0)


def sbox() -> list[int]:
    table = [0x63] * 256
    p = q = 1
    while True:
        p = p ^ double(p)
        q ^= q << 1
        q ^= q << 2
        q ^= q << 4
        q &= 0xFF
        if q & 0x80:
            q ^= 0x09
        rotated = [q << n | q >> (8 - n) for n in range(5)]
        table[p] = (rotated[0] ^ rotated[1] ^ rotated[2] ^ rotated[3] ^ rotated[4] ^ 0x63) & 0xFF
        if p == 1:
            return table


SBOX = sbox()


def aes_block(key: bytes, block: bytes) -> bytes:
    """AES-256 加密一個區塊。"""
    words = [list(key[i : i + 4]) for i in range(0, 32, 4)]
    constant = 1
    for i in range(8, 60):
        word = list(words[-1])
        if i % 8 == 0:
            word = [SBOX[b] for b in word[1:] + word[:1]]
            word[0] ^= constant
            constant = double(constant)
        elif i % 8 == 4:
            word = [SBOX[b] for b in word]
        words.append([a ^ b for a, b in zip(words[i - 8], word)])
    keys = [sum(words[i : i + 4], []) for i in range(0, 60, 4)]
    state = [a ^ b for a, b in zip(block, keys[0])]
    for turn in range(1, 15):
        state = [SBOX[state[(i + 4 * (i % 4)) % 16]] for i in range(16)]
        if turn < 14:
            mixed = []
            for c in range(0, 16, 4):
                a = state[c : c + 4]
                mixed += [
                    double(a[i]) ^ double(a[(i + 1) % 4]) ^ a[(i + 1) % 4] ^ a[(i + 2) % 4] ^ a[(i + 3) % 4]
                    for i in range(4)
                ]
            state = mixed
        state = [a ^ b for a, b in zip(state, keys[turn])]
    return bytes(state)


def aes_cbc(key: bytes, iv: bytes, data: bytes) -> bytes:
    output = b""
    for i in range(0, len(data), 16):
        iv = aes_block(key, bytes(a ^ b for a, b in zip(data[i : i + 16], iv)))
        output += iv
    return output


def pdf(content: bytes, trailer: bytes = b"") -> bytes:
    bodies = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R "
        b"/Resources << /Font << /F1 5 0 R >> >> >>",
        b"<< /Length %d >>\nstream\n%s\nendstream" % (len(content), content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    data = bytearray(b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n")
    offsets = []
    for number, body in enumerate(bodies, 1):
        offsets.append(len(data))
        data += b"%d 0 obj\n%s\nendobj\n" % (number, body)
    start = len(data)
    data += b"xref\n0 6\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % at for at in offsets)
    data += b"trailer\n<< /Size 6 /Root 1 0 R %s>>\nstartxref\n%d\n%%%%EOF\n" % (trailer, start)
    return bytes(data)


def hexed(data: bytes) -> bytes:
    return b"<" + data.hex().encode() + b">"


def rc4_128(permissions: int) -> bytes:
    """V2 R3。"""
    owner = bytes(range(32))
    allowed = (permissions & 0xFFFFFFFF).to_bytes(4, "little")
    key = hashlib.md5(PAD + owner + allowed + FILE_ID).digest()
    for _ in range(50):
        key = hashlib.md5(key).digest()
    user = hashlib.md5(PAD + FILE_ID).digest()
    for turn in range(20):
        user = rc4(bytes(byte ^ turn for byte in key), user)
    sealed = rc4(hashlib.md5(key + (4).to_bytes(3, "little") + bytes(2)).digest(), CONTENT)
    return pdf(sealed, b"/ID [%s %s] /Encrypt << /Filter /Standard /V 2 /R 3 /Length 128 /P %d /O %s /U %s >> " % (
        hexed(FILE_ID), hexed(FILE_ID), permissions, hexed(owner), hexed(user + bytes(16)),
    ))


def aes_256(permissions: int, sealed: int | None = None) -> bytes:
    """V5 R5。`sealed` 是加密保存在 `Perms` 的權限，省略時與 `P` 一致。"""
    key, zero = bytes(range(32)), bytes(16)
    check, salt = b"checksum", b"key-salt"
    user = hashlib.sha256(check).digest() + check + salt
    user_key = aes_cbc(hashlib.sha256(salt).digest(), zero, key)
    secret = b"synthetic owner"
    owner = hashlib.sha256(secret + check + user).digest() + check + salt
    owner_key = aes_cbc(hashlib.sha256(secret + salt + user).digest(), zero, key)
    allowed = ((permissions if sealed is None else sealed) & 0xFFFFFFFF).to_bytes(4, "little")
    sealed_permissions = aes_block(key, allowed + b"\xff\xff\xff\xffTadb" + bytes(4))
    fill = 16 - len(CONTENT) % 16
    content = FILE_ID + aes_cbc(key, FILE_ID, CONTENT + bytes([fill]) * fill)
    return pdf(content, b"/ID [%s %s] /Encrypt << /Filter /Standard /V 5 /R 5 /Length 256 /P %d /O %s /U %s "
        b"/OE %s /UE %s /Perms %s /CF << /StdCF << /CFM /AESV3 /AuthEvent /DocOpen /Length 32 >> >> "
        b"/StmF /StdCF /StrF /StdCF >> " % (
        hexed(FILE_ID), hexed(FILE_ID), permissions, hexed(owner), hexed(user),
        hexed(owner_key), hexed(user_key), hexed(sealed_permissions),
    ))


def main() -> None:
    # FIPS 197 附錄 C.3 的公開向量
    vector = aes_block(bytes(range(32)), bytes.fromhex("00112233445566778899aabbccddeeff"))
    assert vector.hex() == "8ea2b7ca516745bfeafc49904b496089"
    folder = Path(sys.argv[1])
    for name, data in {
        "unencrypted": pdf(CONTENT),
        "no-print": rc4_128(NO_PRINT),
        "no-copy": rc4_128(NO_COPY),
        "no-copy-aes-256": aes_256(NO_COPY),
        "no-print-aes-256": aes_256(NO_PRINT),
        "mismatch-no-copy-aes-256": aes_256(ALLOW_ALL, NO_COPY),
        "mismatch-no-print-aes-256": aes_256(NO_PRINT, ALLOW_ALL),
    }.items():
        (folder / f"{name}.pdf").write_bytes(data)


if __name__ == "__main__":
    main()
