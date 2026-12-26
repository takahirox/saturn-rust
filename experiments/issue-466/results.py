"""Validate raw work, software oracles and asset identity, then regenerate tables."""
import csv
import gzip
import json
import math
import sys
from collections import Counter, defaultdict
from pathlib import Path

HERE = Path(__file__).parent
OUT = Path("target")
OUT.mkdir(exist_ok=True)
archive = "--archive" in sys.argv
complete = "--complete" in sys.argv
manifest = dict((name, sha) for sha, name in
                (line.split() for line in (HERE / "SHA256SUMS").read_text().splitlines()))
SLACK = .31
# Freeze the previous nearest-rank and cross-clock observer definitions.
prior = (HERE.parent / "issue-462/results.py").read_text()
exec(prior[prior.index("def dist("):prior.index("results, probes =")])


def records():
    path = OUT / "records.jsonl.gz"
    if archive:
        with gzip.open(HERE / path.name, "rt") as stream:
            for line in stream:
                yield json.loads(line)
        return
    with gzip.GzipFile(path, "wb", mtime=0) as stream:
        for name in ("runs466", "android"):
            for f in sorted((OUT / "445" / name).glob("*.json")):
                if name == "android" and not f.name.startswith("phone-"):
                    continue
                item = json.loads(f.read_bytes())
                assert item["label"] == f.stem
                stream.write(json.dumps(["windows", item], separators=(",", ":")).encode()+b"\n")
                yield "windows", item
        for name in ("desktop-lab", "android-lab", "pulse", "silent", "combine", "cross",
                     "limits464", "limits466", "woven", "recovery", "overflow", "held-loss",
                     "view-loss", "boundaries", "fault-saves", "large-saves", "regressions",
                     "lifecycle", "headed", "tabs", "firefox", "phone-check", "safari",
                     "phone-paced", "phone-diag", "mobile-paused", "phone-timer",
                     "ports", "transport", "phone-crt", "phone-match"):
            f = OUT / (name+".jsonl")
            if not f.exists():
                continue
            for line in f.read_text().splitlines():
                item = json.loads(line)
                stream.write(json.dumps([name, item], separators=(",", ":")).encode()+b"\n")
                yield name, item


