#!/bin/bash
set -e

xcodegen generate

xcodebuild test \
  -project MacTerm.xcodeproj \
  -scheme MacTerm \
  -destination 'platform=macOS'

xcodebuild test \
  -project MacTerm.xcodeproj \
  -scheme MacTermCLITests \
  -destination 'platform=macOS'
