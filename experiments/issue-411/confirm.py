"""Repeat paced playback without any graph telemetry in the Workers."""
import csv
from hashlib import sha256
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

out = Path("target/411")
plain = out / "plain"
plain.mkdir(exist_ok=True)
for file in Path("web").iterdir():
    if file.suffix in [".js", ".css", ".html"]:
        shutil.copy(file, plain)
shutil.copy(out / "B.js", plain / "sound-client.js")
writer = None
for guest in ["cpu","av","poll"]:
    for i, arm in enumerate("ABBA"):
        web = Path("web") if arm == "A" else plain
        label = f"{guest}-{i}{arm}"
        load = os.getloadavg()[0]
        sample = json.loads(subprocess.check_output([
            "node", str(out / "bench.mjs"), "--web", str(web), "--pkg", "web/pkg",
            "--bios", str(out / (guest+".bin")), "--label", label, "--runs", "1",
            "--warmup", "60", "--fields", "300", "--display-filter", "rgb",
        ]))
        w = sample["windows"][0]
        row = dict(label=label, load=round(load,2), startup=sample["final"]["startup"],
                   **{k:round(w[k],3) for k in ["fps","p50","p95","p99","max","over20","over33"]},
                   **{k:w["audioAfter"][k]-w["audioBefore"][k] for k in ["underflow","dropped","rendered"]},
                   soundClient=sha256((web/"sound-client.js").read_bytes()).hexdigest())
        assert row["rendered"] > 0 and not sample["final"]["soundTransport"]["disabled"]
        if writer is None:
            writer = csv.DictWriter(sys.stdout,fieldnames=row.keys(),lineterminator="\n")
            writer.writeheader()
        writer.writerow(row)
        sys.stdout.flush()
