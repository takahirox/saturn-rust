#!/bin/sh
# Run at the repository root with a fresh target/ for the experiment.
set -eu
rev=d4a8996facada3b8ef334ad263c76330f93449cd
exp=experiments/lookahead
for name in baseline B lab; do
    mkdir -p target
    mkdir "target/$name"
    git archive "$rev" | tar -x -C "target/$name"
    cp "$exp/native.rs" "target/$name/examples/lookahead.rs"
done
python3 experiments/sh2-workers/make-guests.py target/guests
python3 "$exp/guests.py" target/guests
python3 "$exp/player.py"
(
    cd target/lab
    python3 "../../$exp/profile.py"
    cargo run --locked --release --example lookahead -- 0 5 \
        ../guests/cpu-single.bin ../guests/cpu-dual.bin ../guests/mixed-dual.bin \
        ../guests/dual-poll.bin ../guests/dual-sh2.bin ../guests/dmac-bus.bin \
        ../guests/handshake.bin > ../profile.txt
)
(
    cd target/baseline
    sh scripts/build-web.sh
    cp -R web ../A
    cargo build --release --locked --example lookahead
    cp target/release/examples/lookahead ../native-A
)
(
    cd target/B
    python3 "../../$exp/install.py"
    cargo fmt
    cargo build --locked --release --example lookahead
    sh scripts/build-web.sh
)
