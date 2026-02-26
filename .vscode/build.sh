#!/bin/bash
set -e

xcodegen generate
xcodebuild \
  -project MacTerm.xcodeproj \
  -scheme MacTerm \
  -destination 'platform=macOS' \
  build
