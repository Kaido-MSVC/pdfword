"""以 qpdf 產生需要密碼的測試檔（密碼都是虛構的）：python tests/fixtures/src/password.py"""

import subprocess
import tempfile
from pathlib import Path

FIXTURES = Path(__file__).resolve().parent.parent
SOURCE = FIXTURES / "permissions" / "unencrypted.pdf"
OUTPUT = FIXTURES / "password"

# 名稱：使用者密碼、擁有者密碼、允許複製
CASES = {
    "plain": ("user pw", "owner pw", True),
    "chinese": ("密碼", "擁有者", True),
    "spaces": ("  前後空白  ", "owner pw", True),
    "restricted": ("user pw", "owner pw", False),
    "no-copy": ("", "owner pw", False),
}

OUTPUT.mkdir(exist_ok=True)
for name, (user, owner, copying) in CASES.items():
    for bits in (128, 256):
        lines = [
            "--encrypt",
            f"--user-password={user}",
            f"--owner-password={owner}",
            f"--bits={bits}",
            f"--extract={'y' if copying else 'n'}",
            *(["--use-aes=y"] if bits == 128 else []),
            "--",
            str(SOURCE),
            str(OUTPUT / f"{name}-aes-{bits}.pdf"),
        ]
        # 以 UTF-8 的參數檔傳遞，避免命令列改變中文與空白
        with tempfile.TemporaryDirectory() as folder:
            arguments = Path(folder) / "arguments.txt"
            arguments.write_text("\n".join(lines) + "\n", encoding="utf-8", newline="\n")
            subprocess.run(["qpdf", f"@{arguments}"], check=True)
