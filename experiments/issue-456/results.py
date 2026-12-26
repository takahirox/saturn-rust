"""Verify and reduce individual windows, including independent presentation probes."""
import argparse
import csv
import gzip
import json
import math
from pathlib import Path
from statistics import median

p = argparse.ArgumentParser()
p.add_argument("--archive", action="store_true", help="Read the checked-in measurements")
p.add_argument("--complete", action="store_true", help="Require every counterbalanced sweep arm")
args = p.parse_args()
here = Path(__file__).parent
out = Path("target")
out.mkdir(exist_ok=True)
archive = "windows.jsonl.gz"
manifest = {path: digest for digest, path in
            (line.split() for line in (here / "SHA256SUMS").read_text().splitlines())}


def check_build(data):
    # The harness hashes the assets actually served, after instrumentation.
    # These three assets are invariant across modes within each build.
    tree = data["tree"]
    pkg = "target/409/pkg" if tree == "target/445/new" else tree + "/target/409/pkg"
    hashes = data["hashes"]
    wasm = manifest[pkg + "/saturn_rust_bg.wasm"]
    assert hashes["saturn_rust_bg.wasm"] == hashes["pkg/saturn_rust_bg.wasm"] == wasm, data["label"]
    if tree != "target/445/new":
        for asset in ("worker.js", "display.js"):
            assert hashes[asset] == manifest[f"{tree}/web/{asset}"], (data["label"], asset)


def windows():
    if args.archive:
        with gzip.open(here / archive, "rt") as stream:
            yield from map(json.loads, stream)
    else:
        with gzip.GzipFile(out / archive, "wb", mtime=0) as stream:
            for file in sorted(Path("target/445/runs456").glob("*.json")):
                if file.name.startswith("overlap-"):  # reduced separately by overlap.py
                    continue
                data = json.loads(file.read_bytes())
                assert file.stem == data["label"]
                stream.write((json.dumps(data, separators=(",", ":")) + "\n").encode())
                yield data


def dist(values):
    values = sorted(values)
    return [values[math.ceil(len(values)*q)-1] if values else None for q in (.5, .95, .99)]


def write(name, rows):
    if not rows:
        return
    with (out / name).open("w", newline="") as stream:
        writer = csv.DictWriter(stream, list(rows[0]), lineterminator="\n")
        writer.writeheader()
        for row in rows:
            writer.writerow({k: round(v, 5) if isinstance(v, float) else v for k, v in row.items()})


