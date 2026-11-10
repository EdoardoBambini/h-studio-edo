fn main() {
    build_windows_bootstrap();
    // Bind privileged networking resources to this compiled app, including source
    // builds whose resource directory is writable by the desktop account.
    let tailscale_manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("resources/tailscale/runtime-manifest.json");
    println!("cargo:rerun-if-changed={}", tailscale_manifest.display());
    let manifest_digest = std::fs::read(&tailscale_manifest).map(|bytes| {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(bytes))
    }).unwrap_or_default();
    println!("cargo:rustc-env=H_STUDIO_TAILSCALE_MANIFEST_SHA256={manifest_digest}");

    let image_manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("resources/image-runtime/runtime-manifest.json");
    println!("cargo:rerun-if-changed={}", image_manifest.display());
    let image_digest = std::fs::symlink_metadata(&image_manifest)
        .ok()
        .filter(|file| file.is_file() && file.len() <= 8192)
        .and_then(|_| std::fs::read(&image_manifest).ok())
        .filter(|bytes| bytes.len() <= 8192)
        .map(|bytes| {
            use sha2::{Digest, Sha256};
            format!("{:x}", Sha256::digest(bytes))
        })
        .unwrap_or_default();
    println!("cargo:rustc-env=H_STUDIO_IMAGE_MANIFEST_SHA256={image_digest}");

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

/// The SYSTEM broker is a separate native executable. It cannot initialize
/// Tauri, load model backends or execute tools under the service identity.
fn build_windows_bootstrap() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/service/windows_bootstrap.cpp");
    println!("cargo:rerun-if-changed={}", source.display());
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") { return; }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        panic!("The Windows provider broker requires the MSVC Windows target and Visual Studio C++ Build Tools. No substitute broker is generated for this target.");
    }
    let output = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR is missing"))
        .join("hstudio-provider-bootstrap.exe");
    let compiler = cc::Build::new().cpp(true).static_crt(true).warnings(true)
        .try_get_compiler().expect("Install the Visual Studio C++ Build Tools and Windows SDK to build the Windows provider broker");
    let mut command = compiler.to_command();
    command.arg("/nologo").arg("/std:c++17").arg("/EHsc").arg("/O2").arg("/GS").arg("/guard:cf")
        .arg("/DUNICODE").arg("/D_UNICODE")
        .arg(&source).arg(format!("/Fe{}", output.display()))
        .arg(format!("/Fo{}", output.with_extension("obj").display()))
        .arg(format!("/Fd{}", output.with_extension("pdb").display()))
        .arg("/link").arg("/SUBSYSTEM:WINDOWS").arg("/DYNAMICBASE").arg("/NXCOMPAT").arg("/GUARD:CF").arg("/DEPENDENTLOADFLAG:0x800")
        .args(["advapi32.lib", "secur32.lib", "userenv.lib", "user32.lib", "shell32.lib", "ole32.lib", "kernel32.lib"]);
    let result = command.output().expect("Cannot run the Windows C++ compiler for the provider broker");
    if !result.status.success() {
        panic!("Windows provider broker compilation failed:\n{}\n{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
    }
    assert!(output.is_file(), "The C++ compiler did not produce the provider broker");
    println!("cargo:rustc-env=HSTUDIO_WINDOWS_BOOTSTRAP_PATH={}", output.display());
}
