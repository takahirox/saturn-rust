#!/bin/sh
# Build the Android package of the native player (native/).
#
#   sh scripts/build-android.sh             the trial: native/target/android/saturn-native.apk
#   sh scripts/build-android.sh --release   for other people: native/target/android/saturn-<version>.apk
#
# The trial is debuggable, has the measurement activity and is signed with
# the debug key Android's tools keep in ~/.android/debug.keystore
# (ANDROID_DEBUG_KEYSTORE for another). A release is neither, and is signed
# with the key that the environment names, which nothing here makes or
# keeps:
#
#   ANDROID_KEYSTORE            the keystore file, kept outside the checkout
#   ANDROID_KEY_ALIAS           the key's name in it
#   ANDROID_KEYSTORE_PASSWORD   the keystore's password
#   ANDROID_KEY_PASSWORD        the key's, where it is another
#
# Android installs a package over an older one only when both are signed
# with the same key and the version code has not gone down. The version is
# native/Cargo.toml's (ANDROID_VERSION_NAME for another), and the code is
# made of its three numbers, 1.2.3 being 1002003 (ANDROID_VERSION_CODE for
# another). Each build empties native/target/android first, the other
# build's package with it.
#
# Needs, and installs nothing of: the Rust target aarch64-linux-android, an
# Android SDK with an NDK, build tools and a platform, a JDK (javac, and java
# for d8 and apksigner), and zip. The SDK is $ANDROID_HOME or $ANDROID_SDK_ROOT, or the place
# Android Studio puts it; the newest NDK, build tools and platform in it are
# used unless ANDROID_NDK_HOME, ANDROID_BUILD_TOOLS or ANDROID_PLATFORM name
# others. The build tools must be 35 or later (zipalign's 16 KiB pages). The
# package targets the platform's API level; only 36 has been run.
#
# The library is the desktop player's crate built as a shared library with
# the same inlining threshold. The activity's Java part (native/android/java)
# is compiled with the JDK's javac and the build tools' d8, and the page of
# its controls (native/android/assets) is packaged with the browser player's
# stylesheet; no Gradle.
set -eu
release=
case "${1:-}" in
  '') ;;
  --release) release=1 ;;
  *) echo "usage: sh scripts/build-android.sh [--release]" >&2; exit 2 ;;
esac
# A key named from where the script is called is found from there.
case "${ANDROID_KEYSTORE:-}" in
  '' | /*) ;;
  *) ANDROID_KEYSTORE="$PWD/$ANDROID_KEYSTORE" ;;
esac
# `cd` goes where it is told, not where CDPATH finds the name.
unset CDPATH
cd "$(dirname "$0")/../native"
grep -q '^name = "saturn-native"$' Cargo.toml 2>/dev/null || {
  echo "$PWD is not the player's crate: run the script from its place in the repository" >&2
  exit 1
}
# A build that stops leaves no package of an earlier one to be taken for its
# own.
rm -rf "$PWD/target/android"
target=aarch64-linux-android
# The oldest Android the library loads on: 11.
api=30

fail() { echo "$*" >&2; exit 1; }
# The last of a directory's entries in version order, release candidates
# after the releases skipped.
newest() { ls "$1" 2>/dev/null | grep -v -- '-rc' | sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1; }

sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
if [ -z "$sdk" ]; then
  for sdk in "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
    [ -d "$sdk" ] && break
  done
fi
[ -d "$sdk" ] || fail "No Android SDK: set ANDROID_HOME"
ndk=${ANDROID_NDK_HOME:-$sdk/ndk/$(newest "$sdk/ndk")}
tools=${ANDROID_BUILD_TOOLS:-$sdk/build-tools/$(newest "$sdk/build-tools")}
platform=${ANDROID_PLATFORM:-$sdk/platforms/$(ls "$sdk/platforms" | sort -t- -k2,2n | tail -n 1)}
if [ -n "$release" ]; then
  keystore=${ANDROID_KEYSTORE:-}
  [ -n "$keystore" ] && [ -n "${ANDROID_KEY_ALIAS:-}" ] && [ -n "${ANDROID_KEYSTORE_PASSWORD:-}" ] ||
    fail "A release needs ANDROID_KEYSTORE, ANDROID_KEY_ALIAS and ANDROID_KEYSTORE_PASSWORD"
  export ANDROID_KEYSTORE_PASSWORD
  ANDROID_KEY_PASSWORD=${ANDROID_KEY_PASSWORD:-$ANDROID_KEYSTORE_PASSWORD}
  export ANDROID_KEY_PASSWORD
else
  keystore=${ANDROID_DEBUG_KEYSTORE:-$HOME/.android/debug.keystore}
fi
version=${ANDROID_VERSION_NAME:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)}
# 1.2.3 is 1002003; a version of another form has no code of its own.
code_of() {
  echo "$1" | awk -F. '/^[0-9]+\.[0-9]+\.[0-9]+$/ && $1 < 1000 && $2 < 1000 && $3 < 1000 {
    print $1 * 1000000 + $2 * 1000 + $3 }'
}
code=${ANDROID_VERSION_CODE:-$(code_of "$version")}
case "$code" in
  '' | *[!0-9]*) fail "No version code for version $version: set ANDROID_VERSION_CODE" ;;
esac
# Not an octal number, and within what Android takes.
code=$(echo "$code" | sed 's/^0*//')
[ -n "$code" ] && [ "${#code}" -le 10 ] && [ "$code" -le 2100000000 ] ||
  fail "The version code must be 1 to 2100000000: version $version"
