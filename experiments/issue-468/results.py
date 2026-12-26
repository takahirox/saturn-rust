"""Check fresh or archived field records and regenerate nearest-rank summaries."""
import csv
import gzip
import json
import math
import sys
from collections import Counter, defaultdict
from itertools import product
from pathlib import Path

HERE = Path(__file__).parent
OUT = Path("target")
OUT.mkdir(exist_ok=True)
SLACK = .31
# Keep the archived observer and sample-to-field clock definitions unchanged.
prior = (HERE.parent / "issue-462/results.py").read_text()
exec(prior[prior.index("def dist("):prior.index("results, probes =")])
prior = (HERE.parent / "issue-466/results.py").read_text()
exec(prior[prior.index("def pcm_timing("):prior.index("def window(")])
exec(prior[prior.index("def lab("):prior.index("series, data =")])
archive = "--archive" in sys.argv
current = {name: sha for sha, name in
           (line.split() for line in (HERE / "SHA256SUMS").read_text().splitlines())}
# Only the original records.jsonl.gz predates the save correction.
original = current.copy()
if archive:
    for line in (HERE / "pre-fix.sha256").read_text().splitlines():
        sha, name = line.split()
        original[name] = sha
reruns = {"large", "warm", "delayed", "sustain"}
data = defaultdict(list)
base = "target/445/flow468"
extras = ("boundaries fault-saves large-saves regressions ports tabs recovery held-loss "
          "view-loss earlier delayed-loss overflow woven limits468 desktop-lab silent other-lab").split()


def records(corrected):
    name = "corrected.jsonl.gz" if corrected else "records.jsonl.gz"
    if archive:
        with gzip.open(HERE / name, "rt") as f:
            yield from map(json.loads, f)
        return
    with gzip.GzipFile(OUT / name, "wb", mtime=0) as out:
        for folder in (["runs468"] if corrected else ["runs468", "firefox"]):
            for path in sorted((OUT / "445" / folder).glob("*.json")):
                if corrected and path.stem.split("-")[0] not in reruns:
                    continue
                d = json.loads(path.read_bytes())
                assert path.stem == d["label"]
                out.write(json.dumps([folder, d], separators=(",", ":")).encode()+b"\n")
                yield folder, d
        if corrected:
            return
        for key in extras:
            path = OUT / (key + ".jsonl")
            if path.exists():
                for item in map(json.loads, path.read_text().splitlines()):
                    out.write(json.dumps([key, item], separators=(",", ":")).encode()+b"\n")
                    yield key, item


