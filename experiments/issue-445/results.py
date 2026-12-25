"""Reduce the per-run JSON, keeping repeated windows separate."""
import csv
import hashlib
import json
import math
from pathlib import Path
import sys

root = Path("target/445")
exp = Path("experiments/issue-445")
rows, observations, artifacts = [], {}, {}
for path in sorted((root / "runs").glob("*.json")):
    name = path.stem
    if name.startswith(("probe-", "shell-")):
        continue
    data = json.loads(path.read_text())
    assert data["label"] == name
    w, = data["windows"]
    n = w["fields"]
    assert w["draws"] + w["direct"] == n == w["range"][1] - w["range"][0]
    mode = data["resident"]
    package = Path("target/409/pkg")
    if mode != "off":
        package = root / ("base" if mode == "on" else "new") / package
    for file in ["saturn_rust.js", "saturn_rust_bg.wasm"]:
        assert hashlib.sha256((package / file).read_bytes()).hexdigest() == data["hashes"][file], path
    # Deduplicate identical sets of served files.
    key = hashlib.sha256(json.dumps(data["hashes"], sort_keys=True).encode()).hexdigest()[:16]
    assert artifacts.setdefault(key, data["hashes"]) == data["hashes"]
    final = data["final"]
    peak = final["display"]["peakPendingFrames"]
    assert peak <= 2
    row = dict(run=name, assets=key, browser=data["browser"], paced=int(data["paced"]),
               warm=w["range"][0], fields=n, fps=w["fps"], ready=data["ready"],
               first=w["firstMs"], peak=peak, status="/".join(reason.splitlines()[0] for reason in w["reasons"]),
               direct=w["direct"], active=w["active"], longTasks=len(w["long"]),
               longMs=sum(w["long"]), ticks=w["ticks"], maxError=w["maxError"])
    for k in ["gap", "fieldMs", "latency", "replayMs", "output", "pack", "prefixPack",
              "uploadMs", "submit", "completion", "validation", "wait", "pass", "drawMs",
              "transportMs", "lead", "depth", "mae", "softwareRows"]:
        dist = w["gap"] if k == "gap" else w["metrics"].get(k, [None]*3)
        row.update(zip([k+q for q in ("50", "95", "99")], dist))
    for k in ["max", "over20", "over33", "submissionP95", "bytes", "chunks",
              "workerFrameBytes", "gpuDraws", "uploads", "uploadBytes", "full", "partial"]:
        row[k] = w[k]
    for k in ["rendered", "received", "underflow", "dropped"]:
        row[k] = w["audioAfter"][k] - w["audioBefore"][k]
    row.update(w["totals"])
    for worker in ["playback", "video", "sound"]:
        k = "/" + worker + "-worker.js"
        row[worker+"Bytes"] = w["memory"].get(k)
        row[worker+"Busy"] = w["busy"].get(k)
    inputs = sorted(ms for i, ms in final.get("inputs", []) if w["range"][0] < i <= w["range"][1])
    row["inputs"] = len(inputs)
    for q in (50, 95, 99):
        row["input"+str(q)] = inputs[math.ceil(q*len(inputs)/100)-1] if inputs else None
    if "check" in mode:
        assert w["maxError"] <= (0 if data["displayFilter"] == "clean" else 1), name
    if mode in {"missing", "nocanvas", "invalid", "transport", "loss"} or mode.startswith("queued"):
        assert not w["direct"] and w["draws"] == n, name
    if final.get("observed"):
        ids = [i for i, _ in final["observed"]]
        sequences = final["sequences"]
        assert sequences == list(range(len(sequences)))
        assert ids == sorted(ids), name
        observations[name] = dict(receipts=len(sequences), captured=ids,
                                  missing=sorted(set(range(*w["range"]))-set(ids)))
    if final.get("shots"):
        observations[name] = dict(geometry=final["geometry"], shots=final["shots"])
    if final.get("states"):
        observations[name] = dict(restoreMs=final["states"]["restoreMs"],
                                  checkpoints=len(final["states"]["checkpoints"]))
    rows.append({k: round(v, 5) if isinstance(v, float) else v for k, v in row.items()})

writer = csv.DictWriter(sys.stdout, fieldnames=list(rows[0]), lineterminator="\n")
writer.writeheader()
writer.writerows(rows)
def compact_records(records):
    return "{\n" + ",\n".join("  "+json.dumps(k)+": "+json.dumps(v, sort_keys=True)
                                for k, v in sorted(records.items())) + "\n}\n"


(exp / "observations.json").write_text(compact_records(observations))
# Store only the varying components plus one copy of shared assets.
shared = {k: v for k, v in next(iter(artifacts.values())).items()
          if all(files.get(k) == v for files in artifacts.values())}
delta = {key: {k: v for k, v in files.items() if k not in shared} for key, files in artifacts.items()}
(exp / "assets.json").write_text(json.dumps(dict(shared=shared, variants=delta), indent=2, sort_keys=True)+"\n")
