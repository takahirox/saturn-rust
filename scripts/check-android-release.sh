#!/bin/sh
# Check the package that `sh scripts/build-android.sh --release` has built,
# and say what it is.
#
#   sh scripts/check-android-release.sh [<text the signer's name must contain>]
#
# It must be the one saturn-<version>.apk in native/target/android, signed
# and aligned, not debuggable, with the player's activity and without the
# measurement activity, for arm64, targeting API $ANDROID_API where that is
# set. Its version, version code and the SHA-256 of its signing certificate
# are written to android-release.env in the current directory as `apk`,
# `version`, `code` and `signer`. Any check that fails ends the script with
# an error: none is a command whose failure the shell would pass over.
set -eu
fail() { echo "$*" >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
if [ -z "$sdk" ]; then
  for sdk in "$HOME/Library/Android/sdk" "$HOME/Android/Sdk"; do
    [ -d "$sdk" ] && break
  done
fi
[ -d "$sdk" ] || fail "No Android SDK: set ANDROID_HOME"
tools=${ANDROID_BUILD_TOOLS:-$sdk/build-tools/$(ls "$sdk/build-tools" | grep -v -- '-rc' |
  sort -t. -k1,1n -k2,2n -k3,3n | tail -n 1)}
if [ -z "${JAVA_HOME:-}" ] && [ -x /usr/libexec/java_home ]; then
  JAVA_HOME=$(/usr/libexec/java_home 2>/dev/null) && export JAVA_HOME || unset JAVA_HOME
fi
PATH="${JAVA_HOME:+$JAVA_HOME/bin:}$PATH"

count=$(ls "$root"/native/target/android/saturn-*.apk 2>/dev/null | grep -c -v 'saturn-native\.apk$' || :)
[ "$count" = 1 ] || fail "Not one release package in native/target/android: $count"
apk=$(ls "$root"/native/target/android/saturn-*.apk | grep -v 'saturn-native\.apk$')

"$tools/apksigner" verify "$apk" > /dev/null || fail "The package's signature does not verify"
"$tools/zipalign" -c -P 16 4 "$apk" > /dev/null || fail "The package is not aligned to 16 KiB"
badging=$("$tools/aapt2" dump badging "$apk")
manifest=$("$tools/aapt2" dump xmltree --file AndroidManifest.xml "$apk")
certificates=$("$tools/apksigner" verify --print-certs "$apk")
has() { echo "$1" | grep -q -- "$2"; }

has "$badging" "^package: name='org.saturnrust.player'" || fail "Not the player's package"
if has "$badging" "^application-debuggable"; then fail "The package is debuggable"; fi
if has "$manifest" "android:debuggable"; then fail "The package's manifest names debuggable"; fi
if has "$manifest" 'android\.app\.NativeActivity'; then fail "The measurement activity is in the package"; fi
has "$manifest" "PlayerActivity" || fail "The player's activity is not in the package"
has "$badging" "^native-code: 'arm64-v8a'" || fail "The package has no arm64 library"
if has "$badging" "^uses-permission"; then fail "The package asks for a permission"; fi
if [ -n "${ANDROID_API:-}" ]; then
  has "$badging" "^targetSdkVersion:'$ANDROID_API'" || fail "The package does not target API $ANDROID_API"
fi
version=$(echo "$badging" | sed -n "s/^package: .* versionName='\([^']*\)'.*/\1/p")
code=$(echo "$badging" | sed -n "s/^package: .* versionCode='\([^']*\)'.*/\1/p")
signer=$(echo "$certificates" | sed -n 's/^Signer #1 certificate SHA-256 digest: //p')
name=$(echo "$certificates" | sed -n 's/^Signer #1 certificate DN: //p')
[ -n "$version" ] || fail "The package has no version name"
[ -n "$code" ] || fail "The package has no version code"
[ -n "$signer" ] || fail "The package has no signer"
[ "$(basename "$apk")" = "saturn-$version.apk" ] || fail "The package's name is not its version's"
if has "$name" "CN=Android Debug"; then fail "The package is signed with a debug key"; fi
if [ -n "${1:-}" ]; then
  has "$name" "$1" || fail "The signer is $name, not $1"
fi
{
  echo "apk='$apk'"
  echo "version='$version'"
  echo "code='$code'"
  echo "signer='$signer'"
} > android-release.env
echo "$(basename "$apk"): version $version, code $code, signer $name ($signer)"
