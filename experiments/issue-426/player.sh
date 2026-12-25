#!/bin/sh
# With #412's benchmark driver and player.patch applied.
set -eu
results=${OUT:-target/player}
mkdir -p "$results"
for spec do
    guest=${spec%/*}
    mode=${spec#*/}
    case "$mode" in
        clean) set -- --display-filter clean ;;
        crt) set -- --display-filter rgb ;;
        free) set -- --unpaced ;;
        timed) set -- --unpaced --cpu timed ;;
        *) exit 2 ;;
    esac
    for label in ${LABELS:-a1 b1 b2 a2 c1 d1 d2 c2}; do
        out="$results/$guest-$mode-$label.json"
        echo "$out" >&2
        node "${DRIVER:-scripts/benchmark-player.mjs}" --web "target/${label%?}" \
            --bios "target/guests/$guest.bin" --warmup 12 --fields "${FIELDS:-32}" \
            --runs 1 --label "$label" "$@" >"$out"
    done
done
