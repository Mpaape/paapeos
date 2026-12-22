#!/usr/bin/env bash
# The machine agent compiled and linted for Android, before a pull request,
# for code no other system compiles. Nothing is run: that needs a telephone.
# test: none
# cache: android-android
set -euo pipefail

# The NDK and the oldest Android of ci.yml's client job and release.yml.
ndk_version=28.2.13676358 api=24
sdk="${ANDROID_HOME:-/usr/local/lib/android/sdk}"
if [ ! -d "$sdk/ndk/$ndk_version" ]; then
  "$(find "$sdk/cmdline-tools" -type f -name sdkmanager -print -quit)" --sdk_root="$sdk" --install "ndk;$ndk_version"
fi
bin="$sdk/ndk/$ndk_version/toolchains/llvm/prebuilt/linux-x86_64/bin"

for target in aarch64-linux-android x86_64-linux-android; do
  rustup target add "$target"
  name=${target//-/_}
  export "CC_$name=$bin/$target$api-clang" "AR_$name=$bin/llvm-ar"
  export "CARGO_TARGET_${name^^}_LINKER=$bin/$target$api-clang"
  # The tests too: they compile there, and a telephone could run them.
  cargo clippy --locked --target "$target" -p paapeos-agent --all-targets -- -D warnings
  cargo build --locked --target "$target" -p paapeos-agent
  # Only the system's own libraries, which every Android has.
  needs=$("$bin/llvm-readelf" -d "target/$target/debug/paapeos-agent" | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p')
  echo "$target needs:" $needs
  if grep -vxE 'lib(c|m|dl|log)\.so' <<< "$needs"; then echo "::error::not a library of every Android"; exit 1; fi
done
