fn main() {
    // macOS: a relocatable install name, so apps and test binaries find
    // libmorse.dylib through their rpath instead of this build's absolute path.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-cdylib-link-arg=-Wl,-install_name,@rpath/libmorse.dylib");
    }
}