def window(d, engine, manifest, series, probes, injections):
    label, mode, tree = d["label"], d["resident"], d["tree"]
    test, guest, *_ = label.split("-")
    w, = d["windows"]
    n, totals, final = w["fields"], w["totals"], d["final"]
    timeline, deps, own = w["timeline"], w["dependencies"], w["ownership"]
    group = series[engine, test, guest, d["displayFilter"]]
    index = int(label.split("-")[-1])
    assert index not in group
    group[index] = (mode, d["warmup"], n)
    assert not d["errors"] and not final["failures"] and d["AudioWorklet"]
    assert n == d["fixedFields"] == len(timeline) == len(deps) == len(own)
    assert w["range"] == [d["warmup"], d["warmup"]+n]
    assert n == w["draws"]+w["direct"] and final["display"]["peakPendingFrames"] <= 2
    assert [e[0] for e in timeline] == list(range(*w["range"]))
    assert all(a[7] <= b[7] for a, b in zip(timeline, timeline[1:]))
    assert d["paced"] == (test not in ("verify", "capacity", "unpaced"))
    hashes = d["hashes"]
    pkg = "target/409/pkg" if mode == "off" else tree+"/target/409/pkg"
    assert hashes["saturn_rust_bg.wasm"] == hashes["pkg/saturn_rust_bg.wasm"] == manifest[pkg+"/saturn_rust_bg.wasm"]
    if tree == base:
        assert hashes["saturn_rust.js"] == manifest[pkg+"/saturn_rust.js"]
        if test != "breakdown":  # breakdown.mjs instruments the served replay wrapper
            assert hashes["pkg/saturn_rust.js"] == hashes["saturn_rust.js"]
    if mode != "off":
        for f in ("display.js", "worker.js", "resident.js", "page.js"):
            if test != "breakdown" or f != "worker.js":
                asset = "tall.js" if f == "display.js" and "tall" in mode else f
                assert hashes[f] == manifest[tree+"/web/"+asset], (label, f)
        assert n == w["direct"] == totals["completed"]+totals["reuse"] and w["adapter"][2] is False
        assert totals["fences"] == totals["validated"] == totals["notified"] == totals["completed"]
        assert all((g[3] or 0) <= 2 and g[9] == g[10]+g[11] for g in w["generations"])
        if "check" in mode:
            assert w["checked"] == n and w["checkedReuse"] == totals["reuse"]
            assert w["maxError"] <= int(d["displayFilter"] != "clean")
            if guest in ("mixed", "parity"):
                assert totals["rawCheck"] == totals["motion"] > 0
        if "seal" in mode:
            assert tree == base and "recover" in mode
            assert all(p[13] == 0 and 0 < r[11] <= p[12] <= 16*1024*1024
                       for p, r in zip(w["phases"], own))
            if "single" in mode:
                assert totals["commands"] == totals["completed"] and not totals["early"]
            for e, dep in zip(timeline, deps):
                if dep[1] is None:
                    assert e[8]
                else:
                    # Firefox reports integer ms on independently rounded
                    # page and worker clocks. Same-worker order stays strict.
                    tolerance = 1 if engine == "firefox" else SLACK
                    assert e[3] <= dep[1] <= dep[2] <= e[6] <= e[7]+tolerance
        if "flow" in mode and d["paced"] and test != "audio":
            for asset in ("audio.js", "audio-worklet.js"):
                assert hashes[asset] == manifest[tree+"/web/"+asset]
        if test in ("large", "largecheck", "breakdown"):
            assert [r[0] for r in own if (r[9] or 0) >= 8388608] == [72, 73, 74]
            if test == "largecheck":
                assert totals["rawCheck"] == 16
            for i, size in enumerate((8388608, 8388609, 16777216), 8):
                g = w["generations"][i]
                assert g[0] == own[i][0] == 64+i and own[i][9] >= size
                assert g[7:10] == [1, i % 2, 448]
                e = timeline[i]
                injections.append(dict(run=label, seq=g[0], envelope=size, latency=e[7]-e[2],
                                       replay=own[i][13], recovery=own[i][10], charge=own[i][11],
                                       linear=w["phases"][i][14], **(own[i][26] if test == "breakdown" else {})))
    if test == "ui":
        assert len(set(final["shots"])) == 4
        x, y, u, v, ratio, _ = final["geometry"]
        assert (x, y) == (u, v) and ratio == 2
    if test == "states":
        assert final["states"]["restoreMs"] > 0
    row = dict(run=label, browser=engine, paced=int(d["paced"]), warm=d["warmup"], fields=n,
               ready=d["ready"], first=w["firstMs"], fps=w["fps"], peak=final["display"]["peakPendingFrames"],
               maxGap=w["max"], over33=w["over33"], direct=w["direct"], active=w["active"],
               checked=w["checked"], maxError=w["maxError"], chunks=w["chunks"], bytes=w["bytes"],
               cpuFrameBytes=w["workerFrameBytes"], glBytes=w["uploadBytes"])
    for k in ("rendered", "received", "underflow", "dropped"):
        row[k] = w["audioAfter"][k]-w["audioBefore"][k]
    row["finalQueueMs"] = 1000*w["audioAfter"]["queued"]/44100
    starts = None
    if final.get("pcm"):
        posts, starts = pcm_timing(w, final, row, test in ("delayed", "pcm"))
        sends = [p for p in final["pcm"][slice(*w["range"])] if p["samples"]]
        for field in ("post", "received"):
            dist(row, field+"Gap", (b[field]-a[field] for a, b in zip(sends, sends[1:])))
        dist(row, "occupancy", (p["queued"] for p in sends))
    if test == "bare":
        assert final["raf"] and not final["observed"] and not final.get("trace")
    elif "raf" in final:
        obs = observations(label, final, timeline)
        if starts and test != "held":
            observe_timing(obs, final, timeline, posts, starts)
        for method in ("observed", "trace"):
            if not final.get(method) or test == "held":
                continue
            offset = final["offset"] if method == "trace" else 0
            seen = {seq for seq, t, *_ in final[method] if timeline[0][2] <= t-offset <= timeline[-1][7]+100}
            missing = sorted(set(range(*w["range"]))-seen)
            assert len(missing) == obs[method+"Miss"]
            obs[method+"MissingIDs"] = " ".join(map(str, missing))
            obs[method+"MissingInputs"] = " ".join(str(e["id"]) for e in final["inputs"]
                                                        if e.get("seq") not in seen)
        probes.append(obs)
    row["peakPool"] = max(f[12] or 0 for f in w["phases"])
    row["peakLinear"] = max(f[14] or 0 for f in w["phases"])
    row["rotations"] = sum(f[2] is not None for f in w["phases"])
    row["opportunityWaits"] = sum(f[1] is not None for f in w["phases"])
    row["drawBeforeJoin"] = sum(a[2] is not None and b[1] is not None and b[1]+SLACK < a[2]
                                for a, b in zip(deps, deps[1:]))
    row["queueNotifications"] = sum(x[6] or 0 for x in own) if "stage" in mode or "flow" in mode else totals["notified"]
    row["copiedStage"] = sum(x[17] or 0 for x in own)
    row["copiedBank"] = sum(x[12] or 0 for x in own)
    for key in ("gap fieldMs latency replayMs pack scanMs materialize uploadMs output acquire submit "
                "completion validation wait critical admission pass drawMs motionMs advanceMs staging "
                "depth queued textureBytes storageBytes archiveBytes waitOpportunity rotationMs sealMs "
                "pageMs rows compared copied planes pooled journalCount hop retries opportunities "
                "bankCopy ahead pendingAdmission streamBytes streamMs streamImage reserve").split():
        values = w["gap"] if key == "gap" else w["metrics"].get(key, [None]*3)
        row.update(zip([key+str(q) for q in (50, 95, 99)], values))
    for worker in ("playback", "video", "sound"):
        key = "/"+worker+"-worker.js"
        row[worker+"Bytes"] = w["memory"].get(key)
        row[worker+"Busy"] = w["busy"].get(key)
    if test in ("inputs", "stream", "screens", "bare", "geometry", "shift"):
        assert [e["id"] for e in final["inputs"]] == list(range(1, 9))
        assert final.get("pcm")
    if test in ("delayed", "gpudelay", "pcm", "large", "breakdown"):
        assert final.get("pcm")
    for k in ("presented", "superseded", "missing"):
        row[k] = sum(e["status"] == k for e in final["inputs"])
    for k in ("applied", "sampleMs", "delay"):
        dist(row, k, (e[k] for e in final["inputs"] if k in e))
    if test == "audio":
        row["emptyReports"] = len(final.get("shortages", []))
    row.update(totals)
    return row


