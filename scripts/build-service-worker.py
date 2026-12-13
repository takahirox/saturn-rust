"""Pin the offline shell to the final optimized web build."""
from base64 import b64encode
from hashlib import sha256
import json
from pathlib import Path

web = Path("web")
output = web / "service-worker.js"
worker = Path(__file__).with_name("service-worker.js").read_bytes()
# The public sample discs and their licenses are optional downloads.
runtime = {".html", ".css", ".js", ".wasm", ".webmanifest", ".png"}
assets = {}
for path in sorted(web.rglob("*")):
    if path != output and path.suffix in runtime and path.is_file():
        digest = b64encode(sha256(path.read_bytes()).digest()).decode("ascii")
        assets[path.relative_to(web).as_posix()] = "sha256-" + digest

inventory = f"const SHELL = {json.dumps(assets, indent=2)};\n".encode()
release = sha256(inventory + worker).hexdigest()
output.write_bytes(f'const RELEASE = "{release}";\n'.encode() + inventory + worker)
