"""Reduce fresh or archived #464 trials with #462's FIFO and observer checks."""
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
records = HERE if archive else OUT
manifest = {path: digest for digest, path in
            (line.split() for line in (HERE / "SHA256SUMS").read_text().splitlines())}
# Validate historical windows against the pre-review client and bank worker.
measured = manifest.copy()
if archive:
    for line in (HERE / "measured.sha256").read_text().splitlines():
        digest, path = line.split()
        measured[path] = digest
SLACK = 0.31
# Keep the dual clock and marker accounting identical to the control.
source = (HERE.parent / "issue-462/results.py").read_text()
exec(source[source.index("def dist("):source.index("results, probes =")])


def rows(name):
    with (records / name).open() as stream:
        yield from map(json.loads, stream)


def windows():
    path = records / "windows.jsonl.gz"
    if archive:
        with gzip.open(path, "rt") as stream:
            yield from map(json.loads, stream)
    else:
        with gzip.GzipFile(path, "wb", mtime=0) as stream:
            for directory in ["runs464", "runsBank"]:
                for file in sorted((OUT / "445" / directory).glob("*.json")):
                    data = json.loads(file.read_bytes())
                    assert file.stem == data["label"]
                    if directory == "runsBank":
                        data["label"] = "bank" + file.stem
                    stream.write(json.dumps(data, separators=(",", ":")).encode() + b"\n")
                    yield data


