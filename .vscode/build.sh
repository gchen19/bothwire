#!/bin/bash
set -e

xcodegen generate
xcodebuild \
  -project Binate.xcodeproj \
  -scheme Binate \
  -destination 'platform=macOS' \
  build
