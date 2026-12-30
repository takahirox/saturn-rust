#!/bin/sh
# Build the Android trial of the native player (native/) as a debug APK.
#
#   sh scripts/build-android.sh
#
# Needs, and installs nothing of: the Rust target aarch64-linux-android, an
# Android SDK with an NDK, build tools and a platform, a JDK (javac, and java
# for d8 and apksigner), and zip. The SDK is $ANDROID_HOME or $ANDROID_SDK_ROOT, or the place
# Android Studio puts it; the newest NDK, build tools and platform in it are
# used unless ANDROID_NDK_HOME, ANDROID_BUILD_TOOLS or ANDROID_PLATFORM name
# others. The build tools must be 35 or later (zipalign's 16 KiB pages). The
# APK is signed with the debug key Android's tools keep in
# ~/.android/debug.keystore (ANDROID_DEBUG_KEYSTORE for another). It targets
# the platform's API level; only 36 has been run.
#
# The library is the desktop player's crate built as a shared library with
# the same inlining threshold. The activity's Java part (native/android/java)
# is compiled with the JDK's javac and the build tools' d8, and the page of
# its controls (native/android/assets) is packaged with the browser player's
# stylesheet; no Gradle.
set -eu
cd "$(dirname "$0")/../native"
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
keystore=${ANDROID_DEBUG_KEYSTORE:-$HOME/.android/debug.keystore}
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
[ -f "$keystore" ] || fail "No debug key at $keystore"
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
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
"$tools/aapt2" link -o "$out/unaligned.apk" --manifest android/AndroidManifest.xml \
  -I "$platform/android.jar" -A "$out/assets" --min-sdk-version "$api" \
  --target-sdk-version "$level" \
  --version-code 1 --version-name "$version" "$out/res.zip"
# Stored, not compressed, and aligned: the system maps the library from the
# package.
(cd "$out" && zip -q -0 -X unaligned.apk lib/arm64-v8a/libsaturn_native.so &&
  zip -q -X unaligned.apk classes.dex)
"$tools/zipalign" -f -P 16 4 "$out/unaligned.apk" "$out/saturn-native.apk"
"$tools/apksigner" sign --ks "$keystore" --ks-pass pass:android --key-pass pass:android \
  --ks-key-alias androiddebugkey "$out/saturn-native.apk"
rm -rf "$out/unaligned.apk" "$out/saturn-native.apk.idsig" "$out/classes" "$out/classes.dex" \
  "$out/assets" "$out/res" "$out/res.zip"
echo "native/target/android/saturn-native.apk"
