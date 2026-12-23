# Issue #378 · Startup clock validation

## Local observations

- The original cartridge reset-vector guest read an initialized clock
  through INTBACK without issuing SETTIME. The native test preserved
  the European area code, four SMPC memory bytes, internal backup RAM and
  Power Memory. Invalid input produced no replacement image.
- In Chromium with the Worker clock fixed at 2024-02-28 15:00:00.500 UTC
  and the browser set to Asia/Tokyo, the first BIOS-only INTBACK reported
  Thursday, February 29 at midnight. The test also checked a BIOS with a
  disc, year rollover on Reset, a guest-set clock on upgrade, and a
  half-second phase of 13,437,050 reference clocks after **Sync now**.
- After an extra field committed only RTC progress, reopening restored the
  previous complete checkpoint's exact battery bytes. **Sync now** replaced
  the paused checkpoint and preserved running intent when invoked during
  playback. A timing mismatch left the clock alone until Play. Manual Load
  and offline resume both restored the captured HLE clock. Stale and
  storage-denied synchronization attempts left the current clock intact.

## Checks

Fixture verification, Rust formatting and build, 1,723 all-features tests,
native and Wasm Clippy with warnings denied, the optimized web build and
37 Node tests passed. Chromium Headless Shell 145.0.7632.6 passed all
79 browser groups and the aggregate check in `npm run test:browser`.
The surrounding shell failed afterward when collecting the exit code in
a read-only zsh variable. A separate check of the final log confirmed
all registered group names and the passing suite result. See the [save-state checks](save-states.md#reproducing-the-checks)
for focused reproduction.

The additional default-feature `cargo test --locked` run stopped at
`tests/smpc_transactions.rs` in
`idle_commands_execute_without_fabricating_sf_in_original_firmware`.
The pending command failed the `remaining < 807` assertion. The same test
failed on a clean archive of upstream `9ea0d70` and passed in the CI
all-features configuration. The RTC change leaves command timing alone.

## After merge

Pages verification is pending. Confirm the deployed revision and repeat the
preference, cold boot, automatic resume and offline checks on the published
player with authorized media. Local tests used original guests. Retail BIOS
behavior, physical devices and installed PWAs were not tested.
