fn main() {
    // A release built with debug assertions must still reject development workspaces.
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(development_profile)");
    if std::env::var("PROFILE").as_deref() == Ok("debug") {
        println!("cargo:rustc-cfg=development_profile");
    }
}
