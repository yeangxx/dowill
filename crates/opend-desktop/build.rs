fn main() {
    #[cfg(windows)]
    {
        // Tauri/dialog dependencies import TaskDialogIndirect. Integration
        // tests need the same Common Controls v6 activation context as the app
        // binary, otherwise Windows loads an older comctl32 at process startup.
        let manifest = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap())
            .join("windows-test.manifest");
        println!("cargo:rerun-if-changed={}", manifest.display());
        println!("cargo:rustc-link-arg-tests=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-tests=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
    tauri_build::build();
}
