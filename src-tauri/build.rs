fn main() {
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
