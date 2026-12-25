"""Reduce one-field DAGs. All times in ms. Use raw times for intersections."""
from collections import defaultdict, Counter
import csv
from hashlib import sha256
import json
import math
from pathlib import Path
import sys

root = Path("target/411")
rows = []
versions = {}
roms = {p.stem: sha256(p.read_bytes()).hexdigest() for p in
        [root / (name+".bin") for name in ("cpu","av","poll")]}


def quantiles(label, samples):
    ordered = sorted(samples)
    return {label+str(p): ordered[math.ceil(p*len(ordered)/100)-1]
            for p in (50,95,99)}


def summarize(data):
    trace, end, w = data["trace"], data["final"], data["windows"][0]
    count = data["fixedFields"]
    fields = range(data["warmup"]+1, data["warmup"]+1+count)
    tasks = defaultdict(list)
    for owner in ("sound","video"):
        for task in trace[owner]:
            if task[0] in fields:
                tasks[task[5]].append((owner,task))
    costs = Counter(holdMs=0, purePackets=0, frontiers=0)
    widths = Counter()
    latencies, durations, waits = [], [], []
    nodes = defaultdict(list)
    for i,b in enumerate(trace["board"]):
        if b[0] in fields:
            nodes[b[0]].append((i,b))
    for f,start,stop in trace["fields"]:
        if f not in fields:
            continue
        durations.append(stop-start)
        latencies.append(end["drawTime"][f]-start)
        # Within each field keep CPU order, fork to both owner chains
        # and join Sound on hold. Charge the observed residual hold time
        # after the last Sound task. Ignore transport queues elsewhere.
        cpu = sound = video = 0
        work = 0
        overlap = 0
        releases = 0
        for i,b in nodes[f]:
            _,t,u,progress,dispatch,release = b
            service = u-t+dispatch
            cpu += service
            work += service
            costs["cpuMs"] += u-t
            costs["scheduleMs"] += dispatch
            costs["board"] += 1
            releases += release
            costs["yields"] += progress == 1
            costs["holds"] += progress == 2
            ready = set()
            last = u+dispatch
            for owner,(_,a,z,sent,size,_) in tasks[i]:
                ready.add(owner)
                waits.append(max(0,a-sent))
                costs[owner+"Ms"] += z-a
                costs[owner+"Bytes"] += size
                costs[owner] += 1
                work += z-a
                if owner == "sound":
                    if size in (9,18,27):
                        costs["purePackets"] += 1
                        costs["frontiers"] += size//9
                    sound = max(cpu,sound)+z-a
                    last = max(last,z)
                else:
                    video = max(cpu,video)+z-a
                    for j,other in nodes[f]:
                        if j > i:
                            # Subtract 0.2 ms per intersection for timer quantization.
                            overlap += max(0,min(other[2],z)-max(other[1],a)-0.2)
            widths[len(ready)+(progress==1)] += 1
            if progress == 2:
                next_start = trace["board"][i+1][1]
                residual = max(0,next_start-last)
                costs["holdMs"] += max(0,next_start-u-dispatch)
                work += residual
                cpu = max(cpu,sound)+residual
        assert nodes[f][-1][1][3] == 0
        costs["pairs"] += releases
        costs["noPair"] += releases == 0
        costs["spanMs"] += max(cpu,sound,video)
        costs["workMs"] += work
        costs["overlapMs"] += overlap
        costs["overlapFields"] += overlap > 0
    assert len(latencies) == count
    after, before = w["audioAfter"], w["audioBefore"]
    assert min(latencies) >= -0.2
    return dict(label=data["label"], load=data["load"], fps=w["fps"], startup=end["startup"],
                gap50=w["p50"],gap95=w["p95"],gap99=w["p99"],max=w["max"],
                over20=w["over20"],over33=w["over33"],
                underflow=after["underflow"]-before["underflow"],
                dropped=after["dropped"]-before["dropped"],
                rendered=after["rendered"]-before["rendered"],rate=after.get("stretchRate", 1),
                **quantiles("produce",durations), **quantiles("latency",latencies),
                **quantiles("queue",waits), **costs,
                **{"fan"+str(n):widths[n] for n in range(4)},
                parallelism=costs["workMs"]/costs["spanMs"],
                **{name[1:-10]+"Busy":v for name,v in w["busy"].items()},
                **{name[1:-10]+"Memory":v for name,v in end["memory"].items()},
                jitRetired=end["jit"][2], handoffs=end["remote"][0],
                returns=end["remote"][1], replays=end["remote"][2])


for file in sorted(root.glob("*-*[0-3][AB].json")):
    data = json.loads(file.read_text())
    row = summarize(data)
    rows.append({k:round(v,4) if isinstance(v,float) else v for k,v in row.items()})
    key = data["label"][-1]
    info = dict(browser=data["browser"], hashes=data["hashes"], roms=roms)
    assert versions.setdefault(key,info) == info
assert len(rows) == 40
writer = csv.DictWriter(sys.stdout,fieldnames=rows[0].keys(),lineterminator="\n")
writer.writeheader()
writer.writerows(rows)
(root / "versions.json").write_text(json.dumps(versions,indent=2)+"\n")
