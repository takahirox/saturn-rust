"""Reduce #458 raw windows, checking identities, activation and work."""
import argparse
import csv
import gzip
import json
import math
from pathlib import Path
from statistics import median

parser = argparse.ArgumentParser()
parser.add_argument("--archive", action="store_true")
parser.add_argument("--complete", action="store_true")
args = parser.parse_args()
here = Path(__file__).parent
out = Path("target")
out.mkdir(exist_ok=True)
archive = "windows.jsonl.gz"
manifest = {path: digest for digest, path in
            (line.split() for line in (here / "SHA256SUMS").read_text().splitlines())}
# Archive only. The original windows outside the paced control comparison
# predate page timestamps. Their worker message flags cannot establish order.
original_lab = {
    "display.js": "50ba488e40e991f07e5ecc2e1476f4925e1b2e70870675f2b9df8da389fc9df8",
    "worker.js": "6596852aa7595e791fdf188e0121b47d703d17ef8c5e8aa6987d922c1876de0f",
}
CLOCK_SLACK = .31  # ms across timeOrigin + now() clocks


def windows():
    if args.archive:
        with gzip.open(here / archive, "rt") as stream:
            yield from map(json.loads, stream)
    else:
        with gzip.GzipFile(out / archive, "wb", mtime=0) as stream:
            for file in sorted(Path("target/445/runs458").glob("*.json")):
                data = json.loads(file.read_bytes())
                assert file.stem == data["label"]
                stream.write(file.read_bytes() + b"\n")
                yield data


def check_build(data, original):
    tree = data["tree"]
    pkg = "target/409/pkg" if tree == "target/445/new" else tree + "/target/409/pkg"
    wasm = manifest[pkg + "/saturn_rust_bg.wasm"]
    hashes = data["hashes"]
    assert hashes["saturn_rust_bg.wasm"] == hashes["pkg/saturn_rust_bg.wasm"] == wasm
    assert f'-{data["resident"]}-' in data["label"]
    if tree != "target/445/new":
        assets = ["worker.js", "display.js", "resident.js"]
        expected = {asset: manifest[f"{tree}/web/{asset}"] for asset in assets}
        if original and tree.endswith("/lab"):
            expected.update(original_lab)
        if data["label"].startswith("profile-"):
            # The profiling hook transforms just the scheduler and display.
            for asset in assets[:2]:
                assert hashes[asset] != expected[asset]
            assets = assets[2:]
        for asset in assets:
            assert hashes[asset] == expected[asset], data["label"]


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


def admission_order(label, w):
    # Only order disjoint intervals. A call straddling admission or within
    # the cross-thread clock margin is ambiguous even if its start was early.
    before = after = uncertain = 0
    for event, dep, sample in zip(w["timeline"], w["dependencies"], w["pcmOrder"], strict=True):
        sequence, page, start, end = sample
        assert sequence == event[0] and start == dep[0]
        assert event[2] - CLOCK_SLACK <= page <= event[3] + CLOCK_SLACK
        if start is None:
            assert end is None
            continue
        assert start <= end <= event[3]
        if end < page - CLOCK_SLACK:
            before += 1
        elif start > page + CLOCK_SLACK:
            after += 1
        else:
            uncertain += 1
    assert before + after + uncertain == w["totals"]["early"]
    return dict(run=label, private=w["totals"]["early"], beforeAdmission=before,
                afterAdmission=after, uncertain=uncertain)