bin=$(ls -d "$ndk"/toolchains/llvm/prebuilt/*/bin 2>/dev/null | head -n 1)
[ -x "$bin/$target$api-clang" ] || fail "No NDK compiler for $target$api under $ndk"
[ -x "$tools/aapt2" ] && [ -x "$tools/zipalign" ] && [ -x "$tools/apksigner" ] &&
  [ -x "$tools/d8" ] || fail "No aapt2, d8, zipalign and apksigner under $tools"
"$tools/zipalign" 2>&1 | grep -q -- '-P ' ||
  fail "zipalign under $tools cannot align to 16 KiB pages: build tools 35 or later are needed"
[ -f "$platform/android.jar" ] || fail "No android.jar under $platform"
# android-36, android-36.1 and android-35-ext14 are API levels 36, 36 and 35.
level=$(basename "$platform" | sed 's/^android-//; s/[^0-9].*$//')
[ -n "$level" ] || fail "No API level in the name of $platform"
[ -f "$keystore" ] || fail "No signing key at $keystore"
command -v zip > /dev/null || fail "zip is not installed"
if [ -z "${JAVA_HOME:-}" ] && [ -x /usr/libexec/java_home ]; then
  JAVA_HOME=$(/usr/libexec/java_home 2>/dev/null) && export JAVA_HOME || unset JAVA_HOME
fi
javac=${JAVA_HOME:+$JAVA_HOME/bin/}javac
# macOS has a javac that only says there is no JDK.
"$javac" -version > /dev/null 2>&1 || fail "No javac: a JDK is needed"
rustc --print target-libdir --target "$target" > /dev/null 2>&1 &&
  [ -d "$(rustc --print target-libdir --target "$target")" ] ||
  fail "The Rust target $target is not installed (rustup target add $target)"

# CARGO_ENCODED_RUSTFLAGS separates flags with the unit separator, so a
# checkout path with a space in it stays one flag. The library's pages are
# laid out for devices with 16 KiB pages as well.
sep=$(printf '\037')
flags="-C${sep}llvm-args=--inline-threshold=1000${sep}-C${sep}link-arg=-Wl,-z,max-page-size=16384"
# The place is named, so that the library packaged below is the one built
# here whatever the environment or cargo's configuration says.
CARGO_ENCODED_RUSTFLAGS="$flags" \
  CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$bin/$target$api-clang" \
  cargo rustc --locked --release --lib --crate-type cdylib --target "$target" \
  --target-dir "$PWD/target"

out="$PWD/target/android"
rm -rf "$out"
mkdir -p "$out/lib/arm64-v8a"
cp "target/$target/release/libsaturn_native.so" "$out/lib/arm64-v8a/"
"$bin/llvm-strip" --strip-debug "$out/lib/arm64-v8a/libsaturn_native.so"
# The activity. Java 8's language level, which d8 turns into what Android
# runs. d8 starts the `java` on PATH.
mkdir -p "$out/classes"
"$javac" -source 8 -target 8 -Xlint:-options -bootclasspath "$platform/android.jar" \
  -d "$out/classes" android/java/org/saturnrust/player/*.java
find "$out/classes" -name '*.class' -exec env PATH="${JAVA_HOME:+$JAVA_HOME/bin:}$PATH" \
  "$tools/d8" --release --min-api "$api" --lib "$platform/android.jar" --output "$out" {} +
# The page of the player's controls, with the browser player's stylesheet and
# joystick.
mkdir -p "$out/assets"
cp android/assets/player.html android/assets/player.css android/assets/player.js \
  ../web/style.css ../web/joystick.js "$out/assets/"
# The icon: the browser player's picture in the package's own frame.
mkdir -p "$out/res"
cp -R android/res/. "$out/res/"
# 512 pixels are the 108 dp of an icon's layer and more at the densest
# screens: named so, the picture is not made larger when it is loaded.
mkdir -p "$out/res/mipmap-xxxhdpi"
cp ../web/icon-maskable-512.png "$out/res/mipmap-xxxhdpi/icon_art.png"
"$tools/aapt2" compile --dir "$out/res" -o "$out/res.zip"
if [ -n "$release" ]; then
  sed '/<!-- trial -->/,/<!-- \/trial -->/d' android/AndroidManifest.xml > "$out/AndroidManifest.xml"
  mode=
  apk="$out/saturn-$version.apk"
else
  cp android/AndroidManifest.xml "$out/AndroidManifest.xml"
  mode=--debug-mode
  apk="$out/saturn-native.apk"
fi
"$tools/aapt2" link -o "$out/unaligned.apk" --manifest "$out/AndroidManifest.xml" \
  -I "$platform/android.jar" -A "$out/assets" --min-sdk-version "$api" \
  --target-sdk-version "$level" $mode \
  --version-code "$code" --version-name "$version" "$out/res.zip"
if [ -n "$release" ]; then
  # What was linked is asked, not the text it was linked from.
  "$tools/aapt2" dump xmltree --file AndroidManifest.xml "$out/unaligned.apk" > "$out/manifest.txt"
  if grep -q 'android\.app\.NativeActivity' "$out/manifest.txt"; then
    fail "The measurement activity is still in the release's manifest"
  fi
  if grep -q 'android:debuggable' "$out/manifest.txt"; then
    fail "The release is debuggable"
  fi
  grep -q 'PlayerActivity' "$out/manifest.txt" || fail "The release has no player activity"
fi
# Stored, not compressed, and aligned: the system maps the library from the
# package.
(cd "$out" && zip -q -0 -X unaligned.apk lib/arm64-v8a/libsaturn_native.so &&
  zip -q -X unaligned.apk classes.dex)
# The package has its name only when it is signed: a signing that fails
# leaves nothing that could be taken for it.
"$tools/zipalign" -f -P 16 4 "$out/unaligned.apk" "$out/aligned.apk"
if [ -n "$release" ]; then
  # The passwords go by the environment, not on a command line.
  "$tools/apksigner" sign --ks "$keystore" --ks-key-alias "$ANDROID_KEY_ALIAS" \
    --ks-pass env:ANDROID_KEYSTORE_PASSWORD --key-pass env:ANDROID_KEY_PASSWORD \
    --out "$apk" "$out/aligned.apk"
else
  "$tools/apksigner" sign --ks "$keystore" --ks-pass pass:android --key-pass pass:android \
    --ks-key-alias androiddebugkey --out "$apk" "$out/aligned.apk"
fi
rm -rf "$out/unaligned.apk" "$out/aligned.apk" "$apk.idsig" "$out/lib" "$out/classes" \
  "$out/classes.dex" "$out/assets" "$out/res" "$out/res.zip" "$out/AndroidManifest.xml" \
  "$out/manifest.txt"
echo "native/target/android/$(basename "$apk")"
