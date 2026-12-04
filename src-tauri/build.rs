fn main() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let mut windows =
        tauri_build::WindowsAttributes::new().app_manifest(include_str!("app.manifest"));
    // The executable carries these notices when copied out of its package.
    for (id, relative) in [
        (210, "LICENSE"),
        (211, "THIRD_PARTY_NOTICES.md"),
        (212, "dist/third-party-licenses.txt"),
    ] {
        let path = root.join(relative);
        println!("cargo:rerun-if-changed={}", path.display());
        if path.is_file() {
            let path = path.to_string_lossy().replace('\\', "/");
            windows = windows.append_rc_content(format!("{id} RCDATA \"{path}\""));
        }
    }
    tauri_build::try_build(tauri_build::Attributes::new().windows_attributes(windows))
        .expect("could not build launcher resources");
}
