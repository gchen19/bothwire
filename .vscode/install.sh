#!/bin/bash
set -e

xcodegen generate
xcodebuild \
  -project MacTerm.xcodeproj \
  -scheme MacTerm \
  -destination 'platform=macOS' \
  build

APP_PATH=$(xcodebuild \
  -project MacTerm.xcodeproj \
  -scheme MacTerm \
  -showBuildSettings 2>/dev/null \
  | grep ' BUILT_PRODUCTS_DIR' \
  | awk '{print $3}')

cp -R "$APP_PATH/MacTerm.app" /Applications/
codesign --force --deep --sign - /Applications/MacTerm.app

echo ""
echo "✅ Installed to /Applications/MacTerm.app"
