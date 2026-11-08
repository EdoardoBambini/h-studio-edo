# Native app updates

Packaged builds check for a newer stable release at startup and hourly. A blue download button appears above Settings only when an update exists for the current OS, architecture and package type. Development/source launches never check or show this button, including a bare release-mode executable on macOS.

The first click downloads and verifies the update. **Restart and install** then pauses model downloads, stops chat work and gracefully stops the provider before installing. Models, chat history and preferences stay in the app's data directory. A failed or cancelled installation retains the verified download for retry without another download or a full-size memory copy. Downloaded app updates are temporary; closing the app before installation requires downloading that update again.

For installation, the provider's before-login service is fully stopped, including its chat/control owner. Ordinary **Stop provider** only stops inference and leaves that owner available. The update does not disable or uninstall the service: it retains its registration and executable/resource paths. After replacement, the app's normal startup policy starts the same service with the new installed files. An update is refused if the old service has not actually stopped. Windows starts the provider with the installing user's normal-user token; no personal-folder grants are required. Failed/cancelled installation leaves the provider stopped so the user can start it again.

## Platforms and verification

The macOS DMG is for initial installation: drag hStudio to Applications, then
open the installed copy. Its first launch can offer to eject the matching
installer disk and move that downloaded image to Trash. Automatic updates use
the signed `.app.tar.gz` replacement path and skip the DMG cleanup prompt.

`tauri-plugin-updater` is pinned to **2.14.1**. This stable version supports Debian/RPM packages as well as AppImage, macOS apps and Windows NSIS/MSI. Our release matrix supplies Debian and AppImage for Linux x64, NSIS for Windows x64, and an app archive for Apple Silicon Macs. The update manifest identifies the package variant, so a Debian installation receives a `.deb`, never an AppImage.

Debian replacement uses the package manager and the OS privilege prompt when necessary. Windows uses the NSIS installer in passive mode and requests UAC if its installation scope requires it. macOS uses the native updater's app replacement and permission handling. Checking and downloading do not request administrator access.

Every installer is signed with the dedicated updater key. The app embeds its public verification key, never its private signing key. `requireSignedVersion` also binds the signed payload to the version announced by the manifest; a manifest cannot advertise a newer version while supplying an older validly signed package. Downgrades and prerelease offers are disabled. Manifest requests, artifact downloads and redirects require HTTPS.

Update signatures are separate from Apple Developer ID/notarization and Windows Authenticode. The current macOS bundle remains ad-hoc signed and Windows remains unsigned at OS publisher level. Updater signatures authenticate downloaded updates; they do not remove first-install platform trust dialogs.

