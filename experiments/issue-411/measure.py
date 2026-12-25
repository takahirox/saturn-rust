"""One fresh player per sample. Never run samples concurrently."""
import json
import os
from pathlib import Path
import subprocess
import sys

out = Path("target/411")
for guest in ["cpu", "av", "poll"]:
    modes = ["capacity", "rgb"]
    if guest == "av":
        modes += ["unity", "timed"]
    if "--throttle" in sys.argv:
        modes = ["slow"] if guest in ("cpu","av") else []
    for mode in modes:
        for i, variant in enumerate("ABBA"):
            label = f"{guest}-{mode}-{i}{variant}"
            args = ["node", str(out / "bench.mjs"), "--web", str(out / variant),
                    "--pkg", "web/pkg", "--bios", str(out / (guest + ".bin")),
                    "--runs", "1", "--warmup", "60", "--fields", "120",
                    "--label", label, "--display-filter", "clean" if mode == "capacity" else "rgb"]
            if mode == "capacity":
                args.append("--unpaced")
            if mode == "slow":
                args += ["--throttle", "2.7"]
            if mode == "timed":
                args += ["--cpu", "timed"]
            load = os.getloadavg()[0]
            print(label, round(load), flush=True)
            data = json.loads(subprocess.check_output(args, env=dict(os.environ, UNITY=str(int(mode == "unity")))))
            data["load"] = load
            window = data["windows"][0]
            assert window["audioAfter"]["rendered"] > window["audioBefore"]["rendered"]
            assert data["final"]["lean"] == (mode != "timed")
            assert not data["final"]["soundTransport"]["disabled"]
            assert len(data["trace"]["sound"]) and len(data["trace"]["video"])
            (out / (label+".json")).write_text(json.dumps(data))
            print(round(window["fps"], 2), flush=True)