def lab():
    table = []
    for item in rows("lab464.jsonl"):
        row = {k: item.get(k) for k in ("engine", "version", "topology", "policy", "hz", "burst", "error")}
        info = item.get("info", {})
        row.update({k: info.get(k) for k in ("gpu", "sameTask", "sameLater", "rafError")})
        ticks = info.get("ticks", [])
        dist(row, "interval", [b-a for a, b in zip(ticks, ticks[1:])])
        table.append(row)
        if item.get("error"):
            continue
        fields = item["fields"]
        assert [f["seq"] for f in fields] == list(range(36))
        assert fields[-1]["lost"] == "destroyed"
        row["sameSubmitted"] = sum(f["sameSubmitted"] for f in fields)
        assert all(f["submit"] >= max(f["admit"], f["privateSubmit"]) for f in fields)
        for start, end in [("sent", "arrival"), ("arrival", "privateSubmit"),
                           ("privateSubmit", "ready"), ("admit", "submit"),
                           ("submit", "done"), ("sent", "receipt")]:
            dist(row, end, (f[end]-f[start] for f in fields))
        expected = {}
        for f in fields:
            expected.setdefault(f["id"], f["sent"])
        observed = {}
        for time, red, green, blue, alpha in item["samples"]:
            if alpha == 255 and red == green == blue and red % 6 == 0 and red//6 in expected:
                observed.setdefault(red//6, time)
        row["identities"] = len(expected)
        row["misses"] = len(expected)-len(observed)
        dist(row, "sample", (t-expected[k] for k, t in observed.items()))
    write("lab464.csv", table)


def reduce_window(d):
    label, mode, tree = d["label"], d["resident"], d["tree"]
    test, guest, *_ = label.split("-")
    w, = d["windows"]
    n, t, final = w["fields"], w["totals"], d["final"]
    group = series[test, guest, d["displayFilter"]]
    index = int(label.split("-")[-1])
    assert index not in group
    group[index] = mode
    events, deps, gen = w["timeline"], w["dependencies"], w["generations"]
    own = w["ownership"]
    assert not d["errors"] and not final["failures"] and d["AudioWorklet"]
    assert n == d["fixedFields"] == len(events) == len(gen) == len(deps) == len(own)
    assert w["range"] == [d["warmup"], d["warmup"]+n]
    assert n == w["draws"]+w["direct"] and final["display"]["peakPendingFrames"] <= 2
    assert all(b[0] == a[0]+1 and b[7] >= a[7] for a, b in zip(events, events[1:]))
    hashes = d["hashes"]
    pkg = "target/409/pkg" if mode == "off" else tree+"/target/409/pkg"
    assert hashes["saturn_rust_bg.wasm"] == hashes["pkg/saturn_rust_bg.wasm"] == manifest[pkg+"/saturn_rust_bg.wasm"]
    if mode != "off":
        for file in ["display.js", "worker.js", "resident.js", "page.js"]:
            assert hashes[file] == measured[tree+"/web/"+file], (label, file)
        assert n == w["direct"] == t["completed"]+t["reuse"] and w["adapter"][2] is False
        assert t["fences"] == t["validated"] == t["notified"] == t["completed"]
        assert all((g[3] or 0) <= 2 and g[9] == g[10]+g[11] for g in gen)
        if "check" in mode:
            assert w["checked"] == n and w["checkedReuse"] == t["reuse"]
            assert w["maxError"] <= int(d["displayFilter"] != "clean")
            if guest in ("mixed", "parity"):
                assert t["rawCheck"] == t["motion"] > 0
        if "pages" in mode:
            assert all(0 < f[12] <= 32*1024*1024 and 0 < f[13] <= 4096 for f in w["phases"])
        if "stage" in mode:
            assert hashes["video-render-client.js"] == measured[tree+"/web/video-render-client.js"]
            for e, dep, tag in zip(events, deps, own):
                assert tag[0] == e[0]
                if dep[1] is not None:
                    assert dep[1]+SLACK >= e[3] and dep[1] <= dep[2] <= e[6] <= e[7]+SLACK, (label, e, dep)
                else:
                    assert e[8]
            if guest == "deep":
                assert sum(x[7] or 0 for x in own) == t["byteRows"] > 0
                assert t["shared"] > 0
    if test == "bare":
        assert final["raf"] and not final["observed"] and not final.get("trace")
    if "raf" in final and test != "bare":
        probes.append(observations(label, final, events))
    row = dict(run=label, paced=int(d["paced"]), warm=d["warmup"], fields=n,
               ready=d["ready"], first=w["firstMs"], fps=w["fps"], peak=final["display"]["peakPendingFrames"],
               maxGap=w["max"], over33=w["over33"], direct=w["direct"],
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
    row["queueNotifications"] = sum(x[6] or 0 for x in own) if "stage" in mode else t["notified"]
    row["paired"] = sum(x[5] == 2 for x in own)
    row["nextPrivateBeforePCM"] = sum(b[3] is not None and a[1] is not None and b[3]+SLACK < a[1]
                                     for a, b in zip(w["pcmOrder"], w["pcmOrder"][1:]))
    row["deepRows"] = sum(x[7] or 0 for x in own)
    for k in ("gap fieldMs latency replayMs pack scanMs materialize uploadMs output acquire submit "
              "completion validation wait critical admission pass drawMs motionMs advanceMs staging "
              "depth queued textureBytes storageBytes archiveBytes waitOpportunity rotationMs sealMs "
              "pageMs rows compared copied planes pooled journalCount hop retries opportunities "
              "bankCopy ahead pendingAdmission").split():
        values = w["gap"] if k == "gap" else w["metrics"].get(k, [None]*3)
        row.update(zip([k+str(q) for q in (50, 95, 99)], values))
    for worker in ("playback", "video", "sound"):
        key = "/"+worker+"-worker.js"
        row[worker+"Bytes"] = w["memory"].get(key)
        row[worker+"Busy"] = w["busy"].get(key)
    for k in ("presented", "superseded", "missing"):
        row[k] = sum(e["status"] == k for e in final["inputs"])
    for k in ("applied", "sampleMs", "delay"):
        dist(row, k, (e[k] for e in final["inputs"] if k in e))
    if test == "audio":
        shortages = final.get("shortages", [])
        assert all(received == rendered and queued == 0 and rate == 44100 and not stretch
                   for _, rate, received, rendered, _, queued, stretch, _ in shortages)
        row["emptyReports"] = len(shortages)
    row.update(t)
    return row


series = defaultdict(dict)
probes = []
results = [reduce_window(d) for d in windows()]
counts = Counter(r["run"].split("-")[0] for r in results)
print(counts, len(results), "windows", sum(r["fields"] for r in results), "fields")
write("results464.csv", results)
write("presentation464.csv", probes)
if (records / "lab464.jsonl").exists():
    lab()


def check_faults(file, expected, tree="stage"):
    controls = {}
    comparisons = 0
    tested = Counter()
    for r in rows(file+".jsonl"):
        key = r["guest"], r["at"]
        assert r["range"] == [80, 144] and r["pending"] == [0, 0]
        assert r["peak"] == 2 and r["callbacks"] == r["credits"] == r["range"][1]
        if r["mode"] == "off":
            assert not r["failures"] and r["wasm"] == manifest["target/409/pkg/saturn_rust_bg.wasm"]
            assert key not in controls
            assert [s[0] for s in r["samples"]] == list(range(r["at"]-1, r["callbacks"]))
            controls[key] = {s[0]: s for s in r["samples"]}
            continue
        prefix = "target/445/"+tree+"/"
        assert r["wasm"] == manifest[prefix+"target/409/pkg/saturn_rust_bg.wasm"]
        assert r["worker"] == (near if file == "near" else manifest[prefix+"web/worker.js"])
        recovered = [f[0] for f in r["failures"]]
        assert len(recovered) <= 2 and key[1] in recovered
        assert recovered == [c[0] for c in r["cost"]]
        for seq, rotated, chunks, pooled, restore, replay, linear in r["cost"]:
            assert 0 < pooled <= 32*1024*1024 and linear > 0
            assert 0 < chunks <= 4096 and restore >= 0 and replay >= 0
            if file != "near":
                assert rotated == int(seq == 31)
        if file == "near":
            assert r["cost"][0][2] >= 19
        if file.startswith("view"):
            assert r["viewDuringLoss"] == 30
            assert recovered == ([29, 30] if file == "view-earlier" else [30, 31])
        assert recovered[0] in (r["at"]-1, r["at"])
        assert recovered == list(range(recovered[0], recovered[0]+len(recovered)))
        assert r["samples"] == [controls[key][i] for i in range(recovered[0], r["callbacks"])]
        for seq, field, digest in r["samples"]:
            assert field == seq+1 and len(bytes.fromhex(digest)) == 32
        sw = r["software"]
        assert sw["draws"] == sw["fields"] == 64 and sw["fallback"] == 64*224
        assert all(not sw[k] for k in ("direct", "sampled", "created", "resolved", "gpuRows"))
        comparisons += len(r["samples"])
        fault = next(f for f in ("loss", "context", "invalid") if r["mode"].endswith(f))
        tested[key + (fault,)] += 1
    assert tested == Counter(expected)
    print(file, comparisons, "paired fallback hashes")


if "--complete" in sys.argv:
    near = "3bf854971476759505cb82f0a0580fd3fd6e3725c5fe196d9f9a74049ea95a71"
    assert near != manifest["target/445/stage/web/worker.js"]
    faults = ["loss", "context", "invalid"]
    check_faults("recovery", [(g, at, f) for g in ("deep", "parity")
                              for at in (30, 31, 32) for f in faults])
    check_faults("near", [("parity", 35, "invalid")])
    check_faults("held-loss", [("prism", 31, "loss")])
    check_faults("view-loss", [("parity", 30, "loss")])
    check_faults("view-earlier", [("parity", 30, "loss")])
    checks = list(rows("regressions.jsonl"))
    assert [(r["tree"], r["test"]) for r in checks] == [
        ("stage", "view"), ("bank", "view"), ("stage", "save"), ("stage", "play"), ("stage", "silent")]
    for r in checks:
        assert r["frames"] == r["credits"] == list(range(24))
        assert r["pending"] == [0, 0] and r["peak"] == 2 and r["equal"] and r["bytes"] == 32768
        if r["test"] == "view":
            assert not r["errors"] and r["events"] == ["held", "redrawn s-video"]
        else:
            assert r["events"] == ["closed"] and len(r["errors"]) == 1 and r["ms"] < 7500
            if r["test"] != "play":
                assert r["rejected"] == r["errors"][0]
    for (test, guest, display), order in series.items():
        if test not in {"ui", "states", "verify", "overlap", "banks"}:
            modes = [order[i] for i in range(len(order))]
            assert modes == modes[::-1] and len(set(modes))*2 == len(modes)
    assert counts == dict(verify=56, overlap=14, banks=14, ui=1, states=1, shell=24,
                          throughput=16, capacity=32, warm=16, isolated=12, prior=32,
                          ablate=36, sustain=12, inputs=4, timed=4, audio=8, profile=18,
                          intro=8, split=24, clean=52, paced=52, queues=24, bankdelayed=6,
                          pal=6, delayed=6, stream=6, screens=6, bare=6, held=6, pcm=6, light=6)
    assert sum(r["checked"] for r in results) == 1456
    for r in results:
        test = r["run"].split("-")[0]
        assert r["paced"] == int(test not in {"verify", "banks", "throughput", "capacity", "shell"})
        if test == "warm":
            assert (r["warm"], r["fields"]) == (340, 120)
        if test == "sustain":
            assert (r["warm"], r["fields"]) == (80, 480)
        if test == "inputs":
            assert r["presented"] == 8
    check_faults("bank-loss", [(g, 30, f) for g in ("deep", "parity") for f in faults], "bank")
    assert sum(1 for _ in rows("fault-saves.jsonl")) == 6
    cases = list(rows("limits.jsonl"))
    assert len(cases) == 8
    for item in cases:
        assert (item["guard"] == "accepted") == (item["bytes"] <= 8388608)
        assert (item["wire"] == "accepted") == (item["bytes"] <= 16777216)
    for filename, engines in [("lab464.jsonl", {"chromium", "firefox", "webkit"}),
                              ("silent.jsonl", {"chromium", "firefox"})]:
        runs = list(rows(filename))
        assert {r["engine"] for r in runs} == engines
        for engine in engines:
            assert {r["topology"] for r in runs if r["engine"] == engine} == {"direct", "page", "nested"}
        for r in runs:
            if not r.get("error"):
                assert [f["seq"] for f in r["fields"]] == list(range(36))
                assert bool(r["samples"]) == (filename != "silent.jsonl")
    for name in ["lifecycle", "ff-tabs", "foreground", "minimized"]:
        traces = list(rows(name+".jsonl"))
        assert [r["tree"] for r in traces] == ["stock", "stage", "bank"]
        for trace in traces:
            assert not trace["events"] and len(trace["packets"]) >= 75
            epoch = trace["packets"][0][2]
            for i, packet in enumerate(trace["packets"]):
                assert packet == [i, i+1, epoch, trace["tree"] != "stock"]
    for probe in probes:
        assert not probe.get("observedReverse") and not probe.get("traceReverse")
    if archive:
        assert sorted(r["nextPrivateBeforePCM"] for r in results
                      if r["run"].startswith("bankdelayed-")) == [0, 0, 0, 0, 10, 10]
    cross = list(rows("cross.jsonl"))
    assert Counter(c["engine"] for c in cross) == {"firefox": 4, "webkit": 2}
    for case in cross:
        w, = case["window"]["windows"]
        assert w["fields"] == 24
        if case["status"]:
            assert case["engine"] == "webkit" and w["draws"] == 24 and not w["direct"]
        elif "stage" in case["label"]:
            assert w["direct"] == 24
    print("Checked coverage, order, completion, readbacks, faults and API probes")