Primary references: [Tauri updater documentation](https://v2.tauri.app/plugin/updater/), [stable 2.14.1 updater implementation](https://docs.rs/tauri-plugin-updater/2.14.1/src/tauri_plugin_updater/updater.rs.html), and [GitHub release asset API](https://docs.github.com/en/rest/releases/assets#get-a-release-asset).

## Public release channel

The default channel is the public repository configured in `plugins.appUpdates.repository`, currently `hammon5tl/h-studio`. Users do not need a GitHub account or token. The app reads the latest published stable release and its signed `latest.json` manifest, then downloads the matching package. Drafts and prereleases are not offered.

If no public release is available, no update is offered. Network failures and temporary server limits can be retried from **Settings → App updates**.

For temporary private distribution, maintainers can supply the optional
`H_STUDIO_UPDATE_TOKEN` build secret described below. Release discovery, manifest
checks and package downloads attempt anonymous access first. The native backend
uses the credential only as a fallback for the repository selected at build time;
custom update feeds never receive it. Public releases therefore work without a
valid token even in older builds that still contain a revoked credential.

## Maintainer setup

Store the signing key outside the repository in a private directory. On Unix, restrict the private key to its owner with mode `0600`. Use the `TAURI_SIGNING_PRIVATE_KEY` repository secret for the private key and the `H_STUDIO_UPDATER_PUBLIC_KEY` variable for the public key.

**Back up the private signing key in a secure location.** Existing installations trust this public key; losing its private counterpart prevents signing updates that they will accept. Never commit the private key, paste it into logs or put it in frontend build variables.

For another distribution, generate a dedicated key with Tauri's signer and configure these GitHub repository values before the next tagged build:

| Kind | Name | Value |
| --- | --- | --- |
| Secret | `TAURI_SIGNING_PRIVATE_KEY` | Complete protected private signing key |
| Secret, optional | `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Password if the signing key is encrypted |
| Secret, optional | `H_STUDIO_UPDATE_TOKEN` | Expiring fine-grained GitHub token: only the update repository, `Contents: read` |
| Variable | `H_STUDIO_UPDATER_PUBLIC_KEY` | Complete base64 public key from `.pub` |
| Variable, optional | `H_STUDIO_UPDATE_REPOSITORY` | `owner/repository`; defaults to the build repository |

The public key in `src-tauri/tauri.conf.json` must match the release key. Changing it changes which future releases that build trusts.

The packaging job passes `H_STUDIO_UPDATE_TOKEN` and the selected
`H_STUDIO_UPDATE_REPOSITORY` directly to the native compiler. The token is never
written to Tauri configuration, frontend assets, manifests or application settings.
It is a shared credential extractable from distributed binaries: use only for
trusted private testers, and remember that `Contents: read` also grants source
access. Set it with `gh secret set H_STUDIO_UPDATE_TOKEN --repo owner/repository`;
never use the workflow's `GITHUB_TOKEN` or the updater signing key for this purpose.
For a local signed package, provide these same two environment variables to the
native build. When the repository becomes public, revoke the token and remove the
secret before building subsequent releases. Existing builds use public access
without requiring replacement or user configuration.

Release and packaging-recovery preflight check repository visibility using the
workflow credential. Private GitHub distribution requires the separate
`H_STUDIO_UPDATE_TOKEN` and verifies that it can read the selected repository's
releases before starting native jobs. The check never logs credentials or remote
error bodies. Public repositories and custom public update feeds skip that token
requirement.

`scripts/prepare-updater.mjs` creates `.runtime-build/updater-config.json`, containing only public configuration. The release workflow builds with that overlay, signs all update package variants with `--app-version`, collects signatures/checksums and creates `latest.json` from the real uploaded asset URLs. It fails if a platform or signature is missing. The workflow continues to create **draft** releases; review and publication remain separate steps.

For an optional public static feed, set both `H_STUDIO_UPDATE_MANIFEST_URL` and `H_STUDIO_UPDATE_ASSET_BASE_URL`. The former is the complete HTTPS URL serving `latest.json`; the latter is the public directory containing the signed assets, named exactly as in the draft. The build uses this feed instead of GitHub release discovery. Copy the reviewed signed packages and generated manifest to that host when publishing, with artifacts available before replacing the manifest. This workflow does not create public hosting or publish private assets automatically.

The checked-in public configuration allows locally packaged builds to check the same channel. Ordinary `tauri build` does not require a private key because updater artifact creation is enabled only by the release overlay; preparing a **signed update release** does require the key.

## Verification performed

Unit tests cover stable version comparison, HTTPS-only addresses, asset confinement to the configured repository, package-specific manifests and progress values. A real temporary payload was signed with the provisioned key using the current CLI's `--app-version 0.1.2`; `minisign-verify`, the updater's verification library, validated the signature against the app's embedded public key and checked the signed version. Temporary payload/signature files were removed.

Run the repeatable checks with:

```sh
node --test scripts/tests/updater.test.mjs
npx vitest run src/lib/updates.test.ts
cargo test --manifest-path src-tauri/Cargo.toml --lib updates::tests
```

Actual installation/relaunch must still be exercised with two signed packaged versions on each platform. Source tests and browser previews do not prove that OS installer dialogs or replacement of a live installed app succeeded. No installation of a fabricated newer release is performed by these checks.
