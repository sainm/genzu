"""Pack a tested native binary with the corresponding web build. Never include workspace data."""
import hashlib
import os
import platform
from pathlib import Path
from zipfile import ZipFile, ZIP_DEFLATED

root = Path(__file__).resolve().parents[1]
binary = "genzu.exe" if os.name == "nt" else "genzu"
assets = root / "web/dist"
files = {
    binary: root / "server/target/release" / binary,
    "delivery.py": root / "tools/delivery.py",
    "operations.md": root / "docs/design/production-guide-ja.md",
}
for file in assets.rglob("*"):
    if file.is_file() and file.suffix in (".html", ".js", ".css"):
        files["web/dist/" + file.relative_to(assets).as_posix()] = file
if "web/dist/index.html" not in files or not any(name.endswith(".js") for name in files):
    raise SystemExit("Build the Web application first")
output = Path(f"genzu-{platform.system()}-{platform.machine()}.zip")
with ZipFile(output, "x", ZIP_DEFLATED) as bundle:
    for name, file in sorted(files.items()):
        bundle.write(file, name)
    if os.name == "nt":
        bundle.writestr("start.cmd", '@echo off\r\ncd /d "%~dp0"\r\nset "GENZU_REQUIRE_STUDIO=1"\r\n'
                        'if not defined GENZU_DATA_DIR set "GENZU_DATA_DIR=%LOCALAPPDATA%\\Genzu\\data"\r\n'
                        'set "GENZU_WEB_DIR=%~dp0web\\dist"\r\n"%~dp0genzu.exe"\r\npause\r\n')
    else:
        bundle.writestr("start.sh", '#!/bin/sh\nset -eu\ncd "$(dirname "$0")"\n'
                        'if [ ! -x ./genzu ]; then chmod u+x ./genzu; fi\n'
                        'export GENZU_REQUIRE_STUDIO=1 GENZU_WEB_DIR="$PWD/web/dist"\n'
                        'export GENZU_DATA_DIR="${GENZU_DATA_DIR:-$HOME/.local/share/genzu}"\nexec ./genzu\n')
digest = hashlib.sha256(output.read_bytes()).hexdigest()
output.with_suffix(".zip.sha256").write_text(f"{digest}  {output.name}\n", encoding="ascii")
print(output, digest)
