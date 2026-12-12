#!/bin/bash
set -euo pipefail
key="$RUNNER_TEMP/AuthKey_$ASC_KEY_ID.p8"
trap 'rm -f "$key"' EXIT
archive="$RUNNER_TEMP/Writan.xcarchive"
auth=(-allowProvisioningUpdates -authenticationKeyPath "$key" -authenticationKeyID "$ASC_KEY_ID" -authenticationKeyIssuerID "$APPLE_API_ISSUER")
if [[ "$DESTINATION" == upload && "${EXPORT_EXEMPT:-}" == true ]]; then
  plutil -insert ITSAppUsesNonExemptEncryption -bool NO ios/App/App/Info.plist
fi
# The archive contains only the app target. Xcode handles App Store signing during export.
xcodebuild -quiet -project ios/App/App.xcodeproj -scheme App -configuration Release \
  -destination 'generic/platform=iOS' -archivePath "$archive" MARKETING_VERSION="$VERSION" \
  CURRENT_PROJECT_VERSION="$BUILD" DEVELOPMENT_TEAM="$APPLE_TEAM_ID" CODE_SIGNING_ALLOWED=NO archive
options="$RUNNER_TEMP/ExportOptions.plist"
plutil -create xml1 "$options"
plutil -insert method -string app-store-connect "$options"
plutil -insert teamID -string "$APPLE_TEAM_ID" "$options"
plutil -insert signingStyle -string automatic "$options"
plutil -insert manageAppVersionAndBuildNumber -bool NO "$options"
plutil -insert destination -string "$DESTINATION" "$options"
xcodebuild -exportArchive -archivePath "$archive" -exportPath "$RUNNER_TEMP/export" -exportOptionsPlist "$options" "${auth[@]}"
