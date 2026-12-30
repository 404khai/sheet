#!/usr/bin/env bash
# Package a release on a Mac with Xcode and jq. See docs/macos-notarization.md.
set -euo pipefail
set +x

version="${1:?usage: notarize-macos.sh <version> [target-dir]}"
here="$(cd "$(dirname "$0")/.." && pwd)"
target="${2:-$here/target/release}"
if [[ "$version" == --dev || "${target%/}" == */debug ]]; then
  echo "Build Sheet in the release profile before notarizing." >&2
  exit 1
fi

# Never fall back to ad hoc signing or pass the secret values to the bundler.
for name in APPLE_CERTIFICATE_BASE64 APPLE_CERTIFICATE_PASSWORD APPLE_API_KEY_BASE64 APPLE_API_KEY_ID APPLE_API_ISSUER_ID; do
  if [[ -z "${!name:-}" ]]; then
    echo "Missing $name. Check the macos-signing secrets in docs/macos-notarization.md." >&2
    exit 1
  fi
  export -n "${name?}"
done

private="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/sheet-signing.XXXXXXXX")"
keychain="$private/signing.keychain-db"
cleanup() {
  if [[ -f "$keychain" ]]; then
    security delete-keychain "$keychain" || true
  fi
  rm -rf "$private"
}
trap cleanup EXIT

# Keep the identity in its own keychain. Leave the user's search list and default alone.
password="$(openssl rand -hex 32)"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
printf '%s' "$APPLE_CERTIFICATE_BASE64" | base64 --decode > "$private/identity.p12"
security import "$private/identity.p12" -k "$keychain" -P "$APPLE_CERTIFICATE_PASSWORD" -f pkcs12 -T /usr/bin/codesign
rm "$private/identity.p12"
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
unset password APPLE_CERTIFICATE_BASE64 APPLE_CERTIFICATE_PASSWORD
identity="$(security find-identity -v -p codesigning "$keychain" | awk '/"Developer ID Application: / {print $2}')"
if [[ ! "$identity" =~ ^[[:xdigit:]]{40}$ ]]; then
  echo "Export exactly one valid Developer ID Application certificate with its private key as a .p12." >&2
  exit 1
fi

"$here/scripts/bundle-macos.sh" "$version" "$target" "$keychain" "$identity"
cd "$here/target/bundle"
codesign --keychain "$keychain" --sign "$identity" --timestamp --identifier design.sheet.desktop.dmg Sheet.dmg
codesign --verify --strict Sheet.dmg
security delete-keychain "$keychain"

# Apple issues tickets for the image and the code inside it. Record the ID before
# waiting so a timeout can be investigated without uploading the image again.
printf '%s' "$APPLE_API_KEY_BASE64" | base64 --decode > "$private/key.p8"
unset APPLE_API_KEY_BASE64
auth=(--key "$private/key.p8" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER_ID")
id="$(xcrun notarytool submit Sheet.dmg "${auth[@]}" --output-format json | jq -er '.id | strings | select(length > 0)')"
echo "Apple notarization submission $id"
if ! xcrun notarytool wait "$id" "${auth[@]}" --timeout 90m --output-format json > "$private/result.json" ||
   ! jq -e '.status == "Accepted"' "$private/result.json" >/dev/null; then
  echo "Apple did not confirm acceptance of $id. Check the submission before retrying." >&2
  xcrun notarytool log "$id" "${auth[@]}" | jq '{status, statusSummary, issues}' >&2 || true
  exit 1
fi
echo "Apple accepted $id"
rm "$private/key.p8"

# Direct downloads use the DMG. Both update formats instead ship this copy of Sheet.app.
for item in Sheet.dmg Sheet.app; do
  # A ticket can take a moment to become available after acceptance.
  if ! xcrun stapler staple "$item"; then
    sleep 15
    xcrun stapler staple "$item"
  fi
  xcrun stapler validate "$item"
done
codesign --verify --strict --deep Sheet.app
codesign --verify --strict Sheet.dmg
spctl --assess --type execute --verbose=2 Sheet.app
spctl --assess --type open --context context:primary-signature --verbose=2 Sheet.dmg
if [[ -n "${GITHUB_STEP_SUMMARY:-}" ]]; then
  echo "Apple accepted submission \`$id\`. Both tickets and Gatekeeper checks passed." >> "$GITHUB_STEP_SUMMARY"
fi
