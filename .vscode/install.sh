#!/bin/bash
set -e

xcodegen generate
xcodebuild \
  -project Binate.xcodeproj \
  -scheme Binate \
  -destination 'platform=macOS' \
  build

APP_PATH=$(xcodebuild \
  -project Binate.xcodeproj \
  -scheme Binate \
  -showBuildSettings 2>/dev/null \
  | grep ' BUILT_PRODUCTS_DIR' \
  | awk '{print $3}')

cp -R "$APP_PATH/Binate.app" /Applications/
codesign --force --deep --sign - /Applications/Binate.app

echo ""
echo "✅ Installed to /Applications/Binate.app"
