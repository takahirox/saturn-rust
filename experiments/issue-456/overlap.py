"""Check the delayed, paced differential windows separately from timing data."""
import gzip
import json
import sys
from pathlib import Path

name = "overlap.jsonl.gz"
if "--archive" in sys.argv:
    with gzip.open(Path(__file__).with_name(name)) as stream:
        rows = list(map(json.loads, stream))
else:
    rows = [json.loads(path.read_bytes())
            for path in sorted(Path("target/445/runs456").glob("overlap-*.json"))]

expected = {(guest, preset) for guest in ("mixed", "parity", "sparse", "prism")
            for preset in ("clean", "s-video", "composite", "rgb")}
for data in rows:
    guest, preset = data["label"].split("-")[1], data["displayFilter"]
    expected.remove((guest, preset))
    assert data["resident"] == "rowsrotdeltaringcheckLag"
    assert data["paced"] and data["AudioWorklet"] and not data["errors"]
    assert data["final"]["display"]["peakPendingFrames"] == 2
    w, = data["windows"]
    t = w["totals"]
    assert w["adapter"][2] is False
    assert w["audioAfter"]["dropped"] == w["audioBefore"]["dropped"]
    assert w["direct"] == w["checked"] == len(w["timeline"]) == 32
    assert w["checkedReuse"] == t["reuse"] and w["maxError"] <= int(preset != "clean")
    assert t["validated"] == t["notified"] == t["completed"] == 32 - t["reuse"]
    overlap = []
    for i, (event, draw) in enumerate(zip(w["timeline"], w["generations"], strict=True)):
        seq, epoch, start, admit, tick, submit, retire, callback, reuse = event
        assert draw[0] == seq and (draw[3] or 0) <= 2
        assert start <= admit + 0.31 and admit <= submit <= retire <= callback + 0.31
        if i:
            prev = w["timeline"][i - 1]
            assert seq == prev[0] + 1 and epoch == prev[1] and tick > prev[4]
            assert retire >= prev[6] and callback >= prev[7]
            # Exclude reuse and require two simultaneous frame() calls.
            if not reuse and not prev[8] and submit < prev[6] and draw[3] == 2:
                overlap.append(seq)
    if guest == "prism":
        assert w["checkedReuse"] == 32
    else:
        assert t["preparing"] and t["composed"] and overlap
    if guest in ("mixed", "parity"):
        assert t["reference"] and t["rawCheck"] == t["motion"] > t["odd"] > 0
        assert {draw[8] for draw in w["generations"]
                if draw[7] and draw[0] in overlap} == {0, 1}
    print(guest, preset, t["preparing"], len(overlap), t["rawCheck"], w["maxError"])
assert not expected
if "--archive" not in sys.argv:
    with gzip.GzipFile(Path("target") / name, "wb", mtime=0) as stream:
        for row in rows:
            stream.write((json.dumps(row, separators=(",", ":")) + "\n").encode())