def trial(d):
    return tuple(d[k] for k in ("tree", "resident", "displayFilter", "warmup", "fixedFields", "paced",
                                "cpuThrottle", "localBiosProvided", "localMediaProvided"))


def summarize(corrected):
    series = defaultdict(dict)
    rows, probes, injections, labs = [], [], [], []
    manifest = current if corrected else original
    if corrected:
        # Match the exact original Chrome arms, guests, order, filters and durations.
        with gzip.open(HERE / "records.jsonl.gz", "rt") as f:
            expected = {d["label"]: trial(d) for name, d in map(json.loads, f)
                        if name == "runs468" and d["label"].split("-")[0] in reruns}
        assert len(expected) == 52
    for name, d in records(corrected):
        if corrected:
            assert name == "runs468" and trial(d) == expected.pop(d["label"])
        if name in ("runs468", "firefox"):
            rows.append(window(d, name, manifest, series, probes, injections))
        elif name in ("desktop-lab", "other-lab", "silent"):
            labs.append(lab(name, d))
        else:
            data[name].append(d)
    for (engine, test, guest, display), group in series.items():
        arms = [group[i] for i in range(len(group))]
        if test not in ("verify", "overlap", "states", "ui", "largecheck", "tallcheck"):
            assert arms == arms[::-1] and len(arms) == 2*len(set(arms)), (test, guest, display)
    if corrected:
        assert not expected, expected.keys()
        assert len(probes) == 12 and all("traceMiss" in p and "observedMiss" in p for p in probes)
    prefix = "corrected-" if corrected else ""
    print(prefix + "results", Counter(r["run"].split("-")[0] for r in rows),
          len(rows), "windows", sum(r["fields"] for r in rows), "fields")
    write(prefix + "results468.csv", rows)
    write(prefix + "presentation468.csv", probes)
    write(prefix + "injections468.csv", injections)
    if labs:
        write("lab468.csv", labs)
    return rows, labs


