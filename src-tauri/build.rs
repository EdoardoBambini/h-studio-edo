fn main() {
    // Bind privileged networking resources to this compiled app, including source
    // builds whose resource directory is writable by the desktop account.
    let tailscale_manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("resources/tailscale/runtime-manifest.json");
    println!("cargo:rerun-if-changed={}", tailscale_manifest.display());
    let manifest_digest = std::fs::read(&tailscale_manifest).map(|bytes| {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(bytes))
    }).unwrap_or_default();
    println!("cargo:rustc-env=LLAMA_DECK_TAILSCALE_MANIFEST_SHA256={manifest_digest}");

    tauri_build::build();

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        // Tauri embeds its manifest only in app binaries. Library unit tests
        // also link native dialogs, which require Common Controls v6 before
        // main runs. Cargo's link-arg-tests does not cover library unit tests.
        // A sidecar supplies that dependency for tests while leaving Tauri's
        // embedded app manifest (including its execution level) untouched.
        // Do not use MANIFEST:EMBED here: the app already has resource #1.
        println!("cargo:rustc-link-arg=/MANIFEST");
        println!("cargo:rustc-link-arg=/MANIFESTDEPENDENCY:type='win32' name='Microsoft.Windows.Common-Controls' version='6.0.0.0' processorArchitecture='*' publicKeyToken='6595b64144ccf1df' language='*'");
    }
}
