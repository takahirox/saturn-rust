#!/bin/sh
# Build the desktop player (native/).
#
#   sh scripts/build-native.sh
#   sh scripts/build-native.sh --train <bios> <disc> [<route> [<fields>]]
#
# The first form builds with the inlining threshold of the browser build.
# The second also uses branch counts from a run on this machine: it builds
# an instrumented player, runs it unpaced and without a window on the given
# local media for <fields> fields (6000 unless given; <route> is a file of
# "<field> <hex button mask>" lines), and builds again with what it counted.
# The counts stay under native/target; they come from private media and
# must not be committed.
set -eu
cd "$(dirname "$0")/../native"
# CARGO_ENCODED_RUSTFLAGS separates flags with the unit separator, so a
# checkout path with a space in it stays one flag.
sep=$(printf '\037')
flags="-C${sep}llvm-args=--inline-threshold=1000"
if [ "${1-}" = --train ]; then
  [ "$#" -ge 3 ] || { echo "usage: $0 --train <bios> <disc> [<route> [<fields>]]" >&2; exit 2; }
  bios=$2 disc=$3 route=${4-} fields=${5-6000}
  merge="$(rustc --print sysroot)/lib/rustlib/$(rustc -vV | sed -n 's/^host: //p')/bin/llvm-profdata"
  [ -x "$merge" ] || { echo "llvm-profdata is not in this toolchain (rustup component add llvm-tools)" >&2; exit 1; }
  counts="$PWD/target/train"
  rm -rf "$counts"
  mkdir -p "$counts"
  CARGO_ENCODED_RUSTFLAGS="$flags${sep}-Cprofile-generate=$counts/raw" \
    CARGO_TARGET_DIR=target/instrumented cargo build --locked --release
  rm -rf "$counts/raw"
  LLVM_PROFILE_FILE="$counts/raw/player.profraw" target/instrumented/release/saturn-native \
    "$bios" "$disc" ${route:+--route "$route"} --fields "$fields" --unpaced --video offscreen > /dev/null
  "$merge" merge -o "$counts/player.profdata" "$counts/raw"
  flags="$flags${sep}-Cprofile-use=$counts/player.profdata"
fi
CARGO_ENCODED_RUSTFLAGS="$flags" cargo build --locked --release
echo "native/target/release/saturn-native"