def observations(data, timeline):
    final = data["final"]
    held = data["label"].startswith("held-")
    # Window is shorter than one marker cycle. Bound samples by the
    # application's clock as well, to exclude late wraps during trace drain.
    expected = {s//3 if held else s: start for s, _, start, *_ in reversed(timeline)}
    if held:
        # Only complete three-field holds have a known start and end.
        expected = {k: v for k, v in expected.items()
                    if k*3 >= timeline[0][0] and k*3+2 <= timeline[-1][0]}
    lo = min(expected.values())
    hi = timeline[-1][7] + 100
    row = dict(run=data["label"], identities=len(expected), receipts=len(timeline))
    row["rafPeriod"] = median(b-a for a, b in zip(final["raf"], final["raf"][1:]))
    row["read50"] = median(sample[2] for sample in final["observed"])
    seen = []
    for method in ("observed", "trace"):
        offset = final.get("offset") if method == "trace" else 0
        samples = [(i, t-offset) for i, t, *_ in final.get(method, [])
                   if offset is not None and i in expected and lo <= t-offset <= hi]
        first = {}
        for i, t in samples:
            first.setdefault(i, t)
        seen.append(set(first))
        values = [t-expected[i] for i, t in first.items()]
        row[method+"Miss"] = len(expected)-len(first) if method in final else None
        row[method+"Duplicates"] = len(samples)-len(first)
        row[method+"Reverse"] = sum(a>b for (a,_), (b,_) in zip(samples, samples[1:]))
        row[method+"Gap95"] = dist(b-a for a,b in zip(first.values(), list(first.values())[1:]))[1]
        for q,value in zip((50,95,99), dist(values)):
            row[method+str(q)] = value
    joint = set(expected)-seen[0]-seen[1]
    row["jointMiss"] = len(joint) if "trace" in final else None
    gaps = {a[0]: b[7]-a[7] for a,b in zip(timeline, timeline[1:])}
    row["jointNextWithin8ms"] = (sum(gaps.get(i, math.inf) < 8 for i in joint)
                                 if "trace" in final and not held else None)
    row["jointIDs"] = " ".join(map(str,sorted(joint))) if "trace" in final else None
    row["drawEvents"] = len(final.get("drawTimes", []))
    if "trace" in final:
        assert final.get("offset") is not None and seen[1]
    return row


results, probes = [], []
for data in windows():
    check_build(data)
    label = data["label"]
    w, = data["windows"]
    t, m, final = w["totals"], w["metrics"], data["final"]
    n = w["fields"]
    assert data["AudioWorklet"] and n == data["fixedFields"] == w["direct"] + w["draws"]
    assert w["range"] == [data["warmup"], data["warmup"] + n]
    peak = final["display"]["peakPendingFrames"]
    assert peak <= 2
    timeline = w["timeline"]
    assert len(timeline) == n
    assert [f[0] for f in timeline] == list(range(timeline[0][0],timeline[0][0]+n))
    if w["direct"]:
        assert w["adapter"][2] is False
        assert n == t["completed"] + t["reuse"] == w["full"] + w["partial"] + w["unchanged"]
        assert t["fences"] == t["validated"] == t["notified"] == t["completed"]
        assert all((g[3] or 0) <= 2 and g[9] == g[10]+g[11] for g in w["generations"])
        if "ring" in data["resident"]:
            ticks = [f[4] for f in timeline]
            assert all(a < b for a,b in zip(ticks,ticks[1:]))
            assert all(f[2] <= f[3]+.31 and f[3]<=f[5]<=f[6]<=f[7]+.31 for f in timeline)
        if "check" in data["resident"]:
            assert w["checked"] == n and w["maxError"] <= int(data["displayFilter"] != "clean")
    if label.startswith("recover-"):
        assert [(f[0],f[2]) for f in final["failures"]] == [(24,2),(25,1)]
        assert w["draws"] == n and t["fallback"] == n * 224
        assert all(t[k] == 0 for k in ("sampled", "created", "resolved", "gpuRows"))
    if "raf" in final:
        probes.append(observations(data, timeline))
    row = dict(run=label, browser=data["browser"], paced=int(data["paced"]), warm=data["warmup"],
               fields=n, fps=w["fps"], ready=data["ready"], first=w["firstMs"], peak=peak,
               longTasks=len(w["long"]), maxGap=w["max"], over33=w["over33"], direct=w["direct"],
               checked=w["checked"], maxError=w["maxError"], full=w["full"], partial=w["partial"],
               unchanged=w["unchanged"], ticks=w["ticks"], chunks=w["chunks"], bytes=w["bytes"],
               cpuFrameBytes=w["workerFrameBytes"], glBytes=w["uploadBytes"])
    for k in ["gap","fieldMs","latency","replayMs","pack","prefixPack","materialize","uploadMs",
              "submit","completion","validation","wait","critical","admission","alignment","pass",
              "motionMs","drawMs","depth","queued","textureBytes","storageBytes"]:
        values = w["gap"] if k == "gap" else m.get(k,[None]*3)
        row.update(zip([k+str(q) for q in (50,95,99)], values))
    for k in ["rendered","received","underflow","dropped"]:
        row[k] = w["audioAfter"][k] - w["audioBefore"][k]
    row["producerBeforeReceipt"] = sum(b[2] < a[7] for a,b in zip(timeline,timeline[1:]))
    row["submitBeforeRetire"] = (sum(b[5] < a[6] and not a[8] and not b[8]
                                      for a,b in zip(timeline,timeline[1:]))
                                  if timeline[0][5] is not None else None)
    row.update(t)
    for worker in ["playback","video","sound"]:
        key = "/"+worker+"-worker.js"
        row[worker+"Bytes"] = w["memory"].get(key)
        row[worker+"Busy"] = w["busy"].get(key)
    inputs = final["inputs"]
    for status in ["presented","superseded","missing"]:
        row[status] = sum(e["status"] == status for e in inputs)
    for metric in ["applied","sampleMs","delay"]:
        row.update(zip([metric+str(q) for q in (50,95,99)],
                       dist(e[metric] for e in inputs if metric in e)))
    results.append(row)
write("results456.csv", results)
write("presentation456.csv", probes)
print(len(results), "windows,", len(probes), "presentation probes")


def check_sweep():
    # Establish completeness independently of driver exit status. In particular
    # a partial forward/reverse group is not a usable comparison.
    both = "rowsrotdeltaring"
    standard = ["off", "rows64", both]
    all_guests = ["mixed", "size", "parity", "sparse", "prism", "stress", "lab", "loop", "rotate"]
    names = {r["run"]: r for r in results}
    assert len(names) == len(results)
    expected = set()

    def pair(phase, guests, arms, count, preset="s-video"):
        for guest in guests:
            for i, mode in enumerate(arms + arms[::-1]):
                name = f"{phase}-{guest}-{preset}-{mode}-{i}"
                row = names[name]
                assert row["fields"] == count and row["paced"] == int(phase != "capacity"), name
                expected.add(name)

    pair("control", ["sparse", "mixed", "stress", "lab"],
         ["off","rows64","rowsring","rowsdelta64","rowsrot64",both,"rowsrotdelta64"], 144)
    for phase in ["trace", "pal", "delayed", "markers"]:
        mode = both+"observe"+("Delay" if phase == "delayed" else "")
        pair(phase, ["sparse"], ["off","observe64",mode], 120, "clean")
    pair("held", ["prism"], ["off",both+"observeHeld"], 120, "clean")
    pair("capacity", all_guests, ["off","rows64","rowsrotdelta64",both], 64)
    pair("paced", all_guests, standard, 64)
    pair("clean", all_guests, standard, 64, "clean")
    pair("cached1x", ["prism"], standard, 64)
    pair("timed", ["stress"], standard, 64)
    pair("inputs", ["sparse"], standard, 64)
    pair("slow", ["mixed","sparse"], standard, 64)
    pair("sustain", ["stress","mixed"], standard, 480)
    assert len(probes) == 28
    print(len(expected), "counterbalanced sweep windows,", sum(names[k]["fields"] for k in expected), "fields")


if args.archive or args.complete:
    check_sweep()
    records = (here if args.archive else out) / "handoff.jsonl"
    trials = list(map(json.loads, records.read_text().splitlines()))
    assert len(trials) == 12
    for guest in ("stress", "mixed", "parity"):
        cases = {r["mode"]: r for r in trials if r["guest"] == guest}
        stock = cases["off"]
        assert stock["wasm"] == manifest["target/409/pkg/saturn_rust_bg.wasm"]
        assert [s[0] for s in stock["samples"]] == [24, 25, 26, 27]
        for fault in ("loss", "invalid", "context"):
            case = cases["rowsrotdeltaringrecover" + fault]
            assert case["wasm"] == manifest["target/445/next/target/409/pkg/saturn_rust_bg.wasm"]
            assert case["worker"] == manifest["target/445/next/web/worker.js"]
            assert case["samples"] == stock["samples"]
            assert [(f[0], f[2]) for f in case["failures"]] == [(24, 2), (25, 1)]
            assert case["software"] == dict(fields=64, draws=64, direct=0, sampled=0,
                                            created=0, resolved=0, gpuRows=0, fallback=64*224)
    print("9 two-slot software handoffs, 36 matched Clean images")
