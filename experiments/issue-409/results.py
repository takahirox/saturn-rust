"""Reduce the local per-window benchmark JSON to one CSV row per run."""
import csv
import json
from pathlib import Path
import sys

paths = sorted(Path("target/409/runs").glob("*.json"))
if not paths:
    sys.exit("No measurement windows. Run run.mjs first.")

writer = None
for path in paths:
    data = json.loads(path.read_text())
    assert data["label"] == path.stem, path
    w, = data["windows"]
    n = w["fields"]
    assert n == w["draws"] == w["range"][1] - w["range"][0], path
    row = dict(run=path.stem, warm=w["range"][0], fields=n, resident=w["active"],
               fps=w["fps"], elapsed=w["elapsed"], ready=data["ready"], first=w["firstMs"])
    for name, dist in [("gap", w["gap"]), ("latency", w["metrics"]["latency"]),
                       ("replay", w["metrics"]["replayMs"]), ("output", w["metrics"]["output"])]:
        row.update(zip([name+q for q in ("50", "95", "99")], dist))
    for key in ["max", "over20", "over33", "submissionP95", "bytes", "chunks",
                "workerFrameBytes", "uploads", "uploadBytes"]:
        row[key] = w[key]
    for key in ["rendered", "received", "underflow", "dropped"]:
        row[key] = w["audioAfter"][key] - w["audioBefore"][key]
    assert row["rendered"] > 0 and row["received"] > 0, path
    for key, value in w["totals"].items():
        row[key] = value if key in ["restored","upload","writes"] else value/n
    for name in ["playback", "sound", "video"]:
        key = "/"+name+"-worker.js"
        row[name+"Bytes"] = w["memory"].get(key)
        row[name+"Busy"] = w["busy"].get(key)
    tiers=data["final"]["tiers"]
    row.update(lean=tiers["lean"],jitEntries=tiers["jit"][1], jitInstructions=tiers["jit"][2])
    row.update(zip(["handoffs","returns","replays"],tiers["remote"]))
    row["reason"]=" / ".join(w["reasons"])
    if not writer:
        writer=csv.DictWriter(sys.stdout,fieldnames=list(row),lineterminator="\n")
        writer.writeheader()
    writer.writerow({k:round(v,5) if isinstance(v,float) else v for k,v in row.items()})