def window(d):
    label, mode, tree = d["label"], d["resident"], d["tree"]
    test, guest, *_ = label.split("-")
    w, = d["windows"]
    n, totals, final = w["fields"], w["totals"], d["final"]
    timeline, deps, own = w["timeline"], w["dependencies"], w["ownership"]
    group = series[test, guest, d["displayFilter"]]
    index = int(label.split("-")[-1])
    assert index not in group
    group[index] = mode
    assert not d["errors"] and not final["failures"] and d["AudioWorklet"]
    assert n == d["fixedFields"] == len(timeline) == len(deps) == len(own)
    assert w["range"] == [d["warmup"], d["warmup"]+n]
    assert n == w["draws"]+w["direct"] and final["display"]["peakPendingFrames"] <= 2
    assert all(b[0] == a[0]+1 and b[7] >= a[7] for a, b in zip(timeline, timeline[1:]))
    assert d["paced"] == (test not in ("verify", "throughput", "capacity", "shell"))
    hashes = d["hashes"]
    pkg = "target/409/pkg" if mode == "off" else tree+"/target/409/pkg"
    assert hashes["saturn_rust_bg.wasm"] == hashes["pkg/saturn_rust_bg.wasm"] == manifest[pkg+"/saturn_rust_bg.wasm"]
    if mode != "off":
        for f in ("display.js", "worker.js", "resident.js", "page.js"):
            assert hashes[f] == manifest[tree+"/web/"+f], (label, f)
        assert n == w["direct"] == totals["completed"]+totals["reuse"] and w["adapter"][2] is False
        assert totals["fences"] == totals["validated"] == totals["notified"] == totals["completed"]
        assert all((g[3] or 0) <= 2 and g[9] == g[10]+g[11] for g in w["generations"])
        if "flow" in mode and d["paced"] and test != "audio":
            for asset in ("audio.js", "audio-worklet.js"):
                assert hashes[asset] == manifest[tree+"/web/"+asset]
        if "check" in mode:
            assert w["checked"] == n and w["checkedReuse"] == totals["reuse"]
            assert w["maxError"] <= int(d["displayFilter"] != "clean")
            if guest in ("mixed", "parity"):
                assert totals["rawCheck"] == totals["motion"] > 0
        if "flow" in mode or "stage" in mode:
            if test != "large":
                assert hashes["video-render-client.js"] == manifest[tree+"/web/video-render-client.js"]
            for e, dep, tag, phase in zip(timeline, deps, own, w["phases"]):
                assert tag[0] == e[0]
                assert 0 <= phase[13] <= 4096 and phase[12] <= 32*1024*1024+704*512*4
                if dep[1] is not None:
                    assert dep[1]+SLACK >= e[3] and dep[1] <= dep[2] <= e[6] <= e[7]+SLACK, (label, e, dep)
                else:
                    assert e[8]
            if test == "large":
                assert [r[0] for r in own if (r[9] or 0) >= 8388608] == [72, 73, 74]
    if test == "ui":
        assert len(set(final["shots"])) == 4
        x, y, u, v, ratio, _ = final["geometry"]
        assert (x, y) == (u, v) and ratio == 2
    if test == "states":
        assert final["states"]["restoreMs"] > 0
    if test == "bare":
        assert final["raf"] and not final["observed"] and not final.get("trace")
    elif "raf" in final:
        obs = observations(label, final, timeline)
        if test == "inputs":
            assert len(final["inputs"]) == 8
            for method in ("observed", "trace"):
                first = {}
                for seq, t, *_ in final[method]:
                    first.setdefault(seq, t-(final["offset"] if method == "trace" else 0))
                delays = [first[e["seq"]]-e["local"] for e in final["inputs"] if e.get("seq") in first]
                obs[method+"Inputs"] = len(delays)
                dist(obs, method+"Input", delays)
        probes.append(obs)
    row = dict(run=label, paced=int(d["paced"]), warm=d["warmup"], fields=n,
               ready=d["ready"], first=w["firstMs"], fps=w["fps"], peak=final["display"]["peakPendingFrames"],
               maxGap=w["max"], over33=w["over33"], direct=w["direct"], active=w["active"],
               checked=w["checked"], maxError=w["maxError"], chunks=w["chunks"], bytes=w["bytes"],
               cpuFrameBytes=w["workerFrameBytes"], glBytes=w["uploadBytes"])
    for k in ("rendered", "received", "underflow", "dropped"):
        row[k] = w["audioAfter"][k]-w["audioBefore"][k]
    row["avQueueMs"] = 1000*w["audioAfter"]["queued"]/44100
    row["peakPool"] = max(f[12] or 0 for f in w["phases"])
    row["peakLinear"] = max(f[14] or 0 for f in w["phases"])
    row["rotations"] = sum(f[2] is not None for f in w["phases"])
    row["opportunityWaits"] = sum(f[1] is not None for f in w["phases"])
    row["drawBeforeJoin"] = sum(a[2] is not None and b[1] is not None and b[1] < a[2]
                                for a, b in zip(deps, deps[1:]))
    row["privateBeforePCM"] = sum(p[3] is not None and p[3]+SLACK < p[1] for p in w["pcmOrder"])
    row["privateReadyBeforePCM"] = sum(o[2] is not None and o[2]+SLACK < p[1]
                                       for o, p in zip(own, w["pcmOrder"]))
    row["queueNotifications"] = sum(x[6] or 0 for x in own) if "stage" in mode or "flow" in mode else totals["notified"]
    row["paired"] = sum(x[5] == 2 for x in own)
    row["nextPrivateBeforePCM"] = sum(b[3] is not None and a[1] is not None and b[3]+SLACK < a[1]
                                     for a, b in zip(w["pcmOrder"], w["pcmOrder"][1:]))
    for key in ("gap fieldMs latency replayMs pack scanMs materialize uploadMs output acquire submit "
                "completion validation wait critical admission pass drawMs motionMs advanceMs staging "
                "depth queued textureBytes storageBytes archiveBytes waitOpportunity rotationMs sealMs "
                "pageMs rows compared copied planes pooled journalCount hop retries opportunities "
                "bankCopy ahead pendingAdmission streamBytes streamMs streamImage").split():
        values = w["gap"] if key == "gap" else w["metrics"].get(key, [None]*3)
        row.update(zip([key+str(q) for q in (50, 95, 99)], values))
    for worker in ("playback", "video", "sound"):
        key = "/"+worker+"-worker.js"
        row[worker+"Bytes"] = w["memory"].get(key)
        row[worker+"Busy"] = w["busy"].get(key)
    for k in ("presented", "superseded", "missing"):
        row[k] = sum(e["status"] == k for e in final["inputs"])
    for k in ("applied", "sampleMs", "delay"):
        dist(row, k, (e[k] for e in final["inputs"] if k in e))
    if test == "audio":
        row["emptyReports"] = len(final.get("shortages", []))
    row.update(totals)
    return row