results, probes, admissions = [], [], []
for data in windows():
    label = data["label"]
    w, = data["windows"]
    original = args.archive and "pcmOrder" not in w and not label.startswith("control-")
    check_build(data, original)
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
        assert data["resident"] != "off" and w["adapter"][2] is False
        assert n == t["completed"] + t["reuse"] == w["full"] + w["partial"] + w["unchanged"]
        assert t["fences"] == t["validated"] == t["notified"] == t["completed"]
        assert all((g[3] or 0) <= 2 and g[9] == g[10]+g[11] for g in w["generations"])
        if "ring" in data["resident"]:
            ticks = [f[4] for f in timeline]
            assert all(a < b for a,b in zip(ticks,ticks[1:]))
            assert all(f[2] <= f[3]+.31 and f[3]<=f[5]<=f[6]<=f[7]+.31 for f in timeline)
        if "check" in data["resident"]:
            assert w["checked"] == n and w["checkedReuse"] == t["reuse"]
            assert w["maxError"] <= int(data["displayFilter"] != "clean")
            if "-mixed-" in label or "-parity-" in label:
                assert t["rawCheck"] == t["motion"] > 0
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
              "advanceMs","motionMs","drawMs","staging","depth","queued","textureBytes","storageBytes"]:
        values = w["gap"] if k == "gap" else m.get(k,[None]*3)
        row.update(zip([k+str(q) for q in (50,95,99)], values))
    for k in ["rendered","received","underflow","dropped"]:
        row[k] = w["audioAfter"][k] - w["audioBefore"][k]
    row["producerBeforeReceipt"] = sum(b[2] < a[7] for a,b in zip(timeline,timeline[1:]))
    row["submitBeforeRetire"] = (sum(b[5] < a[6] and not a[8] and not b[8]
                                      for a,b in zip(timeline,timeline[1:]))
                                  if timeline[0][5] is not None else None)
    deps = w["dependencies"]
    assert len(deps) == n and not data["errors"]
    if "early" in data["resident"]:
        assert t["beforeAdmitMessage"] == sum(d[4] or 0 for d in deps)
        if not original:
            admissions.append(admission_order(label, w))
        for event, dep in zip(timeline, deps, strict=True):
            assert event[4] is None and event[3] <= event[5] <= event[6] <= event[7]+.31
            if not event[8]:
                assert event[3] <= dep[1] <= dep[2] <= event[6]
        assert all(b[6] >= a[6] for a,b in zip(timeline, timeline[1:]))
    if "batch" in data["resident"]:
        assert t["historyCopies"] == 0
    if "tile" in data["resident"]:
        assert t["tileRows"] <= t["dirty"] * 22
        assert not t["dirty"] or t["bins"]
    if "-index-" in label and "index" in data["resident"]:
        assert t["indexedLatches"] and t["composed"]
    row["drawBeforeJoin"] = sum(a[2] is not None and b[1] is not None and b[1] < a[2]
                                for a,b in zip(deps, deps[1:]))
    row["privateBeforeJoin"] = sum(a[2] is not None and b[0] is not None and b[0] < a[2]
                                   for a,b in zip(deps, deps[1:]))
    # #449 and #456 omit the motion dispatch from their source counter.
    row["allCompute"] = t["dispatch"] + (t["motion"] if data["tree"].endswith(("/next","/candidate")) else 0)
    row["privateDuringNextField"] = row["contained"] = row["gpuClockJumps"] = None
    if label.startswith("profile-") and "timestamps" in data["resident"]:
        # No assumption about a common GPU and host clock. Bracket device
        # work by the call issuing it and the validation/completion join.
        assert all(len(d) == 10 and d[8] and d[9] for d in deps)
        pairs = [(a[0],a[2],b[2],b[2]+c[6]) for a,b,c in zip(deps,timeline[1:],deps[1:])]
        row["privateDuringNextField"] = sum(s<r and e>l for s,e,l,r in pairs)
        row["contained"] = sum(s>=l+.31 and e<=r-.31 for s,e,l,r in pairs)
        row["gpuClockJumps"] = sum(abs((b[9][0]-a[9][0])-(b[1]-a[1]))>100
                                   for a,b in zip(deps,deps[1:]))
    row["historyBytes"] = 1280*t["historyRows"]
    row["avQueueMs"] = 1000*w["audioAfter"]["queued"]/44100
    row["payloadAndIndices"] = (t["upload"] + t["indexBytes"] + t["indices"] + t["uniform"]
                                 + (4*t["motion"] if data["tree"].endswith("/candidate") else 0))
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
write("results458.csv", results)
write("presentation458.csv", probes)
write("admission458.csv", admissions)
print(len(results), "windows,", len(probes), "presentation probes")