def faults(key, guests, points, kinds=("loss", "context", "invalid")):
    manifest = original
    reference = {}
    events = Counter()
    count = 0
    for d in data[key]:
        assert d["range"] == [80, 144] and d["pending"] == [0, 0] and d["peak"] == 2
        assert d["callbacks"] == d["credits"] == 144
        guest, at, mode = d["guest"], d["at"], d["mode"]
        if mode == "off":
            assert d["wasm"] == manifest["target/409/pkg/saturn_rust_bg.wasm"]
            assert [s[0] for s in d["samples"]] == list(range(at-1, 144))
            reference[guest, at] = d["samples"]
            continue
        assert d["worker"] == manifest[base+"/web/worker.js"]
        assert d["wasm"] == manifest[base+"/target/409/pkg/saturn_rust_bg.wasm"]
        recovered = [r[0] for r in d["failures"]]
        assert recovered in ([at-1, at], [at], [at, at+1])
        assert recovered == [c[0] for c in d["cost"]]
        for seq, _, chunks, charge, restore, rebuild, linear, size, seal, image in d["cost"]:
            assert chunks == restore == 0 and 0 < image <= charge <= 16*1024*1024
            assert linear > 0 and rebuild >= 0 and seal >= 0
            if (key == "overflow" and 30 <= seq <= 32 or
                    key in ("woven", "delayed-loss") and 72 <= seq <= 74):
                assert size >= 8388608
        assert d["samples"] == reference[guest, at][recovered[0]-at+1:]
        assert all(field == seq+1 and len(digest) == 64 for seq, field, digest in d["samples"])
        assert d["software"] == dict(fields=64, draws=64, direct=0, sampled=0, created=0,
                                     resolved=0, gpuRows=0, fallback=64*224)
        if key == "view-loss":
            assert d["viewDuringLoss"] == at
        count += len(d["samples"])
        events[guest, at, next(k for k in kinds if mode.endswith(k))] += 1
    assert events == Counter(product(guests, points, kinds)), (key, events)
    print(key, count, "paired fallback hashes")


def transitions():
    root = HERE if archive else OUT
    pinned = list(map(json.loads, (root / "sealed.txt").read_text().splitlines()))
    assert sum(d["fields"] for d in pinned) == 1710
    assert all(d["checked"] == d["fields"] for d in pinned)
    assert len([d for d in pinned if d["active"] and d["rows"] and d["replaced"]]) == 13
    control, *trials = map(json.loads, (root / "transitions.jsonl").read_text().splitlines())
    assert control["assets"] == dict(worker=current[base+"/web/worker.js"],
                                     wasm=current[base+"/target/409/pkg/saturn_rust_bg.wasm"])
    stock, omitted = control["stock"], control["unprimed"]
    assert [s[0] for s in stock] == list(range(73, 81)) and stock[0][2] == 448
    assert stock[0][3] != omitted[0][3] and stock[1:] == omitted[1:]
    assert [d["fault"] for d in trials[:3]] == ["loss", "invalid", "context"]
    for d in trials[:3]:
        assert d["at"] == d["recovered"][0] == 73 and d["samples"] == stock
    assert [d["first"] for d in trials[3:]] == list(range(70, 76))
    sizes = {72: 8388608, 73: 8388609, 74: 16777216}
    for d in trials[3:]:
        assert d["occupied"] == d["peak"] == 2 and d["pending"] == [0, 0, 0]
        ids = [[d["first"]+i, d["epoch"]+int(i >= 2)] for i in range(18)]
        assert [r[:2] for r in d["retired"]] == d["credits"] == ids
        assert [r[2] for r in d["retired"]] == [sizes.get(n, 0) for n, _ in ids[:2]] + [0]*16
        assert [r[3:] for r in d["retired"][:2]] == [[1, 0, True], [0, 1, True]]
        assert [r[5] for r in d["retired"][2:]] == [False] + [True]*15
        assert [r[:2] for r in d["checked"]] == [[n, i+1] for i, (n, _) in enumerate(ids[2:])]
        assert all(a == b and len(a) == 64 for _, _, a, b in d["checked"])
        assert len({r[2] for r in d["checked"]}) > 1
    print("1710 pinned images, 24 post-save and 96 post-reset comparisons")


