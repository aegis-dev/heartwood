fn main() {
    for path in ["icons/icon.ico", "src", "vendor", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={path}");
    }
    // tells which of two programs with the same version is newer
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |time| time.as_secs());
    println!("cargo:rustc-env=BUILT={now}");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        winresource::WindowsResource::new().set_icon("icons/icon.ico").compile().expect("could not add the icon");
    }
}
