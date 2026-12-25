"""Reduce per-window JSON. Times in ms. Bytes and counts are window totals."""
import csv
import hashlib
import json
from pathlib import Path
import sys

root = Path("target/420")
writer = None
for path in sorted((root / "runs").glob("*.json")):
    data = json.loads(path.read_text())
    assert data["label"] == path.stem, path
    w, = data["windows"]
    n = w["fields"]
    assert n == w["draws"] == w["range"][1] - w["range"][0], path
    mode = data["resident"]
    package = Path("target/409/pkg")
    if mode != "off":
        package = root / ("ref" if mode == "legacy" else "candidate") / package
    for f in ["saturn_rust.js", "saturn_rust_bg.wasm"]:
        assert data["hashes"][f] == hashlib.sha256((package / f).read_bytes()).hexdigest(), path
    row = dict(browser=data["browser"], run=path.stem, warm=w["range"][0], fields=n, active=w["active"],
               fps=w["fps"], elapsed=w["elapsed"], ready=data["ready"], first=w["firstMs"])
    for name in ["gap", "latency", "fieldMs", "replayMs", "output", "dirty"]:
        dist = w["gap"] if name == "gap" else w["metrics"].get(name, [None]*3)
        row.update(zip([name+q for q in ("50", "95", "99")], dist))
    for key in ["max", "over20", "over33", "submissionP95", "bytes", "chunks",
                "workerFrameBytes", "gpuDraws", "uploads", "uploadBytes", "full", "partial"]:
        row[key] = w[key]
    for key in ["rendered", "received", "underflow", "dropped"]:
        row[key] = w["audioAfter"][key] - w["audioBefore"][key]
    assert row["rendered"] > 0 and row["received"] > 0, path
    for key, value in w["totals"].items():
        row[key] = value/n if key in ["read", "replayMs", "output", "wait", "pass", "pack",
                                     "uploadMs", "submit", "bitmap", "map"] else value
    if mode == "legacy":
        for key in ["full", "partial", "dirty", "retained", "capture", "waits", "transfers"]:
            row[key] = None
    for name in ["playback", "sound", "video"]:
        key = "/"+name+"-worker.js"
        row[name+"Bytes"] = w["memory"].get(key)
        row[name+"Busy"] = w["busy"].get(key)
    tiers = data["final"]["tiers"]
    row.update(lean=tiers["lean"], jitEntries=tiers["jit"][1], jitInstructions=tiers["jit"][2])
    row.update(zip(["handoffs", "returns", "replays"], tiers["remote"]))
    states = data["final"].get("states", {})
    saves = [c for c in states.get("checkpoints", []) if c["playing"]]
    row["saveMs"] = max((c["totalMs"] for c in saves), default=None)
    row["saveGap"] = max((c["maxGapMs"] for c in saves), default=None)
    row["restoreMs"] = states.get("restoreMs")
    row["reason"] = " / ".join(w["reasons"])
    if not writer:
        writer = csv.DictWriter(sys.stdout, fieldnames=list(row), lineterminator="\n")
        writer.writeheader()
    writer.writerow({k: round(v, 5) if isinstance(v, float) else v for k, v in row.items()})
assert writer
