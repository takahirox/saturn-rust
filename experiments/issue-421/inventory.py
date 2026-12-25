"""Hash generated guests and the served pre-instrumentation packages."""
import hashlib
import json
import sys
from pathlib import Path

base, frozen, candidate, guests, results = map(Path, sys.argv[1:])
inventory = {}
boundaries = {"dma": 12, "irq": 18}
trials = {}
for label, root in zip("AFB", (base, frozen, candidate)):
    path = next(results.glob(f"*-{label}1.json"))
    sample = json.loads(path.read_text())
    hashes = sample["hashes"]
    for file in (root / "pkg").glob("saturn_rust*"):
        assert hashes[file.name] == hashlib.sha256(file.read_bytes()).hexdigest()
    for path in results.glob(f"*-{label}?.json"):
        trial = json.loads(path.read_text())
        assert trial["hashes"] == hashes
        assert trial["browser"] == sample["browser"]
        assert trial["AudioWorklet"] and trial["cpuThrottle"] == 1
        window, = trial["windows"]
        assert window["audioAfter"]["rendered"] > window["audioBefore"]["rendered"]
        assert window["draws"] == window["fields"] == trial["fixedFields"]
        guest, mode, arm = path.stem.rsplit("-", 2)
        if guest in boundaries:
            trials.setdefault((guest, mode), set()).add(arm)
        if guest in boundaries and label != "A":
            before, after = (trial[key]["counters"] for key in ("before", "after"))
            # Require useful work, replay and the intended hazard inside the window.
            for i in (3, 4, 22, boundaries[guest]):
                assert after[i] > before[i], (path.name, i)
            assert after[16] == before[16] and not trial["after"]["errors"]
        if path.name.startswith("mixed-dual"):
            sound = trial["final"]["soundTransport"]
            # The legacy job counter excludes remote Sound ownership.
            assert not sound["disabled"] and trial["jit"][13] > trial["initial"][13]
            assert window["busy"]["/sound-worker.js"] > 0
            assert window["busy"]["/video-worker.js"] > 0
    inventory[label] = hashes
for workload, arms in trials.items():
    assert arms == {"A1", "F1", "B1", "B2", "F2", "A2"}, workload
inventory["guests"] = {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                       for p in guests.glob("*.bin")}
print(json.dumps(inventory, indent=2, sort_keys=True))