def lab(name, r):
    row = dict(source=name, **{k: r.get(k) for k in ("engine", "version", "policy", "hz", "burst", "error")})
    if r.get("error"):
        return row
    ticks = r["info"]["ticks"]
    dist(row, "interval", (b-a for a, b in zip(ticks, ticks[1:])))
    fields = r["fields"]
    assert [f["seq"] for f in fields] == list(range(36))
    assert fields[-1]["lost"] == "destroyed"
    assert all(f["submit"] >= max(f["admit"], f["privateSubmit"]) for f in fields)
    assert all(f.get("red", f["id"]*6) == f["id"]*6 for f in fields)
    for end in ("arrival", "privateSubmit", "submit", "mapped", "fence", "receipt"):
        dist(row, end, (f[end]-f["sent"] for f in fields if end in f))
    first, expected = {}, {}
    for f in fields:
        expected.setdefault(f["id"], f["sent"])
    for t, red, green, blue, alpha in r["samples"]:
        if alpha == 255 and red == green == blue and red % 6 == 0 and red//6 in expected:
            first.setdefault(red//6, t)
    row["samples"] = len(r["samples"])
    if r["samples"]:
        row["misses"] = len(expected)-len(first)
        dist(row, "observed", (t-expected[k] for k, t in first.items()))
    return row


series, data = defaultdict(dict), defaultdict(list)
probes, results, labs = [], [], []
for name, r in records():
    if name == "windows":
        results.append(window(r))
    elif name in ("desktop-lab", "android-lab", "pulse", "silent", "combine"):
        labs.append(lab(name, r))
    else:
        data[name].append(r)
counts = Counter(r["run"].split("-")[0] for r in results)
print(counts, len(results), "windows", sum(r["fields"] for r in results), "fields")
write("results466.csv", results)
write("presentation466.csv", probes)
write("lab466.csv", labs)


def faults(name, expected):
    controls = {}
    checked = 0
    failures = Counter()
    for row in data[name]:
        key = row["guest"], row["at"]
        assert row["range"] == [80, 144] and row["pending"] == [0, 0]
        assert row["peak"] == 2 and row["callbacks"] == row["credits"] == 144
        if row["mode"] == "off":
            assert not row["failures"] and row["wasm"] == manifest["target/409/pkg/saturn_rust_bg.wasm"]
            assert key not in controls
            assert [s[0] for s in row["samples"]] == list(range(row["at"]-1, 144))
            controls[key] = {s[0]: s for s in row["samples"]}
            continue
        prefix = "target/445/flow/"
        assert row["wasm"] == manifest[prefix+"target/409/pkg/saturn_rust_bg.wasm"]
        assert row["worker"] == manifest[prefix+"web/worker.js"]
        recovered = [f[0] for f in row["failures"]]
        assert len(recovered) <= 2 and key[1] in recovered
        assert recovered == [c[0] for c in row["cost"]]
        for seq, _, chunks, charge, restore, replay, linear, streamed, cost, image in row["cost"]:
            assert 0 <= chunks <= 4096 and 0 < charge <= 32*1024*1024+704*512*4
            assert linear > 0 and restore >= 0 and replay >= 0
            if name == "overflow" and 30 <= seq <= 32 or name == "woven" and 72 <= seq <= 74:
                assert streamed >= 8388608 and cost >= 0
                assert image == 320*4*(448 if name == "woven" else 224)
        if name == "view-loss":
            assert row["viewDuringLoss"] == 30
        assert recovered[0] in (key[1]-1, key[1])
        assert recovered == list(range(recovered[0], recovered[0]+len(recovered)))
        assert row["samples"] == [controls[key][i] for i in range(recovered[0], 144)]
        for seq, field, digest in row["samples"]:
            assert field == seq+1 and len(bytes.fromhex(digest)) == 32
        sw = row["software"]
        assert sw["draws"] == sw["fields"] == 64 and sw["fallback"] == 64*224
        assert not any(sw[k] for k in ("direct", "sampled", "created", "resolved", "gpuRows"))
        checked += len(row["samples"])
        fault = next(f for f in ("loss", "context", "invalid") if row["mode"].endswith(f))
        failures[key + (fault,)] += 1
    assert failures == Counter(expected)
    print(name, checked, "paired fallback hashes")


if complete or "--faults" in sys.argv:
    from itertools import product
    kinds = ["loss", "invalid", "context"]
    faults("overflow", product(["deep", "parity"], range(29, 34), kinds))
    faults("woven", product(["parity"], range(72, 75), kinds))
    faults("recovery", product(["deep", "parity"], range(30, 33), kinds))
    faults("held-loss", [("prism", 31, "loss")])
    faults("view-loss", [("parity", 30, "loss")])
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
    assert len(data["limits464"]) == 8
    for r in data["limits464"]:
        assert (r["guard"] == "accepted") == (r["bytes"] <= 8388608)
        assert (r["wire"] == "accepted") == (r["bytes"] <= 16777216)
    transport, = data["transport"]
    assert (transport["posted"], transport["count"], transport["extraRejected"]) == (67108864, 4, 4)
    assert len(bytes.fromhex(transport["digest"])) == 32
    assert len(data["limits466"]) == 14
    assert {r["name"] for r in data["limits466"] if not r.get("digest")} == {
        "legacy-16777217", "too-many", "clock-over", "truncated"}
    assert {r["tree"] for r in data["tabs"]} == {"stock", "flow"}
    for r in data["tabs"]:
        assert not r["events"] and len(r["packets"]) >= 75
        assert [v[0] for v in r["visibility"]] == ["visibilitychange", "freeze", "resume", "visibilitychange"]
        for i, (seq, fields, epoch, direct) in enumerate(r["packets"]):
            assert seq == i and fields == i+1 and direct == (r["tree"] == "flow")

if complete:
    expected = dict(verify=56, overlap=14, shell=24, states=1, ui=1, warm=16,
                    sustain=12, isolated=6, held=6, pal=6, delayed=8, stream=6,
                    screens=6, bare=6, inputs=4, large=6, timed=4, intro=8, audio=8,
                    profile=18, queues=48, ablate=32, throughput=16, capacity=32,
                    prior=32, clean=52, paced=52, repeatA=4, repeatB=4, phone=16)
    assert counts == expected, counts
    for (test, guest, display), group in series.items():
        arms = [group[i] for i in range(len(group))]
        assert arms == arms[::-1], (test, guest, display)
        if test not in ("verify", "overlap", "states", "ui"):
            assert len(arms) == 2*len(set(arms))
    assert len(probes) == 42
    assert all(p.get("observedReverse", 0) == p.get("traceReverse", 0) == 0 for p in probes)
    for p in probes:
        if p["run"].startswith("held-"):
            assert p["identities"] == 29 and p["missing"] == 0
    for row in results:
        test, guest, *_ = row["run"].split("-")
        if test in ("clean", "paced") and "flow" in row["run"]:
            if guest in ("index", "wide", "byte", "deep", "rotate"):
                key = ("rotationRows" if guest == "rotate" else
                       "byteRows" if guest in ("byte", "deep") else "indexedLatches")
                assert row["gpuRows"] == row[key] == 224*row["fields"]
            if guest == "loop":
                assert row["active"] == 0
    assert sum(row["checked"] for row in results) == 1232
    assert Counter(row["source"] for row in labs) == dict(
        **{"desktop-lab": 40, "android-lab": 16}, pulse=12, silent=32, combine=16)
    assert all(bool(row["error"]) == (row["engine"] == "webkit") for row in labs)
    assert len(data["safari"]) == 1
    for name, count in [("phone-timer", 4), ("phone-diag", 4), ("phone-paced", 4),
                        ("phone-crt", 4), ("phone-match", 4), ("phone-check", 1),
                        ("cross", 6), ("firefox", 8)]:
        assert len(data[name]) == count, name
        for run in data[name]:
            record = run.get("window")
            if not record:
                assert run["status"] != 0
                continue
            w, = record["windows"]
            if record["resident"] == "off":
                assert w["draws"] == w["fields"]
                continue
            tree = record["tree"]
            for asset in ("worker.js", "display.js"):
                assert record["hashes"][asset] == manifest[tree+"/web/"+asset]
            if run["status"] == 0:
                assert w["direct"] == w["fields"] and w["adapter"][2] is False
                if "check" in record["resident"]:
                    assert w["checked"] == w["fields"]
                    assert w["maxError"] <= int(record["displayFilter"] != "clean")
    for run in data["phone-match"]:
        if run["window"]:
            w, = run["window"]["windows"]
            assert w["direct"] == w["checked"] == w["fields"] == 16
            assert w["totals"]["motion"] == w["totals"]["rawCheck"] > 0
            assert (w["maxError"] <= 1) == (run["status"] == 0)
    paused, = data["mobile-paused"]
    assert [(r[0], r[1]) for r in paused["rows"]] == [(i, 0) for i in range(48, 72)]
