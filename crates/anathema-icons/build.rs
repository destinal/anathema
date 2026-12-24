fn main() {
    println!("cargo:rerun-if-changed=src/mac.m");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        cc::Build::new().file("src/mac.m").flag("-fobjc-arc").flag("-Wextra").compile("icons_mac");
        for f in ["AppKit", "IOKit", "SystemConfiguration", "UniformTypeIdentifiers"] {
            println!("cargo:rustc-link-lib=framework={f}");
        }
    }
}
