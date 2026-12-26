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


def windows():
    name = "windows.jsonl.gz"
    if args.archive:
        with gzip.open(HERE / name, "rt") as stream:
            yield from map(json.loads, stream)
    else:
        with gzip.GzipFile(OUT / name, "wb", mtime=0) as stream:
            for file in sorted((OUT / "445/runs460").glob("*.json")):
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
    assert bool(final["observed"]) == (not label.startswith("light-"))
    assert bool(final.get("trace")) == (not label.startswith("pcm-"))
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
    if test == "warmed":
        assert guest == "sparse" and data["paced"] and data["cpuThrottle"] == 1
        assert w["range"] == [340, 436] and events[0][0] == 340 and len(w["preparation"]) == n
        assert data["displayFilter"] in {"clean", "s-video"}
        if mode != "off":
            assert t["completed"] == n and t["updated"] == 8*n
            if "new" in mode:
                assert t["dispatch"] == n*(1 if "fuse" in mode else 2)
                assert all((p[1] is not None) == ("encode" in mode) for p in w["preparation"])
                assert (t["token"] > 0) == ("defer" in mode)
    pkg = "target/409/pkg" if mode=="off" else tree+"/target/409/pkg"
    hashes = data["hashes"]
    assert hashes["saturn_rust_bg.wasm"] == hashes["pkg/saturn_rust_bg.wasm"] == manifest[pkg+"/saturn_rust_bg.wasm"]
    if mode!="off":
        for asset in ["display.js","worker.js","resident.js","page.js"]:
            file = "deferred.js" if asset=="display.js" and "defer" in mode else asset
            assert hashes[asset] == manifest[tree+"/web/"+file], label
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
    if "raf" in final:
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
    row["rotations"] = len(rotations)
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
write("results460.csv", results)
write("presentation460.csv", probes)


if args.complete:
    assert groups == dict(guardcheck=8, verify=48, overlap=5, clean=44, paced=44, capacity=44, profile=12,
                          sustain=12, individual=78, cached1x=16, warmed=48, inputs=4, timed=4, audio=8,
                          guard=12, shell=24, trace=4, held=4, pcm=4, light=4, delayed=4,
                          ui=1, states=1)
    for (test,guest,display),series in pairs.items():
        modes = [series[i] for i in range(len(series))]
        if test == "warmed":
            base = "rowsrotdelta"
            new = base+"newindexbatcharena"
            combo = new+"byteearlyencodefusenativerecover"
            assert set(modes) == {"off", "rows64", base, base+"labearly",
                                  base+"labearlyindexbatcharenatile", new, new+"earlyencode",
                                  new+"fuse", new+"defer", combo.removesuffix("recover"),
                                  combo+"defer", combo}
        if test not in {"guardcheck","verify","overlap","ui","states"}:
            assert modes == modes[::-1] and len(set(modes))*2 == len(modes)
    assert sum(r["checked"] for r in results)==1016
    for r in results:
        test = r["run"].split("-")[0]
        assert r["paced"] == int(test not in {"guardcheck","verify","capacity","shell"})
        if "defer" in r["run"]:
            assert 0<r["token"]<=r["completed"]
        if test=="shell":
            assert r["fields"]==48
    print("Complete matrix, reversed orders and activation checked")
