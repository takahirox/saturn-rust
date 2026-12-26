"""Check the served builds and FIFO work and reduce the original field windows."""
import argparse
import csv
import gzip
import json
import math
from collections import Counter
from pathlib import Path

HERE = Path(__file__).parent
OUT = Path("target")
OUT.mkdir(exist_ok=True)
SLACK = .31  # milliseconds across performance.timeOrigin clocks, as in #458
parser = argparse.ArgumentParser()
parser.add_argument("--archive", action="store_true")
parser.add_argument("--complete", action="store_true")
args = parser.parse_args()
manifest = {path: digest for digest, path in
            (line.split() for line in (HERE / "SHA256SUMS").read_text().splitlines())}

# The original performance sweep predates the redraw fix. Pin that worker
# only for archived windows. Fresh runs and fault probes use the fixed one.
worker_path = "target/445/exp/web/worker.js"
window_manifest = manifest.copy()
if args.archive:
    window_manifest[worker_path] = "5c442b876b105e677d45207aac3bd60ed144e5c20d318c0183ced3f4f3f302b3"
near_worker = "f58e4fbe494d67eef86ddee3b158f598e52476aa5c8b8330224155ff388b9208"


def windows():
    name = "windows.jsonl.gz"
    if args.archive:
        with gzip.open(HERE / name, "rt") as stream:
            yield from map(json.loads, stream)
    else:
        with gzip.GzipFile(OUT / name, "wb", mtime=0) as stream:
            for file in sorted((OUT / "445/runs462").glob("*.json")):
                raw = file.read_bytes()
                data = json.loads(raw)
                assert data["label"] == file.stem
                stream.write(raw + b"\n")
                yield data


def dist(row, name, samples):
    values = sorted(samples)
    for q in (50, 95, 99):
        row[name+str(q)] = values[math.ceil(len(values)*q/100)-1] if values else None


