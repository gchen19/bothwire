#!/bin/bash
set -e

xcodegen generate
xcodebuild test \
  -project Binate.xcodeproj \
  -scheme Binate \
  -destination 'platform=macOS'
