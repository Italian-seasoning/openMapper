// Windows: the program's icon in the .exe (the one the file manager and the taskbar show)
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // The GUI event loop runs on the main thread. Give its startup and
        // rendering calls the same stack headroom as on desktop Unix.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bin=openmapper=/STACK:8388608");
        }
        let _ = embed_resource::compile("assets/windows/openmapper.rc", embed_resource::NONE);
    }
    println!("cargo:rerun-if-changed=assets/windows/openmapper.rc");
    println!("cargo:rerun-if-changed=assets/windows/openmapper.manifest");
    println!("cargo:rerun-if-changed=assets/icons/app/openmapper.ico");
}
