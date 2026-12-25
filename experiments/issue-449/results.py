"""Check measured windows and archive the individual trials without averaging."""
from collections import Counter
import argparse
import csv
from functools import lru_cache
import gzip
import hashlib
import io
import json
import math
from pathlib import Path
import sys

root = Path("target/445")
out = Path("experiments/issue-449")
rows, raw, observations = [], [], {}
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--archive", action="store_true", help="check the committed data offline")
parser.add_argument("--complete", action="store_true", help="require every measurement phase")
args = parser.parse_args()
if not __debug__:
    parser.error("validation requires Python assertions")
complete = args.complete or args.archive
if args.archive:
    manifest = {name: digest for digest, name in
                (line.split("  ", 1) for line in (out / "SHA256SUMS").read_text().splitlines())}
    for file, digest in manifest.items():
        if not file.startswith("target/"):
            assert hashlib.sha256(Path(file).read_bytes()).hexdigest() == digest, file


@lru_cache(None)
def sha(path):
    if args.archive:
        return manifest[str(path)]
    return hashlib.sha256(path.read_bytes()).hexdigest()


def trials():
    if args.archive:
        with gzip.open(out / "windows.jsonl.gz", "rt") as stream:
            for line in stream:
                trial = json.loads(line)
                yield trial["label"], trial
    else:
        for path in sorted((root / "runs").glob("*.json")):
            if not path.stem.startswith("probe-"):
                yield path.stem, json.loads(path.read_text())


def check_retention(name, w, hashes):
    t = w["totals"]
    generations = w["generations"]
    assert sum(g[4] or 0 for g in generations) == t["dirty"], name
    if hashes["display.js"] == "02b6d9a33a6861d49d2f08d6ee5850983aa49f7e00a873092ccae9b833dce9a9":
        # Only unaffected 320-wide resident windows keep the original schema.
        # The motion pass identifies 448-line sources in those recordings.
        assert w["active"] == w["fields"] and "updated" not in t, name
        assert name.split("-")[1] in ("mixed", "parity", "prism", "sparse", "stress"), name
        assert not name.startswith(("markers-", "delayed-", "repeat-stress-")), name
        rows = [(448 if g[7] else 224, g[4] or 0) for g in generations]
        assert set(rows) <= {(224, 0), (224, 8), (224, 224), (448, 224), (448, 448)}, name
    else:
        rows = [(g[9], g[10]) for g in generations]
        assert all(g[11] == g[9] - g[10] for g in generations), name
        assert sum(u for _, u in rows) == t["updated"], name
        assert sum(u == 0 for _, u in rows) == w["unchanged"], name
        if w["active"] == w["fields"]:
            assert all(g[10] <= (g[4] or 0) for g in generations), name
    assert all(isinstance(u, int) and 0 <= u <= h and h > 0 for h, u in rows), name
    assert sum(h - u for h, u in rows) == t["retained"] >= 0, name
    assert sum(u == h for h, u in rows) == w["full"], name
    assert sum(0 < u < h for h, u in rows) == w["partial"], name
    unchanged = sum(u == 0 for _, u in rows)
    assert unchanged + w["full"] + w["partial"] == w["fields"], name
    if name.startswith("repeat-stress-"):
        assert w["full"] == 144 and t["retained"] == 0, name
    return sum(u for _, u in rows), unchanged