if archive or "--corrected" in sys.argv:
    summarize(corrected=True)
if "--corrected" in sys.argv:
    sys.exit(0)
rows, labs = summarize(corrected=False)
if "--complete" in sys.argv:
    transitions()
    faults("overflow", ["deep", "parity"], range(29, 34))
    faults("woven", ["parity"], range(72, 75))
    faults("recovery", ["deep", "parity"], range(30, 33))
    faults("held-loss", ["prism"], [31], ["loss"])
    faults("view-loss", ["parity"], [30], ["loss"])
    faults("earlier", ["parity"], [30], ["loss"])
    assert [c[0] for c in data["earlier"][1]["cost"]] == [29, 30]
    faults("delayed-loss", ["parity"], [72])
    for name in ("large-saves", "fault-saves"):
        assert len(data[name]) == 6
        for sample in data[name]:
            assert [r["phase"] for r in sample["matched"]] == ["save", "step", "restore", "resume"]
            assert all(r["backup"] and r["pcm"] and r["board"] and r["renderer"] for r in sample["matched"])
    assert len(data["boundaries"]) == 3
    assert data["boundaries"][0]["cancel"]["pending"] == [0, 0, 0]
    assert data["boundaries"][-1]["downscale"]["equal"]
    assert [r["test"] for r in data["regressions"]] == ["view", "save", "play", "silent"]
    assert Counter((r["first"], r["test"]) for r in data["ports"]) == Counter(
        product(range(21, 25), ("view", "play", "save", "silent")))
    for r in data["regressions"] + data["ports"]:
        if "first" in r:
            n = (26 if r["test"] == "play" else 24) - r["first"]
            assert r["lengths"] == [8388608, 8388609, 16777216][:n]
        assert r["frames"] == r["credits"] == list(range(24)) and r["pending"] == [0, 0]
        assert r["bytes"] == 32768 and r["equal"]
        if r["test"] == "view":
            assert not r["errors"] and r["events"] == ["held", "redrawn s-video"]
        else:
            assert r["events"] == ["closed"] and len(r["errors"]) == 1
    assert len(data["limits468"]) == 16
    for entry in data["limits468"][:-1]:
        a, b = entry["results"]
        assert a["state"] == b["state"] and a["boundary"] == b["boundary"]
    t = data["limits468"][-1]
    assert (t["posted"], t["count"], t["extraRejected"]) == (67108864, 4, 4)
    assert {r["tree"] for r in data["tabs"]} == {"stock", "flow468"}
    for r in data["tabs"]:
        assert not r["events"] and len(r["packets"]) >= 75
        assert [v[0] for v in r["visibility"]] == ["visibilitychange", "freeze", "resume", "visibilitychange"]
        for i, (seq, fields, epoch, direct) in enumerate(r["packets"]):
            assert seq == i and fields == i+1 and direct == (r["tree"] == "flow468")
    expected = dict(verify=57, overlap=14, states=1, ui=1, warm=16, sustain=12,
                    isolated=6, gpudelay=6, pcm=6, held=6, pal=6, delayed=12,
                    stream=12, screens=12, bare=12, inputs=12, large=12,
                    breakdown=6, largecheck=4, timed=4, intro=8, audio=8,
                    profile=12, ablate=48, capacity=32, clean=56, paced=52,
                    repeatA=4, repeatB=4, geometry=6, shift=6, tallcheck=4,
                    unpaced=32)
    assert Counter(r["run"].split("-")[0] for r in rows) == expected
    assert Counter(r["source"] for r in labs) == {"desktop-lab": 8, "silent": 8, "other-lab": 12}
    assert all(bool(r["error"]) == (r["engine"] == "webkit") for r in labs)
    assert sum(r["checked"] for r in rows) == 896+336+144+24+256
    for row in rows:
        test, guest, *_ = row["run"].split("-")
        if test in ("clean", "paced") and "flow468" in row["run"]:
            if guest in ("index", "wide", "byte", "deep", "rotate"):
                key = ("rotationRows" if guest == "rotate" else
                       "byteRows" if guest in ("byte", "deep") else "indexedLatches")
                assert row["gpuRows"] == row[key] == 224*row["fields"]
            if guest == "loop":
                assert row["active"] == 0
