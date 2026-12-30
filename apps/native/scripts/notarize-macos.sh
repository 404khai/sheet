#!/usr/bin/env bash
# Package a release on a Mac with Xcode and jq.
set -euo pipefail
set +x

version="${1:?usage: notarize-macos.sh <version> [target-dir] | --check-credentials}"
here="$(cd "$(dirname "$0")/.." && pwd)"
target="${2:-$here/target/release}"
if [[ "$version" == --dev || "${target%/}" == */debug ]]; then
  echo "Build Sheet in the release profile before notarizing." >&2
  exit 1
fi

# Never fall back to ad hoc signing or pass the secret values to the bundler.
for name in APPLE_CERTIFICATE_BASE64 APPLE_CERTIFICATE_PASSWORD APPLE_API_KEY_BASE64 APPLE_API_KEY_ID APPLE_API_ISSUER_ID; do
  if [[ -z "${!name:-}" ]]; then
    echo "Missing $name. Check the macos-signing environment secrets." >&2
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

check_notary_access() {
  printf '%s' "$APPLE_API_KEY_BASE64" | base64 --decode > "$private/key.p8" || return 1
  xcrun notarytool history --key "$private/key.p8" --key-id "$APPLE_API_KEY_ID" \
    --issuer "$APPLE_API_ISSUER_ID" --output-format json >/dev/null
}

# Check the API independently so both credential problems show up in one run.
if [[ "$version" == --check-credentials ]]; then
  api_status=0
  if check_notary_access; then
    echo "Apple accepted the notary credentials."
  else
    echo "Check the App Store Connect team key, key ID and issuer ID." >&2
    api_status=1
  fi
  rm -f "$private/key.p8"
fi

# codesign needs the temporary keychain in the user's search list even with
# --keychain. Keep existing entries in order. delete-keychain removes ours.
security list-keychains -d user > "$private/search-list"
search=("$keychain")
while IFS= read -r entry; do
  search+=("$entry")
done < <(sed -n 's/^[[:space:]]*"\(.*\)"[[:space:]]*$/\1/p' "$private/search-list")

password="$(openssl rand -hex 32)"
security create-keychain -p "$password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$password" "$keychain"
security list-keychains -d user -s "${search[@]}"
printf '%s' "$APPLE_CERTIFICATE_BASE64" | base64 --decode > "$private/identity.p12"
if ! security import "$private/identity.p12" -k "$keychain" -P "$APPLE_CERTIFICATE_PASSWORD" -f pkcs12 -T /usr/bin/codesign; then
  echo "Check the .p12 in APPLE_CERTIFICATE_BASE64 and its export password." >&2
  exit 1
fi
rm "$private/identity.p12"
unset APPLE_CERTIFICATE_BASE64 APPLE_CERTIFICATE_PASSWORD

# Distinguish an incomplete export from a broken trust chain. Never print
# certificates, subject names, fingerprints or the contents of the keychain.
if ! security find-certificate -c 'Developer ID Application:' "$keychain" >/dev/null 2>&1; then
  if ! security find-certificate "$keychain" >/dev/null 2>&1; then
    echo "The .p12 contains no certificate. Export the Developer ID Application parent entry and its private key together." >&2
  else
    for kind in 'Apple Development' 'Apple Distribution' 'Developer ID Installer' 'Mac Developer' '3rd Party Mac Developer Application'; do
      if security find-certificate -c "$kind:" "$keychain" >/dev/null 2>&1; then
        echo "Certificate type found: $kind." >&2
      fi
    done
    echo "The .p12 contains a certificate of the wrong type. Export Developer ID Application from My Certificates." >&2
  fi
  exit 1
fi

developer_id() {
  security find-identity -v -p codesigning "$keychain" | awk '/"Developer ID Application:/ { print $2 }'
}

identity="$(developer_id)"
if [[ -z "$identity" ]]; then
  if ! security find-identity -p codesigning "$keychain" | grep -F '"Developer ID Application:' >/dev/null; then
    echo "The Developer ID Application certificate has no matching private key. Export both from the Mac that created the request." >&2
    exit 1
  fi
  # A fresh runner may lack Apple's Developer ID intermediate. Import it
  # into this keychain only. macOS still verifies the chain to an Apple root.
  echo "Checking the identity with Apple's Developer ID G2 intermediate."
  curl -fsS --retry 3 https://www.apple.com/certificateauthority/DeveloperIDG2CA.cer -o "$private/DeveloperIDG2CA.cer"
  (cd "$private" && echo 'f16cd3c54c7f83cea4bf1a3e6a0819c8aaa8e4a1528fd144715f350643d2df3a  DeveloperIDG2CA.cer' | shasum -a 256 -c -)
  security add-certificates -k "$keychain" "$private/DeveloperIDG2CA.cer"
  identity="$(developer_id)"
fi
if [[ -z "$identity" ]]; then
  echo "The Developer ID identity is present but invalid. Check its expiration, revocation and trust chain." >&2
  exit 1
elif [[ "$identity" == *$'\n'* ]]; then
  echo "The .p12 contains multiple Developer ID Application identities. Export just one." >&2
  exit 1
elif [[ ${#identity} != 40 || "$identity" == *[![:xdigit:]]* ]]; then
  echo "Could not read the Developer ID fingerprint from security find-identity." >&2
  exit 1
fi
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain" >/dev/null
unset password

if [[ "$version" == --check-credentials ]]; then
  # Test noninteractive key access locally. Never upload this throwaway binary.
  printf 'int main(void) { return 0; }\n' | xcrun clang -x c - -o "$private/probe"
  codesign --force --keychain "$keychain" --sign "$identity" --timestamp=none --options runtime "$private/probe"
  codesign --verify --strict "$private/probe"
  echo "Developer ID Application signing works."
  exit "$api_status"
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
