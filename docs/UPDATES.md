# Native app updates

Packaged builds check for a newer stable release at startup and hourly. A blue download button appears above Settings only when an update exists for the current OS, architecture and package type. Development/source launches never check or show this button, including a bare release-mode executable on macOS.

The first click downloads and verifies the update. **Restart and install** then pauses model downloads, stops chat work and gracefully stops the provider before installing. Models, chat history and preferences stay in the app's data directory. A failed or cancelled installation retains the verified download for retry without another download or a full-size memory copy. Downloaded app updates are temporary; closing the app before installation requires downloading that update again.

The provider's before-login service is stopped, not disabled or uninstalled. It retains its registration and executable/resource paths. After replacement, the app's normal startup policy starts the same service with the new installed files. An update is refused if the old service has not actually stopped. Windows refreshes the service account's existing file grants through the normal non-elevated access reconciliation when it starts. Failed/cancelled installation leaves the provider stopped so the user can start it again.

## Platforms and verification

`tauri-plugin-updater` is pinned to **2.14.1**. This stable version supports Debian/RPM packages as well as AppImage, macOS apps and Windows NSIS/MSI. Our release matrix supplies Debian and AppImage for Linux x64, NSIS for Windows x64, and an app archive for Apple Silicon Macs. The update manifest identifies the package variant, so a Debian installation receives a `.deb`, never an AppImage.

Debian replacement uses the package manager and the OS privilege prompt when necessary. Windows uses the NSIS installer in passive mode and requests UAC if its installation scope requires it. macOS uses the native updater's app replacement and permission handling. Checking and downloading do not request administrator access.

Every installer is signed with the dedicated updater key. The app embeds only its public verification key. `requireSignedVersion` also binds the signed payload to the version announced by the manifest; a manifest cannot advertise a newer version while supplying an older validly signed package. Downgrades and prerelease offers are disabled. Manifest requests, artifact downloads and redirects require HTTPS.

Update signatures are separate from Apple Developer ID/notarization and Windows Authenticode. The current macOS bundle remains ad-hoc signed and Windows remains unsigned at OS publisher level. Updater signatures authenticate downloaded updates; they do not remove first-install platform trust dialogs.

Primary references: [Tauri updater documentation](https://v2.tauri.app/plugin/updater/), [stable 2.14.1 updater implementation](https://docs.rs/tauri-plugin-updater/2.14.1/src/tauri_plugin_updater/updater.rs.html), and [GitHub release asset API](https://docs.github.com/en/rest/releases/assets#get-a-release-asset).

## Private repository access

The default channel is the repository configured in `plugins.appUpdates.repository`, currently `hammon5tl/llama-deck`. Anonymous requests work for a public repository. A private repository requires the user's own read credential; no maintainer token is shipped inside the application.

In the installed app, open **Settings → App updates → Add token**. In GitHub, create a fine-grained personal access token for the selected repository with **Contents: Read-only**, then save it in the app. The GitHub account must already have access to that repository. Use **Remove credential** to delete it.

Credentials are saved under the app's `updates/github.json`, separate from settings, chat content and model providers. The directory/file are restricted to `0700`/`0600` on Unix; Windows disables inherited ACLs and permits only the file owner and SYSTEM. Storage rejects symbolic links. Status APIs never return the token. This is protected local credential storage, not an encrypted OS keychain; anyone already running as that OS user can access it, as with the app's external-provider credentials.

The app reads only the latest published stable GitHub release, resolves its `latest.json` asset and downloads the selected package through the GitHub release asset API. Authentication is confined to assets in that same repository. Draft releases are invisible to update clients; release preparation does not offer or install anything.

For distribution to people who should not need a GitHub account/token, use a public release repository or a public HTTPS feed containing the signed artifacts. The source repository can remain private.

## Maintainer setup

Store the signing key outside the repository in a private directory. On Unix, restrict the private key to its owner with mode `0600`. Use the `TAURI_SIGNING_PRIVATE_KEY` repository secret for the private key and the `LLAMA_DECK_UPDATER_PUBLIC_KEY` variable for the public key.

**Back up the private signing key in a secure location.** Existing installations trust this public key; losing its private counterpart prevents signing updates that they will accept. Never commit the private key, paste it into logs or put it in frontend build variables.

For another distribution, generate a dedicated key with Tauri's signer and configure these GitHub repository values before the next tagged build:

| Kind | Name | Value |
| --- | --- | --- |
| Secret | `TAURI_SIGNING_PRIVATE_KEY` | Complete protected private signing key |
| Secret, optional | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Password if the signing key is encrypted |
| Variable | `LLAMA_DECK_UPDATER_PUBLIC_KEY` | Complete base64 public key from `.pub` |
| Variable, optional | `LLAMA_DECK_UPDATE_REPOSITORY` | `owner/repository`; defaults to the build repository |

The public key in `src-tauri/tauri.conf.json` must match the release key. Changing it changes which future releases that build trusts.

`scripts/prepare-updater.mjs` creates `.runtime-build/updater-config.json`, containing only public configuration. The release workflow builds with that overlay, signs all update package variants with `--app-version`, collects signatures/checksums and creates `latest.json` from the real uploaded asset URLs. It fails if a platform or signature is missing. The workflow continues to create **draft** releases; review and publication remain separate steps.

For an optional public static feed, set both `LLAMA_DECK_UPDATE_MANIFEST_URL` and `LLAMA_DECK_UPDATE_ASSET_BASE_URL`. The former is the complete HTTPS URL serving `latest.json`; the latter is the public directory containing the signed assets, named exactly as in the draft. The build uses this feed instead of GitHub authentication. Copy the reviewed signed packages and generated manifest to that host when publishing, with artifacts available before replacing the manifest. This workflow does not create public hosting or publish private assets automatically.

The checked-in public configuration allows locally packaged builds to check the same channel. Ordinary `tauri build` does not require a private key because updater artifact creation is enabled only by the release overlay; preparing a **signed update release** does require the key.

## Verification performed

Unit tests cover stable version comparison, HTTPS-only addresses, credential confinement to the configured repository, credential removal/permissions/symlink rejection, package-specific manifests and progress values. A real temporary payload was signed with the provisioned key using the current CLI's `--app-version 0.1.2`; `minisign-verify`, the updater's verification library, validated the signature against the app's embedded public key and checked the signed version. Temporary payload/signature files were removed.

Run the repeatable checks with:

```sh
node --test scripts/tests/updater.test.mjs
npx vitest run src/lib/updates.test.ts
cargo test --manifest-path src-tauri/Cargo.toml --lib updates::tests
```

Actual installation/relaunch must still be exercised with two signed packaged versions on each platform. Source tests and browser previews do not prove that OS installer dialogs or replacement of a live installed app succeeded. No installation of a fabricated newer release is performed by these checks.