def observations(label, final, timeline):
    held = label.startswith("held-")
    expected = {s//3 if held else s: start for s, _, start, *_ in reversed(timeline)}
    if held:
        expected = {k: v for k, v in expected.items()
                    if k*3 >= timeline[0][0] and k*3+2 <= timeline[-1][0]}
    row = dict(run=label, identities=len(expected))
    dist(row, "raf", (b-a for a, b in zip(final["raf"], final["raf"][1:])))
    dist(row, "read", (s[2] for s in final["observed"]))
    absent = set(expected)
    for method in ["observed", "trace"]:
        if not final.get(method):
            continue
        offset = final["offset"] if method == "trace" else 0
        samples = [(i, t-offset) for i, t, *_ in final[method]
                   if i in expected and min(expected.values()) <= t-offset <= timeline[-1][7]+100]
        first = {}
        for i, t in samples:
            first.setdefault(i, t)
        assert first, label
        absent.difference_update(first)
        row[method+"Miss"] = len(expected)-len(first)
        row[method+"Repeat"] = len(samples)-len(first)
        row[method+"Reverse"] = sum(a[0]>b[0] for a,b in zip(samples,samples[1:]))
        dist(row, method, (t-expected[i] for i,t in first.items()))
        dist(row, method+"Gap", (b-a for a,b in zip(first.values(), list(first.values())[1:])))
    assert bool(final["observed"]) == (not label.startswith(("light-", "screens-")))
    assert bool(final.get("trace")) == (not label.startswith(("pcm-", "stream-")))
    if not held:
        # Use the application callback for stock and final submission for
        # GPU. Count only intervals with no sampled opportunity even after
        # expanding by the cross-clock uncertainty. DrawFrame is page-wide.
        clocks = {"raf": final["raf"]}
        if final.get("trace"):
            clocks["draw"] = [t-final["offset"] for t in final["drawTimes"]]
        starts = [(r[0], r[5] or r[7]) for r in timeline]
        for kind, ticks in clocks.items():
            empty = {seq for (seq, a), (_, b) in zip(starts,starts[1:])
                     if not any(a-SLACK <= t <= b+SLACK for t in ticks)}
            row[kind+"Empty"] = len(empty)
            row[kind+"EmptyMissing"] = len(empty & absent)
        for lost, name in [(True,"miss"), (False,"seen")]:
            dist(row,name+"Interval",(b-a for (seq,a),(_,b) in zip(starts,starts[1:])
                                      if (seq in absent)==lost))
    row["missing"] = len(absent)
    row["ids"] = " ".join(map(str, sorted(absent)))
    return row


def write(name, rows):
    if not rows:
        return
    with (OUT / name).open("w", newline="") as f:
        writer = csv.DictWriter(f, dict.fromkeys(k for row in rows for k in row), lineterminator="\n")
        writer.writeheader()
        for row in rows:
            writer.writerow({k:round(v,5) if isinstance(v,float) else v for k,v in row.items()})


results, probes = [], []
groups = Counter()
pairs = {}
for data in windows():
    label, mode, tree = data["label"], data["resident"], data["tree"]
    test, guest, *_ = label.split("-")
    groups[test] += 1
    key = test, guest, data["displayFilter"]
    series = pairs.setdefault(key,{})
    index = int(label.split("-")[-1])
    assert index not in series
    series[index] = mode
    w, = data["windows"]
    t, m, final = w["totals"], w["metrics"], data["final"]
    n, peak = w["fields"], final["display"]["peakPendingFrames"]
    events, deps = w["timeline"], w["dependencies"]
    assert data["AudioWorklet"] and not data["errors"] and peak <= 2 and not final["failures"]
    assert len(events) == len(deps) == n == data["fixedFields"] == w["direct"]+w["draws"]
    assert w["range"] == [data["warmup"], data["warmup"]+n]
    assert all(b[0]==a[0]+1 and b[7]>=a[7] for a,b in zip(events,events[1:]))
    pkg = "target/409/pkg" if mode=="off" else tree+"/target/409/pkg"
    hashes = data["hashes"]
    assert hashes["saturn_rust_bg.wasm"] == hashes["pkg/saturn_rust_bg.wasm"] == manifest[pkg+"/saturn_rust_bg.wasm"]
    if mode!="off":
        for asset in ["display.js","worker.js","resident.js","page.js"]:
            assert hashes[asset] == window_manifest[tree+"/web/"+asset], label
        assert n == w["direct"] == t["completed"]+t["reuse"] and w["adapter"][2] is False
        assert t["fences"] == t["validated"] == t["notified"] == t["completed"]
        assert all((g[3] or 0)<=2 and g[9]==g[10]+g[11] for g in w["generations"])
        if "encode" in mode:
            assert t["commands"] == t["completed"] and t["early"]==0
        if "recover" in mode:
            assert m["archiveBytes"][0]>0
        if guest=="byte" and "byte" in mode:
            assert t["byteRows"] and t["shared"] and t["composed"]==t["byteRows"]
        if "check" in mode:
            assert w["checked"]==n and w["checkedReuse"]==t["reuse"]
            assert w["maxError"]<=int(data["displayFilter"]!="clean")
            if guest in ("mixed","parity"):
                assert t["rawCheck"]==t["motion"]>0
    if "raf" in final and test != "bare":
        probes.append(observations(label,final,events))
    row = dict(run=label, paced=int(data["paced"]), warm=data["warmup"], fields=n,
               ready=data["ready"], first=w["firstMs"], fps=w["fps"], peak=peak,
               longTasks=len(w["long"]), maxGap=w["max"], over33=w["over33"], direct=w["direct"],
               checked=w["checked"], maxError=w["maxError"], full=w["full"], partial=w["partial"],
               unchanged=w["unchanged"], chunks=w["chunks"], bytes=w["bytes"],
               cpuFrameBytes=w["workerFrameBytes"], glBytes=w["uploadBytes"])
    for k in ("gap fieldMs latency replayMs pack prefixPack materialize uploadMs output acquire submit "
              "completion validation wait critical admission pass drawMs motionMs advanceMs staging "
              "depth queued textureBytes storageBytes archiveBytes").split():
        values = w["gap"] if k=="gap" else m.get(k,[None]*3)
        row.update(zip([k+str(q) for q in (50,95,99)],values))
    for k in ["rendered","received","underflow","dropped"]:
        row[k] = w["audioAfter"][k]-w["audioBefore"][k]
    row["avQueueMs"] = 1000*w["audioAfter"]["queued"]/44100
    row["producerBeforeReceipt"] = sum(b[2]<a[7] for a,b in zip(events,events[1:]))
    row["drawBeforeJoin"] = sum(a[2] is not None and b[1] is not None and b[1]<a[2]
                                for a,b in zip(deps,deps[1:]))
    row["journalMax"] = max((p[4] or 0 for p in w["preparation"]),default=0)
    # The cumulative length falls when remember() rotates the base.
    prep = w["preparation"]
    rotations = {i for i in range(1,n) if prep[i][4] and prep[i][4]<prep[i-1][4]}
    phases = w["phases"]
    assert len(phases) == n
    if tree.endswith("/exp"):
        rotations = {i for i,p in enumerate(phases) if p[2] is not None}
        if "pages" in mode:
            assert m["segments"][-1] <= 2
            assert all(0 < p[12] <= 32*1024*1024 and 0 < p[13] <= 4096 for p in phases)
            if guest == "wide" and "color" in mode:
                assert t["composed"] > 0 and t["indexedLatches"] > 0
            if "lean" in mode and t["dirty"]:
                assert m["staging"][-1] == 0
    if test == "audio":
        shortages = final.get("shortages", [])
        assert all(received == rendered and queued == 0 and rate == 44100 and not stretch
                   for _,rate,received,rendered,_,queued,stretch,_ in shortages)
        row["emptyReports"] = len(shortages)
        # Worklet reports arrive asynchronously every 2048 samples.
        # Temporal proximity cannot establish which task caused a gap.
        for kind, indices in [("Rotation", rotations), ("Gap", {
                i for i in range(1,n) if events[i][7]-events[i-1][7]>20})]:
            row["emptyNear"+kind] = sum(any(0<=s[-1]-events[i][2]<=50
                                             for i in indices) for s in shortages)
    row["rotations"] = len(rotations)
    row["peakPool"] = max(p[12] or 0 for p in phases)
    row["peakLinear"] = max(p[14] or 0 for p in phases)
    row["clears"] = sum(p[15] or 0 for p in phases)
    row["opportunityWaits"] = sum(p[1] is not None for p in phases)
    row["readyBeforePCM"] = sum(p[0] is not None and p[0] < pcm[1]-SLACK
                                for p, pcm in zip(phases, w["pcmOrder"]))
    for k in ("waitOpportunity rotationMs resolveMs serializeMs sealMs pageMs metadata rows "
              "compared copied planes pooled journalCount scanMs wasmBytes").split():
        row.update(zip([k+str(q) for q in (50,95,99)],m.get(k,[None]*3)))
    row["overlapAfterRotation"] = sum(i in rotations and a[2] is not None and
        b[1] is not None and b[1]<a[2] for i,(a,b) in enumerate(zip(deps,deps[1:])))
    for kind, match in [("roll",True),("other",False)]:
        dist(row,kind,(e[7]-e[2] for i,e in enumerate(events) if i and (i in rotations)==match))
    for k in ("prepared","private"):
        order = Counter()
        for prep,pcm in zip(w["preparation"],w["pcmOrder"],strict=True):
            seq,page,start,end = pcm
            assert seq==prep[0]
            if k=="prepared":
                start=end=prep[1]
            if start is not None and page is not None:
                order["before" if end<page-SLACK else "after" if start>page+SLACK else "uncertain"]+=1
        for point in ["before","after","uncertain"]:
            row[k+point.title()] = order[point]
    row["payload"] = t["upload"]+t["indices"]+t["indexBytes"]+t["uniform"]+4*t["motion"]*tree.endswith("/candidate")
    row["allCompute"] = t["dispatch"]+(t["motion"] if tree.endswith(("/candidate","/next")) else 0)
    row.update(t)
    for worker in ("playback","video","sound"):
        key="/"+worker+"-worker.js"
        row[worker+"Bytes"] = w["memory"].get(key)
        row[worker+"Busy"] = w["busy"].get(key)
    inputs=final["inputs"]
    for status in ("presented","superseded","missing"):
        row[status] = sum(e["status"]==status for e in inputs)
    for metric in ("applied","sampleMs","delay"):
        dist(row,metric,(e[metric] for e in inputs if metric in e))
    results.append(row)

print(groups, len(results), "windows,", sum(r["fields"] for r in results), "fields")
write("results462.csv", results)
write("presentation462.csv", probes)


if args.complete:
    assert groups == dict(solo=8, isolated=6, cost=12, throughput=18, verify=52, overlap=13, clean=48, paced=48, capacity=20,
                          profile=12, sustain=12, ablate=42, warm=32, inputs=4,
                          timed=4, audio=8, shell=24, prior=24, split=8, slow=8,
                          trace=6, held=6, pcm=6, light=6, delayed=6, pal=6,
                          stream=6, screens=6, bare=6, ui=1, states=1)
    for (test, guest, display), series in pairs.items():
        modes = [series[i] for i in range(len(series))]
        if test not in {"verify","overlap","ui","states"}:
            assert modes == modes[::-1] and len(set(modes))*2 == len(modes)
    assert sum(r["checked"] for r in results) == 1144
    for r in results:
        test = r["run"].split("-")[0]
        assert r["paced"] == int(test not in {"verify","capacity","throughput","shell"})
        if test in ("warm","cost","solo"):
            assert r["warm"] == 340 and r["fields"] == 96
        if test == "shell":
            assert r["fields"] == 48



def check_faults(name, expected):
    directory = HERE if args.archive else OUT
    records = list(map(json.loads, (directory / (name+".jsonl")).read_text().splitlines()))
    checked = Counter()
    references = {}
    for r in records:
        key = r["guest"], r["at"]
        at = r["at"]
        assert r["range"] == [80, 144]
        assert r["callbacks"] == r["credits"] >= 144
        assert r["pending"] == [0, 0] and r["peak"] == 2
        # Match the complete callback sequence, including the gap between
        # injection and the 64-field window. No gaps or duplicate samples.
        first = at-1 if r["mode"] == "off" else r["failures"][0][0]
        assert first in (at-1, at)
        assert [s[0] for s in r["samples"]] == list(range(first, 144))
        for seq, field, digest in r["samples"]:
            assert field == seq+1 and len(digest) == 64 and len(bytes.fromhex(digest)) == 32
        if r["mode"] == "off":
            assert key not in references and not r["failures"] and not r["cost"]
            assert r["wasm"] == manifest["target/409/pkg/saturn_rust_bg.wasm"]
            references[key] = r["samples"]
            continue
        assert r["samples"] == references[key][first-at+1:]
        assert r["wasm"] == manifest["target/445/exp/target/409/pkg/saturn_rust_bg.wasm"]
        assert r["worker"] == (near_worker if name == "near" else manifest[worker_path])
        if name == "view-loss":
            assert r["viewDuringLoss"] == at
            assert [s[0] for s in r["failures"]] == [at, at+1]
        recovered = [s[0] for s in r["failures"]]
        assert recovered in ([at-1, at], [at], [at, at+1])
        assert [s[0] for s in r["cost"]] == recovered
        assert all(0 < s[3] <= 32*1024*1024 for s in r["cost"])
        if name == "near":
            assert r["cost"][0][2] >= 19
        else:
            assert all(bool(s[1]) == (s[0] == 31) for s in r["cost"])
        sw = r["software"]
        assert sw["fields"] == sw["draws"] == 64 and sw["fallback"] == 64*224
        assert all(sw[k] == 0 for k in ("direct", "sampled", "created", "resolved", "gpuRows"))
        fault = next(f for f in ("loss","invalid","context") if r["mode"].endswith(f))
        checked[r["guest"],at,fault] += 1
    assert set(references) == {(guest, at) for guest, at, _ in expected}
    assert checked == Counter(expected)


if args.complete:
    check_faults("recovery", [(guest,at,fault) for guest in ("wide","parity")
                             for at in (30,31,32) for fault in ("loss","invalid","context")])
    check_faults("view-loss", [("parity",30,"loss")])
    check_faults("near", [("parity",35,"invalid")])
    check_faults("held-loss", [("prism",31,"loss")])
    print("Complete matrix, reversed orders, activation and fault records checked")
