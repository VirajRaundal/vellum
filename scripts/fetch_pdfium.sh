#!/usr/bin/env bash
set -euo pipefail

BASE_URL="https://github.com/bblanchon/pdfium-binaries/releases/latest/download"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

echo ">>> Fetching Android PDFium libraries..."
mkdir -p android/app/src/main/jniLibs/{arm64-v8a,armeabi-v7a,x86_64}

curl -fL "$BASE_URL/pdfium-android-arm64.tgz" -o "$TMP_DIR/android-arm64.tgz"
tar -xzf "$TMP_DIR/android-arm64.tgz" -C "$TMP_DIR" lib/libpdfium.so
mv "$TMP_DIR/lib/libpdfium.so" android/app/src/main/jniLibs/arm64-v8a/

curl -fL "$BASE_URL/pdfium-android-arm.tgz" -o "$TMP_DIR/android-arm.tgz"
tar -xzf "$TMP_DIR/android-arm.tgz" -C "$TMP_DIR" lib/libpdfium.so
mv "$TMP_DIR/lib/libpdfium.so" android/app/src/main/jniLibs/armeabi-v7a/

curl -fL "$BASE_URL/pdfium-android-x64.tgz" -o "$TMP_DIR/android-x64.tgz"
tar -xzf "$TMP_DIR/android-x64.tgz" -C "$TMP_DIR" lib/libpdfium.so
mv "$TMP_DIR/lib/libpdfium.so" android/app/src/main/jniLibs/x86_64/

# Assemble iOS XCFramework when on macOS with Xcode installed
if [[ "$(uname -s)" == "Darwin" ]] && xcodebuild -version >/dev/null 2>&1; then
  echo ">>> Fetching iOS PDFium XCFramework (device + arm64 simulator)..."
  mkdir -p "$TMP_DIR/ios_device" "$TMP_DIR/ios_sim" ios/Frameworks
  rm -rf ios/Frameworks/pdfium.xcframework

  curl -fL "$BASE_URL/pdfium-ios-device-arm64.tgz" -o "$TMP_DIR/ios-dev.tgz"
  tar -xzf "$TMP_DIR/ios-dev.tgz" -C "$TMP_DIR/ios_device"

  curl -fL "$BASE_URL/pdfium-ios-simulator-arm64.tgz" -o "$TMP_DIR/ios-sim.tgz"
  tar -xzf "$TMP_DIR/ios-sim.tgz" -C "$TMP_DIR/ios_sim"

  xcodebuild -create-xcframework \
    -framework "$TMP_DIR/ios_device/lib/pdfium.framework" \
    -framework "$TMP_DIR/ios_sim/lib/pdfium.framework" \
    -output ios/Frameworks/pdfium.xcframework
fi

# Fetch host desktop PDFium for local cargo tests & vellum-cli
echo ">>> Fetching desktop PDFium binary for host OS..."
mkdir -p rust/target/pdfium
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64)
    curl -fL "$BASE_URL/pdfium-mac-arm64.tgz" | tar -xz -C rust/target/pdfium --strip-components=1 lib/libpdfium.dylib
    ;;
  Darwin-x86_64)
    curl -fL "$BASE_URL/pdfium-mac-x64.tgz" | tar -xz -C rust/target/pdfium --strip-components=1 lib/libpdfium.dylib
    ;;
  Linux-x86_64)
    curl -fL "$BASE_URL/pdfium-linux-x64.tgz" | tar -xz -C rust/target/pdfium --strip-components=1 lib/libpdfium.so
    ;;
esac

echo ">>> PDFium binaries installed."
