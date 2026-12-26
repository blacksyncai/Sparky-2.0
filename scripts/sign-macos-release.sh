#!/bin/bash
# Runs only on the disposable Mac release runner. Never edit a local keychain.
set -euo pipefail
umask 077
trap 'echo "Mac signing failed on line $LINENO" >&2' ERR
[[ ${GITHUB_ACTIONS:-} = true && ${GITHUB_REF:-} = refs/heads/main && ${GITHUB_REPOSITORY:-} = promptadvisers/hover ]]
: "${MAC_P12_BASE64:?}" "${MAC_P12_PASSWORD:?}" "${APPLE_TEAM_ID:?}" "${ASC_KEY_BASE64:?}" "${ASC_KEY_ID:?}" "${ASC_ISSUER_ID:?}"
[[ $APPLE_TEAM_ID =~ ^[A-Z0-9]{10}$ ]]
# Keep signing secrets out of inherited environments.
export -n MAC_P12_BASE64 MAC_P12_PASSWORD ASC_KEY_BASE64
tmp=$(mktemp -d "$RUNNER_TEMP/hover.XXXXXXXX")
# The build job records the exact archive and its universal executable.
expected=$(awk '$2=="./Sparky-macOS.zip" {print $1}' incoming/release/SHA256SUMS)
[[ $expected =~ ^[a-f0-9]{64}$ ]]
printf '%s  %s\n' "$expected" incoming/release/Sparky-macOS.zip | shasum -a 256 -c -
mkdir "$tmp/unpack"
ditto -x -k incoming/release/Sparky-macOS.zip "$tmp/unpack"
app="$tmp/unpack/Sparky.app"
[[ $(plutil -extract CFBundleIdentifier raw "$app/Contents/Info.plist") = app.reflexdesk.desktop ]]
[[ $(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist") = "$(plutil -extract version raw package.json)" ]]
codesign --verify --strict --deep "$app"
xcrun lipo "$app/Contents/MacOS/reflexdesk" -verify_arch x86_64 arm64
kc="$tmp/release.keychain-db"
cleanup() {
  if [[ -n ${keychains[0]:-} ]]; then
    security list-keychains -d user -s "${keychains[@]}" || true
  fi
  security delete-keychain "$kc" >/dev/null 2>&1 || true
  rm -rf -- "$tmp"
}
trap cleanup EXIT
printf '%s' "$MAC_P12_BASE64" | base64 -D > "$tmp/developer.p12"
printf '%s' "$ASC_KEY_BASE64" | base64 -D > "$tmp/notary.p8"
pass=$(openssl rand -hex 32)
# codesign also looks up the private key through the user search list.
# Read the existing paths as quoted by security, without evaluating them.
keychains=()
while IFS= read -r entry; do
  [[ -n "$entry" ]] && keychains+=("$entry")
done < <(security list-keychains -d user | sed -E 's/^[[:space:]]*"//;s/"[[:space:]]*$//')
security create-keychain -p "$pass" "$kc"
if [[ -n ${keychains[0]:-} ]]; then
  security list-keychains -d user -s "$kc" "${keychains[@]}"
else
  security list-keychains -d user -s "$kc"
fi
security unlock-keychain -p "$pass" "$kc"
security set-keychain-settings -lut 7200 "$kc"
security import "$tmp/developer.p12" -f pkcs12 -k "$kc" -P "$MAC_P12_PASSWORD" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$pass" "$kc" >/dev/null
unset MAC_P12_BASE64 MAC_P12_PASSWORD ASC_KEY_BASE64 pass
identity=$(security find-identity -v -p codesigning "$kc" | awk -v id="($APPLE_TEAM_ID)" '/"Developer ID Application: / && index($0,id) {print $2}')
[[ $identity =~ ^[0-9A-Fa-f]{40}$ ]]
codesign --force --sign "$identity" --keychain "$kc" --timestamp --options runtime --entitlements scripts/release.entitlements "$app"
codesign --verify --strict --deep "$app"
codesign -dv --verbose=4 "$app" 2>&1 | grep -Fx "TeamIdentifier=$APPLE_TEAM_ID"
notarize() {
  xcrun notarytool submit "$1" --key "$tmp/notary.p8" --key-id "$ASC_KEY_ID" --issuer "$ASC_ISSUER_ID" --wait --timeout 45m --no-progress --output-format json > "$tmp/result.json"
  plutil -extract id raw "$tmp/result.json"
  [[ $(plutil -extract status raw "$tmp/result.json") = Accepted ]]
}
staple() {
  # It can take a moment for a new ticket to become available.
  for delay in 0 15 30 60; do
    sleep "$delay"
    if xcrun stapler staple "$1" && xcrun stapler validate "$1"; then return 0; fi
  done
  return 1
}
ditto -c -k --keepParent --norsrc "$app" "$tmp/app.zip"
notarize "$tmp/app.zip"
staple "$app"
spctl --assess --type execute --verbose "$app"
mkdir -p release "$tmp/source"
ditto "$app" "$tmp/source/Sparky.app"
ln -s /Applications "$tmp/source/Applications"
disk=release/Sparky-macOS.dmg
hdiutil create -quiet -volname Hover -srcfolder "$tmp/source" -fs HFS+ -format UDZO "$disk"
codesign --sign "$identity" --keychain "$kc" --timestamp "$disk"
notarize "$disk"
staple "$disk"
codesign --verify --strict "$disk"
hdiutil verify -quiet "$disk"
spctl --assess --type open --context context:primary-signature --verbose "$disk"
(cd release && shasum -a 256 Sparky-macOS.dmg > SHA256SUMS)
