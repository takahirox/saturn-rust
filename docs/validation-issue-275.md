# Issue #275 validation

[Issue #275](https://github.com/takahirox/saturn-rust/issues/275) adds the
browser's **My discs** library. OPFS stores the original components in
generated directories, and IndexedDB records their identity, names, lengths,
format and selection. The existing Rust CUE parser reports the file references
it resolved, including an explicit SRW1 companion.

## Browser evidence

| Acceptance area | Automated evidence |
| --- | --- |
| Import and reopen | The production player imports the original Prism Courier ISO, Hardware Lab CHD and multi-file CD R–W CUE. After selecting their saved copies, Play reaches the Prism Courier starting position, Hardware Lab DMA checksum and CD R–W pack word in guest RAM. |
| Original bytes and identity | The test reads real OPFS file handles and compares their hashes and sizes to the original fixtures. IndexedDB holds metadata and selection. The CUE test checks original component names, including the differently cased SRW1 companion, and omits an unrelated file. Reordered reimport reuses the same copy. Equal-length ISO files with the same name and a changed interior byte get distinct entries. |
| Startup, clear and deletion | Instrumentation sees no OPFS calls or disc reads on reload or listing. The player waits for Play and opens only the selected disc's components. With both a saved disc and BIOS restored, Play executes the original BIOS guest with the disc inserted. Clearing persists an empty selection and retains the copies. Deleting the active saved copy removes its OPFS directory and metadata. The original BIOS selection, cartridge and sentinel bytes in both console save devices survive reload. |
| Live BIOS exchange | The existing original reset-vector cover guest inserts a saved ISO while the cover is open, reads its TOC and distinctive sector data after closing, and retains guest counters, clocks and console state. The scenario retains invalid/cancelled replacement, paused eject and multi-file drop checks. |
| Bounds and recovery | A generated 12 MiB ISO verifies that only the existing loader makes a whole-image read. Hash reads and OPFS writes stay within 1 MiB blocks. Simulated unavailable OPFS and quota failure during the second CUE component preserve session playback, show a warning and leave no saved entry. A physically missing saved file blocks boot even with a BIOS selected. Retry and reimport exercise recovery. |
| Interface and privacy | The picker checks keyboard access, Escape and focus return, saved sizes, site quota estimate, active state and long names on 1280- and 320-pixel viewports. Network assertions permit only local runtime GETs with empty request bodies. |

The Play/Debug, BIOS library, console save, CHD, external startup, CD R–W and
large-media suites also cover the existing validation and transport contracts.
The browser runs use the production Wasm build at the project-page prefix and
original redistributable fixtures.

## Checks

```sh
sh scripts/build-web.sh
cargo fmt --check
cargo build --locked
cargo test --locked --all-features
cargo clippy --locked --target wasm32-unknown-unknown -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
node --test scripts/ci-runner.test.mjs scripts/playback-pacing.test.mjs scripts/playback-audio.test.mjs
npm run test:browser -- --group=discLibrary
npm run test:browser -- --group=externalStartup
npm run test:browser -- --group=biosLibrary
npm run test:browser -- --group=consoleSaves
npm run test:browser -- --shard=shared
```

The native suite passed 1,551 tests. The native build, Wasm and native
Clippy, production Wasm build, 26 Node runner and audio/pacing tests, and
original CHD, CD R–W and cover fixture checks passed locally.

Chromium 145.0.7632.6 passed all 32 shared groups and the disc library,
external startup/live cover, BIOS library and console save scenarios on
the final site files. All 46
scenario groups passed their assertions in a broader run whose artifact gate
detected a site edit during validation.

The hosted Browser Pages gate is pending publication of the checkpoint.
