# Offline use and reproducible backups

An installed hStudio release, including its bundled inference runtime, and complete GGUF files can run without a catalog connection. Public model discovery and new downloads require Internet access. A remote inference server also requires a network path, even if neither side uses the Internet.

The app has no required hosted account or license activation. Source availability and a local executable are separate guarantees: keep both when independence matters.

## Archive a working installation

Store these outside this source repository, on a separate backup destination:

| Item | Why it matters |
|---|---|
| hStudio installer or application bundle for each target OS/architecture | Reinstall the GUI without a release host. |
| Exact source archive, git commit, `package-lock.json` and `Cargo.lock` | Identify and inspect the application implementation. |
| Complete hStudio application bundle, including its runtime resources | GGUF files do not contain the inference engine; copying only the GUI executable is insufficient. |
| Runner revision, build options and backend information | Reproduce compatible behavior, including GPU and speculative decoding options. |
| Complete GGUF files and any required projector, shard or draft files | Avoid relying on a model host. |
| Model cards and license files, repository IDs, pinned revisions, file sizes and SHA-256 manifests | Preserve provenance and verify copied bytes. |
| App and model settings, including variants | Restore aliases, context, draft associations, paths and startup choices. |
| Encrypted copy of `remote-access/` when HTTPS is used | Preserve the API key and local CA identity, including private keys; clients otherwise need new trust/configuration. |
| Service definitions and platform startup entries, if used | Restore server behavior independently of the desktop GUI. |
| OS installer, required GPU driver/runtime and system packages | A GUI/runner archive alone does not rebuild a blank machine. |

Keep SSH keys and credentials in a separate encrypted backup. Do not commit them, model weights, downloaded installers or runtime user settings to a public repository. Paths in saved settings may need adjustment after restoration.

## Check the archive

Compute a manifest over the actual files after copying. For example, on Linux:

```sh
sha256sum llama-server model.gguf > SHA256SUMS
sha256sum -c SHA256SUMS
```

Use `shasum -a 256` on macOS or `Get-FileHash -Algorithm SHA256` in Windows PowerShell. Preserve the same path structure if the manifest records relative paths. Hash verification detects corruption; it is not a successful recovery test.

Then disconnect Internet access on a spare installation and verify: launch the app, scan the archived library, load a model and make an API request. Test the actual backend and agent/tool flow you intend to restore. A backup is not proven reinstallable until that recovery has succeeded.

## Rebuilding the app without Internet

Lockfiles pin dependencies but do not contain their source archives. `npm ci --offline` only works when its required packages are already in the npm cache. `cargo build --offline --locked` likewise needs the crate sources and toolchain to be available.

For an offline development kit, archive a matching Rust toolchain and targets, Node/npm, cached npm packages, vendored Rust crates or a complete Cargo cache, and the native platform SDKs/system packages. [Cargo vendoring](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html) can produce a local crate source directory. Tauri packaging tools can require additional cached downloads. A complete air-gapped build kit must be prepared and tested per platform.

Building a Mac bundle still needs macOS and its SDK; Windows and Linux have their own prerequisites. The GitHub workflow is a convenient release builder, not an offline dependency mirror. See [release builds](RELEASES.md).

## Restore order

1. Install the OS and the GPU/backend dependencies saved for that platform.
2. Restore and verify the complete app bundle and model artifacts.
3. Install hStudio and restore its settings, correcting model paths if necessary.
4. Start one runner, check readiness and make a local API request.
5. Restore the operating system service, login startup and remote SSH forwarding, if used.
6. Connect external harnesses and run a small real tool task before normal work.

Release packages bundle their pinned llama.cpp runtime; git source does not contain compiled binaries. This repository does not bundle third-party weights, GPU drivers or a complete Linux/Windows/macOS recovery image. Its MIT license does not replace the separate licenses of those artifacts.
