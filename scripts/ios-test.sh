#!/bin/sh
# Builds the iPhone app and runs its unit tests on an available iPhone simulator.
set -eu

cd "$(dirname "$0")/../ios"

DEVICE=$(xcrun simctl list devices available -j | python3 -c '
import json, sys
devices = json.load(sys.stdin)["devices"]
for runtime, entries in sorted(devices.items(), reverse=True):
    if "iOS" not in runtime:
        continue
    for device in entries:
        if device.get("isAvailable") and "iPhone" in device.get("name", ""):
            print(device["udid"])
            raise SystemExit
raise SystemExit("no available iPhone simulator")
')

echo "Using iPhone simulator $DEVICE"
xcodebuild test \
  -project Writan.xcodeproj \
  -scheme Writan \
  -destination "platform=iOS Simulator,id=$DEVICE" \
  -quiet
