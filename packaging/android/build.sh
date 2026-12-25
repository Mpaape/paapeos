#!/usr/bin/env bash
# Builds the Android client of a release as one unsigned package per
# architecture:
#   paapeos-android-VERSION-arm64-v8a-unsigned.apk
#   paapeos-android-VERSION-x86_64-unsigned.apk
# sign.sh makes of them what a telephone installs. Needs Linux on x86-64,
# rustup, a JDK 17 and Android's command-line tools (ANDROID_HOME); the pinned
# parts of the SDK and Gradle are downloaded. With an ABI, only that package,
# to try it: sign.sh takes both.
#
# usage: build.sh VERSION OUT [ABI]
set -euo pipefail
[ $# = 2 ] || [ $# = 3 ] || { sed -n '11s/^# //p' "$0" >&2; exit 2; }
version=$1 only=${3:-}
mkdir -p "$2"
out=$(realpath "$2")
cd "$(dirname "$0")/../.."
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# The same parts as the job "client for Android" of ci.yml.
ndk_version=28.2.13676358
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}
sdkmanager=$(find "$sdk/cmdline-tools" -type f -name sdkmanager -print -quit)
[ -n "$sdkmanager" ] || { echo "no sdkmanager under $sdk/cmdline-tools" >&2; exit 1; }
export ANDROID_HOME=$sdk
"$sdkmanager" --sdk_root="$sdk" --install 'platforms;android-36' 'build-tools;36.0.0' "ndk;$ndk_version"
curl --fail --location --retry 3 \
  https://downloads.gradle.org/distributions/gradle-8.13-bin.zip -o "$work/gradle.zip"
echo "20f1b1176237254a6fc204d8434196fa11a4cfb387567519c61556e8710aed78  $work/gradle.zip" |
  sha256sum --check
unzip -q "$work/gradle.zip" -d "$work"

bin=$sdk/ndk/$ndk_version/toolchains/llvm/prebuilt/linux-x86_64/bin
staging=$work/inputs
mkdir -p "$staging/wry"
export WRY_ANDROID_PACKAGE=org.paapeos.android
export WRY_ANDROID_LIBRARY=paapeos_android
export WRY_ANDROID_KOTLIN_FILES_OUT_DIR=$staging/wry
# What the client says it is (own_version in crates/paapeos-android): released
# alone, it is ahead of Cargo.toml.
export PAAPEOS_ANDROID_VERSION=$version
built=()
for pair in aarch64:arm64-v8a x86_64:x86_64; do
  target=${pair%%:*}-linux-android abi=${pair##*:}
  [ "${only:-$abi}" = "$abi" ] || continue
  built+=("$abi")
  name=${target//-/_}
  rustup target add "$target"
  export "CC_$name=$bin/${target}28-clang" "AR_$name=$bin/llvm-ar"
  export "CARGO_TARGET_${name^^}_LINKER=$bin/${target}28-clang"
  cargo build --release --locked --target "$target" -p paapeos-android
  install -D "${CARGO_TARGET_DIR:-target}/$target/release/libpaapeos_android.so" \
    "$staging/jniLibs/$abi/libpaapeos_android.so"
done

[ ${#built[@]} -gt 0 ] || { echo "no package for $only" >&2; exit 2; }

export JAVA_HOME=${JAVA_HOME_17_X64:-${JAVA_HOME:?a JDK 17}}
export PATH=$JAVA_HOME/bin:$PATH
"$work/gradle-8.13/bin/gradle" -p packaging/android --no-daemon --console=plain \
  -PpaapeosAndroidInputs="$staging" -PpaapeosVersion="$version" ${only:+-PpaapeosAbi="$only"} \
  verifyVersionCodes assembleRelease
for abi in "${built[@]}"; do
  cp "packaging/android/build/outputs/apk/release/paapeos-android-$abi-release-unsigned.apk" \
    "$out/paapeos-android-$version-$abi-unsigned.apk"
done
