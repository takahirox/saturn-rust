#!/bin/sh
set -eu
export BROWSER_CHANNEL="${BROWSER_CHANNEL:-chrome}"
mkdir -p target/results
for guest in local shared dma mixed lean pcm; do
  for trial in A1 B1 B2 A2; do
    case "$trial" in A*) pkg=target/main/web/pkg ;; *) pkg=web/pkg ;; esac
    set -- --pkg "$pkg" --fields 60 --warmup 16 --runs 1 --label "$guest-$trial"
    unset PCM_1X
    case "$guest" in
      lean) set -- "$@" --bios target/guests/shared.bin ;;
      pcm) export PCM_1X=1; set -- "$@" --bios target/guests/mixed.bin --cpu timed --display-filter rgb ;;
      mixed) set -- "$@" --bios target/guests/mixed.bin --cpu timed --display-filter rgb ;;
      *) set -- "$@" --bios "target/guests/$guest.bin" --cpu timed ;;
    esac
    node scripts/benchmark-player.mjs "$@" >"target/results/$guest-$trial.json"
  done
done
