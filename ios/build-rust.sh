#!/bin/sh
# Builds the Rust decoder (../astrolabel-ios) for the platform Xcode is
# building, as a static library in $DERIVED_FILE_DIR. Run by the project's
# "Build Rust decoder" phase. Needs rustup and the target:
#   rustup target add aarch64-apple-ios        (iPhone)
#   rustup target add aarch64-apple-ios-sim    (simulator)
set -eu
# Xcode does not have ~/.cargo/bin on its PATH.
export PATH="$HOME/.cargo/bin:$PATH"
case "$PLATFORM_NAME" in
iphoneos) target=aarch64-apple-ios ;;
iphonesimulator) target=aarch64-apple-ios-sim ;;
*) echo "error: no Rust target for $PLATFORM_NAME" >&2; exit 1 ;;
esac
# Xcode's SDK settings are the phone's; cargo's build scripts run on the Mac.
unset SDKROOT
export IPHONEOS_DEPLOYMENT_TARGET
cd "$SRCROOT/.."
cargo build --locked --release -p astrolabel-ios --target "$target"
mkdir -p "$DERIVED_FILE_DIR"
cp "${CARGO_TARGET_DIR:-target}/$target/release/libastrolabel_ios.a" "$DERIVED_FILE_DIR/"