for name, d in trials():
    w, = d["windows"]
    t, f = w["totals"], d["final"]
    lo, hi = w["range"]
    mode, n = d["resident"], d["fixedFields"]
    assert d["label"] == name and not d["errors"] and d["AudioWorklet"], name
    if complete:
        assert lo == d["warmup"], name
    assert hi - lo == w["fields"] == n == w["direct"] + w["draws"], name
    assert [g[0] for g in w["generations"]] == list(range(lo, hi)), name
    if name.startswith("cached1x-"):
        assert d["paced"] and lo == 340 and n == 64 and d["cpuThrottle"] == 1, name
        assert w["audioAfter"]["rendered"] > w["audioBefore"]["rendered"], name
        assert name == f'cached1x-prism-{d["displayFilter"]}-{mode}-{name[-1]}', name
    package = Path(".") if mode == "off" else Path(d["tree"])
    for file in ["saturn_rust.js", "saturn_rust_bg.wasm"]:
        assert sha(package / "target/409/pkg" / file) == d["hashes"][file], name
    peak = f["display"]["peakPendingFrames"]
    assert peak <= 2, name
    updated = unchanged = None
    if name.startswith("verify-"):
        assert w["checked"] == n and w["checkedReuse"] == t["reuse"]
        assert w["maxError"] <= (0 if d["displayFilter"] == "clean" else 1)
        assert t["rawCheck"] == t["motion"]
    if name.startswith("inputs-"):
        assert [e["id"] for e in f["inputs"]] == list(range(1, n//8 + 1))
        for e in f["inputs"]:
            if e["status"] == "presented":
                assert e["scheduled"] < e["field"] <= hi
                # Page and Worker clocks are independently rounded to 0.1 ms.
                # Retain signed differences, allowing one tick plus float error.
                assert -0.101 <= e["applied"] <= e["sampleMs"] <= e["delay"], name
    if name.startswith("fault-"):
        assert w["draws"] == n
    elif mode not in ("off", "on"):
        assert w["direct"] == t["completed"] + t["reuse"] == n
        assert w["adapter"][2] is False
        if d["tree"].endswith("candidate"):
            assert t["notified"] == t["fences"] == t["validated"]
            assert t["fences"] == (t["commands"] if "each" in mode else t["completed"])
            assert all((g[3] or 0) <= 2 for g in w["generations"])
            assert t["composed"] + t["rgbaRows"] == t["dirty"]
            updated, unchanged = check_retention(name, w, d["hashes"])
    row = dict(run=name, browser=d["browser"], paced=int(d["paced"]), warm=lo,
               fields=n, fps=w["fps"], ready=d["ready"], first=w["firstMs"], peak=peak,
               status="/".join(reason.splitlines()[0] for reason in w["reasons"]),
               longTasks=len(w["long"]), longMs=sum(w["long"]))
    for k in ["active", "direct", "full", "partial", "checked", "checkedReuse", "maxError",
              "max", "over20", "over33", "submissionP95", "ticks", "bytes", "chunks",
              "workerFrameBytes", "gpuDraws", "uploads", "uploadBytes", "allocations"]:
        row[k] = w[k]
    for k in ["gap", "fieldMs", "latency", "replayMs", "pack", "prefixPack", "materialize",
              "uploadMs", "submit", "completion", "validation", "wait", "critical", "admission",
              "pass", "drawMs", "transportMs", "lead", "depth", "softwareRows", "textureBytes"]:
        dist = w["gap"] if k == "gap" else w["metrics"].get(k, [None]*3)
        row.update(zip([k+q for q in ("50", "95", "99")], dist))
    for k in ["rendered", "received", "underflow", "dropped"]:
        row[k] = w["audioAfter"][k] - w["audioBefore"][k]
    row.update(t)
    row["updated"] = updated
    row["unchanged"] = unchanged
    for worker in ["playback", "video", "sound"]:
        key = "/" + worker + "-worker.js"
        row[worker+"Bytes"] = w["memory"].get(key)
        row[worker+"Busy"] = w["busy"].get(key)
    inputs = f["inputs"]
    if name.startswith("inputs-"):
        assert [e["scheduled"] for e in inputs] == list(range(lo, hi, 8))
        observations[name] = inputs
    row["scheduled"] = len(inputs)
    for status in ["presented", "superseded", "missing"]:
        row[status] = sum(e["status"] == status for e in inputs)
    for metric in ["applied", "sampleMs", "delay"]:
        samples = sorted(e[metric] for e in inputs if metric in e)
        for q in (50, 95, 99):
            row[metric+str(q)] = samples[math.ceil(q*len(samples)/100)-1] if samples else None
    if name.startswith(("markers-", "delayed-")):
        assert f["sequences"] == list(range(len(f["sequences"])))
        expected = set(range(lo, hi))
        stream, raf = (expected.intersection(i for i, _ in f[k]) for k in ("observed", "raf"))
        observations[name] = dict(receipts=n, streamOnly=sorted(stream-raf), rafOnly=sorted(raf-stream),
                                  neither=sorted(expected-stream-raf), both=len(stream & raf))
    rows.append({k: round(v, 5) if isinstance(v, float) else v for k, v in row.items()})
    raw.append(json.dumps(d, separators=(",", ":")))

if complete:
    assert len({r["run"] for r in rows}) == len(rows)
    with ((out if args.archive else Path("target")) / "shell.csv").open() as stream:
        shell = list(csv.DictReader(stream))
    assert len(shell) == 18 and all(s["outcome"] in ("pass", "crash") for s in shell)
    expected = {"shell-{guest}-{filter}-{mode}-{attempt}".format(**s)
                for s in shell if s["outcome"] == "pass"}
    assert expected == {r["run"] for r in rows if r["run"].startswith("shell-")}
    for inputs in (v for k,v in observations.items() if k.startswith("inputs-")):
        assert all(0 <= e["sampleMs"] <= e["delay"] for e in inputs if e["status"] == "presented")
    counts = Counter(r["run"].split("-")[0] for r in rows)
    assert {r["run"] for r in rows if r["run"].startswith("cached1x-")} == {
        f"cached1x-prism-{preset}-{mode}-{i}" for preset in ("clean", "s-video")
        for i, mode in enumerate(("off", "rows64", "rows64", "off"))}
    assert counts == dict(ablate=40, cached=4, cached1x=8, capacity=112, clean=32, delayed=8,
                          fault=4, gpu=3, inputs=4, join=16, markers=8, paced=32,
                          repeat=24, shell=len(expected), slow=8, states=1, timed=4, ui=1, verify=40), counts
    assert sum(r["checked"] for r in rows) == 960

stream = io.StringIO() if args.archive else sys.stdout
writer = csv.DictWriter(stream, fieldnames=list(rows[0]), lineterminator="\n")
writer.writeheader()
writer.writerows(rows)
if args.archive:
    assert stream.getvalue() == (out / "results.csv").read_text()
    assert observations == json.loads((out / "observations.json").read_text())
    print(f'Checked {len(rows)} windows, {sum(r["fields"] for r in rows)} measured fields')
else:
    (root / "observations.json").write_text(json.dumps(observations, indent=2)+"\n")
    (root / "windows.jsonl.gz").write_bytes(gzip.compress(("\n".join(raw)+"\n").encode(), mtime=0))
