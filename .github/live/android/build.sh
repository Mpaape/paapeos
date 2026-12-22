#!/usr/bin/env bash
# The Android client linted and built into its debug APK, as the job "client
# for Android" of ci.yml builds it, for a computer without the NDK.
# test: none
# cache: android-android
. "$(dirname "$0")/../_lib/common.sh"

targets=(aarch64-linux-android x86_64-linux-android)
rustup target add "${targets[@]}"

sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/usr/local/lib/android/sdk}}
sdkmanager=$(find "$sdk/cmdline-tools" -type f -name sdkmanager -print -quit)
[ -n "$sdkmanager" ] || live_die "no sdkmanager under $sdk/cmdline-tools"
export ANDROID_HOME=$sdk
"$sdkmanager" --sdk_root="$sdk" --install 'platforms;android-36' 'build-tools;36.0.0' 'ndk;28.2.13676358'
curl --fail --location --retry 3 \
  https://downloads.gradle.org/distributions/gradle-8.13-bin.zip -o "$LIVE_DIR/gradle.zip"
echo "20f1b1176237254a6fc204d8434196fa11a4cfb387567519c61556e8710aed78  $LIVE_DIR/gradle.zip" |
  sha256sum --check
unzip -q "$LIVE_DIR/gradle.zip" -d "$LIVE_DIR"

bin=$sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin
staging=$LIVE_DIR/paapeos-android
mkdir -p "$staging/wry" "$staging/jniLibs/arm64-v8a" "$staging/jniLibs/x86_64"
export WRY_ANDROID_PACKAGE=org.paapeos.android
export WRY_ANDROID_LIBRARY=paapeos_android
export WRY_ANDROID_KOTLIN_FILES_OUT_DIR=$staging/wry
export CC_aarch64_linux_android=$bin/aarch64-linux-android28-clang
export CC_x86_64_linux_android=$bin/x86_64-linux-android28-clang
export AR_aarch64_linux_android=$bin/llvm-ar
export AR_x86_64_linux_android=$bin/llvm-ar
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER=$CC_aarch64_linux_android
export CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER=$CC_x86_64_linux_android
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_INCREMENTAL=0
for target in "${targets[@]}"; do
  cargo build --locked --target "$target" -p paapeos-android
done
# The half no other system compiles is linted here, once.
cargo clippy --locked --target aarch64-linux-android -p paapeos-android -- -D warnings
output=${CARGO_TARGET_DIR:-target}
cp "$output/aarch64-linux-android/debug/libpaapeos_android.so" "$staging/jniLibs/arm64-v8a/"
cp "$output/x86_64-linux-android/debug/libpaapeos_android.so" "$staging/jniLibs/x86_64/"

export JAVA_HOME=${JAVA_HOME_17_X64:-$JAVA_HOME}
export PATH=$JAVA_HOME/bin:$PATH
"$LIVE_DIR/gradle-8.13/bin/gradle" -p packaging/android --no-daemon --console=plain \
  -PpaapeosAndroidInputs="$staging" verifyDebugApk
apk=packaging/android/build/outputs/apk/debug/paapeos-android-debug.apk
tools=$sdk/build-tools/36.0.0
"$tools/apksigner" verify --verbose "$apk"
"$tools/zipalign" -c -P 16 4 "$apk"
mkdir -p live-artifacts
cp "$apk" live-artifacts/
