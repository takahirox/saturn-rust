# The Android player: installing and releasing

The native player ([its record](native-player.md#android-trial)) as a
package for Android phones, given out as a file on this repository's
Releases page and not through a store. This page is for the person who
installs it and, further down, for the person who makes a release.

## What it needs

- A phone or tablet with Android 11 or later and a 64-bit ARM processor.
  The package has no library for other processors.
- A Saturn BIOS image of 512 KiB, taken from your own console. None comes
  with the package and none is fetched.
- Disc images from your own discs, as one CHD or one ISO file each. A cue
  sheet with its track files cannot be chosen, because Android's picker
  hands over one file: convert it to a CHD first.

The files stay where they are on the phone. The player asks Android for
leave to read the ones you choose and keeps that leave; it has no permission
for the network or for the rest of the storage.

## Installing

1. On the phone, open the Releases page of this repository and download
   `saturn-<version>.apk` from the newest release.
2. Open the downloaded file. Android asks once whether the program you
   opened it with, the browser or the file manager, may install unknown
   apps: allow it for that program, and go back.
3. Confirm the installation. Google Play Protect may put a question of its
   own before it, because the package does not come from the store.
4. Start "Saturn". Select BIOS, then Insert Disc, then Play.
   [What the screen has](native-player.md#use-1) is in the player's record.

To check the file before installing it, compare its SHA-256 with the one in
the release's notes. The notes also give the SHA-256 of the certificate the
package is signed with, which `apksigner verify --print-certs` prints and
which is the same for every release.

## Updating, and what is kept

A newer release is installed over the older one in the same way. The chosen
files, the settings and the console's memory stay.

- The console's backup memory and clock are in `console.sav`, and a Power
  Memory cartridge's contents in `console.sav.cartridge`, both in the
  package's own directory `Android/data/org.saturnrust.player/files` on the
  phone's shared storage. **Uninstalling the program deletes them.** The
  player has no way yet to copy them out or in. Whether Android's own
  backup of a phone carries them to another was not examined.
- Android installs a package over another only when both are signed with
  the same key and the version has not gone down. A package built from the
  sources with `scripts/build-android.sh` is signed with your own debug key
  and does not go over a release, nor a release over it: one has to be
  uninstalled first, with what that deletes.

## Android's developer verification

Google is introducing a rule under which certified Android devices install
only packages whose developer has registered with Google. As read on
Google's pages on 2026-12-31
([overview](https://developer.android.com/developer-verification),
[questions](https://developer.android.com/developer-verification/guides/faq),
[for users](https://support.google.com/android/answer/17065026)):

- Since 2026-09-30 it is enforced for participating stores in Brazil,
  Indonesia, Singapore and Thailand. A package that a person downloads and
  installs directly, as here, is not covered yet.
- Google says it will be extended to all apps on certified devices
  worldwide in 2027, without a date.
- From then, a package of an unregistered developer is installed only after
  the phone's owner has gone through Android's "advanced flow" once
  (developer mode, a restart, a wait of one day, a confirmation), or with
  `adb install` from a computer, which the rule leaves alone. Updates need
  the same.
- A developer registers in the Android Developer Console with a verified
  identity (a one-time fee of 25 US dollars), or with a free "limited
  distribution" account for hobbyists that reaches up to 50 devices whose
  owners each authorize it, and names the package and the SHA-256 of its
  signing certificate.

This package is not registered. Whether to register it is the repository
owner's decision; until the rule reaches direct installs, nothing changes
for the steps above.

## Making a release

For the repository's owner. Nothing here has been run for a public release
yet; the build and an update between two versions were tried on an emulator
with a throwaway key
([record](native-player.md#the-package-for-other-people)).

### The key

Every release must be signed with the same key: Android refuses an update
signed with another, and people would have to uninstall, losing their
saves. The key is made once, by its owner, and never committed:

```sh
keytool -genkeypair -v -keystore saturn-release.keystore -alias saturn \
  -keyalg RSA -keysize 4096 -validity 10000
```

Make and keep it outside the checkout (the repository ignores
`*.keystore`, `*.jks` and `*.p12` all the same), with a copy of the file
and its passwords somewhere that outlives this computer. Who else can sign
releases is decided by where they are put.

### The version

The version is `version` in `native/Cargo.toml` (and the same entry in
`native/Cargo.lock`). Raise it for every release: Android takes an update
only when the version code, which the build makes of the three numbers
(1.2.3 is 1002003), has not gone down, and the release's tag
`android-v<version>` must be new.

### On this computer

```sh
# The password is typed, not written into the shell's history.
read -rs ANDROID_KEYSTORE_PASSWORD && export ANDROID_KEYSTORE_PASSWORD
ANDROID_KEYSTORE=/path/to/saturn-release.keystore ANDROID_KEY_ALIAS=saturn \
  sh scripts/build-android.sh --release
# native/target/android/saturn-<version>.apk
sh scripts/check-android-release.sh
gh release create android-v<version> native/target/android/saturn-<version>.apk --draft
```

The package is not debuggable and has no measurement activity; the second
script checks that and the rest of what a release must be, and prints the
signer. What the build needs is at the top of its script and in
[the player's record](native-player.md#build). It targets the newest
platform in the SDK unless `ANDROID_PLATFORM` names one: API 36 is the
one that was run.

### On GitHub

The workflow "Android package" (`.github/workflows/android.yml`) builds the
trial package for every change to the player, and a release package with
a key it makes and throws away, so that the release's path has run before
the real key is used. Started by hand on `main` with "release" ticked, it
then checks that no release or tag of that version exists, builds the
signed package against API 36 with build tools 36.0.0, which it names
because the runner's newest are previews, checks it, and attaches it to a
**draft**
release with the file's and the certificate's SHA-256 in its notes. The
NDK and the Rust toolchain are the runner's (NDK 27.3.13750724 when this
was written; the packages run on the emulator were built with 26.1), and
the notes name them. The draft is seen only by people who can write to
the repository; it is public, and its tag is made, when one of them
publishes it.

It needs these secrets, which only the owner can set:

| Secret | What |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | the keystore file, `base64 < saturn-release.keystore` |
| `ANDROID_KEY_ALIAS` | the key's name in it, `saturn` above |
| `ANDROID_KEYSTORE_PASSWORD` | the keystore's password |
| `ANDROID_KEY_PASSWORD` | the key's password, where it is another |

Without them the release job stops at the step that would sign, after the
rest of the workflow has run, and makes no release.

The release job runs in an environment named `android-release`, which
GitHub makes, unprotected, the first time the job runs. As repository
secrets the four can be used by anyone who can push a branch with a
changed workflow. Kept instead as secrets of that environment, with the
environment restricted to the `main` branch or to an approval by the
owner (Settings, Environments), they reach only a run that the restriction
lets through. The key is not in the environment of the step that compiles
the library and its dependencies, only of the one that packages and signs.
