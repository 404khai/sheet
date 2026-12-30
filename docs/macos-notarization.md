# Signing and notarizing Sheet for macOS

The [Release workflow](../.github/workflows/release.yml) distributes Sheet outside the Mac App Store. **Set up the five secrets below before pushing a new release tag.** Both Mac builds must pass notarization for a release to publish. The existing updater signing key stays separate.

## 1. Export a Developer ID Application identity

Use the Mac where you want to keep the signing key. If you already have a valid **Developer ID Application** identity with its private key in Keychain Access, skip to step 3.

1. Open **Keychain Access → Certificate Assistant → Request a Certificate From a Certificate Authority**. Enter your email address and a common name, leave the CA email blank and choose **Saved to disk**. Keep the private key on this Mac. [Apple’s certificate request instructions](https://developer.apple.com/help/account/certificates/create-a-certificate-signing-request/) cover this step.
2. As the Account Holder, open [Certificates, Identifiers & Profiles](https://developer.apple.com/account/resources/certificates/list), click **+**, choose **Developer ID Application** and upload the request. Download the `.cer` and double-click it on the same Mac. See [Apple’s Developer ID guide](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/).
3. In Keychain Access, select **login → My Certificates**. Expand the Developer ID Application entry to confirm its private key appears underneath. Select the identity and use **File → Export Items** to save a password-protected `.p12` containing that certificate and key. Keep the export password. A `.cer` alone cannot sign Sheet.

## 2. Create an App Store Connect team key

In [App Store Connect](https://appstoreconnect.apple.com/access/integrations/api), open **Users and Access → Integrations → App Store Connect API** for the same team. If you see **Request Access**, the Account Holder needs to request it first.

Under **Team Keys**, generate a key named `Sheet notarization` with the **Developer** role. Record the **Issuer ID** from the page and the **Key ID** next to the new key. Download the `AuthKey_….p8` file and keep it safe. Apple offers one download. This workflow uses a team key with an issuer ID. See [Apple’s API key guide](https://developer.apple.com/documentation/appstoreconnectapi/creating-api-keys-for-app-store-connect-api).

## 3. Save five GitHub environment secrets

Go to [Sheet → Settings → Environments → macos-signing](https://github.com/DeepanshuMishraa/sheet/settings/environments/32670943687/edit) and use **Environment secrets → Add environment secret**. Keep the environment restricted to the `main` branch and release tags. Only trusted maintainers should be able to push to these refs. For more control, [add a required reviewer](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments).

| Secret | Value |
| --- | --- |
| `APPLE_CERTIFICATE_BASE64` | Base64 of the exported Developer ID Application `.p12` |
| `APPLE_CERTIFICATE_PASSWORD` | Password you chose when exporting the `.p12` |
| `APPLE_API_KEY_BASE64` | Base64 of the downloaded team key `.p8` |
| `APPLE_API_KEY_ID` | Key ID from the team key row |
| `APPLE_API_ISSUER_ID` | Issuer ID from the Team Keys page, a UUID distinct from your Apple Team ID |

For the two file values, run `base64 -i /path/to/file | pbcopy` on your Mac and paste into the corresponding secret. Base64 is reversible. Keep files and their encoded values out of chat, Git, screenshots and logs.

Alternatively, run these commands on your Mac with [GitHub CLI](https://cli.github.com/) signed in. Replace the two paths. The last three commands prompt for the values without putting them in shell history.

```sh
repo=DeepanshuMishraa/sheet
base64 -i "$HOME/Downloads/Sheet.p12" | gh secret set APPLE_CERTIFICATE_BASE64 --repo "$repo" --env macos-signing
base64 -i "$HOME/Downloads/AuthKey_EXAMPLE.p8" | gh secret set APPLE_API_KEY_BASE64 --repo "$repo" --env macos-signing
gh secret set APPLE_CERTIFICATE_PASSWORD --repo "$repo" --env macos-signing
gh secret set APPLE_API_KEY_ID --repo "$repo" --env macos-signing
gh secret set APPLE_API_ISSUER_ID --repo "$repo" --env macos-signing
```

## 4. Test before releasing

In [Actions → Release](https://github.com/DeepanshuMishraa/sheet/actions/workflows/release.yml), choose **Run workflow** on **main**, or run the following command.

```sh
gh workflow run release.yml --repo DeepanshuMishraa/sheet --ref main
```

This makes **real submissions to Apple** for Apple silicon and Intel. It uploads the two signed DMGs as workflow artifacts for three days. It skips update signing, GitHub Releases and Homebrew. Check both jobs for an accepted submission ID and successful ticket and Gatekeeper checks. For a first install test, download the matching DMG on a Mac, drag Sheet to Applications and open it normally. Leave quarantine enabled.

To publish, push a new `vX.Y.Z` tag matching the workspace version and lockfile, as described in [Installation & Packaging](installation.md#release-signing-mechanics). The workflow rebuilds the tag, notarizes both builds and publishes the release only after all platforms succeed. Existing releases stay unchanged.

## What happens on the runner

[The signing script](../apps/native/scripts/notarize-macos.sh) imports the identity into a temporary keychain, signs `sheet-mcp` and `Sheet.app` with the hardened runtime and secure timestamps, then signs the DMG. [Apple issues tickets for nested code](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow) so one DMG submission per architecture covers the app as well. The script staples and validates the DMG and the matching standalone app used to build both update formats. It cleans up the keychain and temporary credentials on exit.

- **Missing secret or identity** — check the environment, export password and private key. Use exactly one valid Developer ID Application identity.
- **Authentication failed** — check the issuer, key ID and downloaded key belong to the same team. Check for pending Apple agreements.
- **Rejected or timed out** — check the job log for the submission ID and Apple's issues. A timeout after 90 minutes can leave Apple processing the submission. On a Mac with Xcode, use the commands below to inspect it before rerunning a job. A rerun makes a new submission.

```sh
xcrun notarytool info SUBMISSION_ID --key /path/to/AuthKey_KEY_ID.p8 --key-id KEY_ID --issuer ISSUER_ID
xcrun notarytool log SUBMISSION_ID --key /path/to/AuthKey_KEY_ID.p8 --key-id KEY_ID --issuer ISSUER_ID
```