def complete():
    # Derive the expected matrix independently of browser success logs.
    both = "rowsrotdeltalabearlyindexbatcharenatile"
    base = "rowsrotdelta"
    guests = ["mixed", "size", "parity", "sparse", "prism", "stress", "lab", "loop", "rotate", "index"]
    subset = ["mixed", "sparse", "index", "stress", "rotate"]
    names = {r["run"]: r for r in results}
    assert len(names) == len(results)
    expected = set()

    def check(test, guest, mode, i, preset, count, warm, paced):
        label = f"{test}-{guest}-{preset}-{mode}-{i}"
        row = names[label]
        assert row["fields"] == count and row["warm"] == warm and row["paced"] == paced, label
        assert row["direct"] == (0 if mode == "off" else count)
        expected.add(label)

    def pair(test, selection, arms, preset="s-video", count=48, warm=40, paced=True):
        for guest in selection:
            for i, mode in enumerate(arms+arms[::-1]):
                check(test, guest, mode, i, preset, count, warm, paced)

    for guest in guests+["cycle"]:
        for preset in ["clean", "s-video", "composite", "rgb"]:
            check("verify", guest, both+"check", 0, preset, 16, 24, False)
    for guest in ["mixed","parity","sparse","prism","index"]:
        check("overlap", guest, both+"checkLag", 0, "clean", 24, 40, True)
    pair("ablate", subset, ["off","rows64",base]+[base+"lab"+m for m in
         ["early","index","batch","arena","tile"]]+[both], "clean", paced=False)
    pair("individual", ["mixed","sparse","index"], ["off",base]+[base+"lab"+m for m in
         ["","early","index","batch","arena","tile"]]+[both])
    pair("gpu", subset, [base+"timestamps",both+"timestamps"], paced=False)
    pair("control", ["mixed","sparse"], ["off","rows64",base+"ring",base+"64",base+"labearly",both])
    pair("profile", ["mixed","sparse","index","rotate"], [both,both+"timestamps"], "clean", paced=False)
    for test, suffix in [("trace",""),("held","Held"),("delayed","Delay"),("pcm","")]:
        pair(test, ["prism" if test=="held" else "sparse"], ["off",both+"observe"+suffix], "clean", 96)
    for test in ["clean","paced","capacity"]:
        pair(test, guests, ["off",both], "clean" if test=="clean" else "s-video", paced=test!="capacity")
    pair("timed", ["stress"], ["off",both])
    pair("slow", ["mixed"], ["off",both])
    pair("sustain", ["mixed","stress"], ["off",both], count=480)
    pair("cached1x", ["prism"], ["off",both], warm=340)
    pair("cached1x", ["sparse","prism"], ["off",both], "clean", warm=340)
    pair("inputs", ["sparse"], ["off",both], warm=340)
    for test in ["ui","states"]:
        check(test, "sparse", both, 0, "s-video", 48, 340, True)
    for preset in ["clean","s-video"]:
        pair("shell", ["prism","sparse"], ["off","rows64",both], preset, warm=80, paced=False)
    assert len(probes)==16
    assert sum(a["run"].startswith("control-") for a in admissions) == 8
    trials = list(map(json.loads, (here/"handoff.jsonl").read_text().splitlines()))
    assert len(trials)==12
    for trial in trials:
        assert trial["peak"] <= 2 and trial["match"] == [True]*4
        if trial["mode"]!="off":
            assert [x[0] for x in trial["failures"]] == [24,25]
            assert trial["failures"][1][2] == 2
            assert trial["software"]["fallback"] == 64*224
    reset, sparse, parity = map(json.loads, (here/"boundaries.jsonl").read_text().splitlines())
    assert reset["cancel"]["occupied"] == 2 and reset["cancel"]["checked"] == [2,3]
    assert len(sparse["matched"]) == len(parity["matched"]) == 4
    assert not parity["downscale"]["equal"]
    assert set(names)==expected, set(names)^expected


if args.complete:
    complete()
