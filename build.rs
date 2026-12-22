fn main() {
    println!("cargo:rerun-if-changed=assets/tessera.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon("assets/tessera.ico")
            .set("ProductName", "Tessera")
            .set("FileDescription", "Tessera Schematic Editor")
            .set("OriginalFilename", "Tessera.exe")
            .compile()
            .expect("Windows SDK resource compiler is required for the Tessera icon");
    }
}
