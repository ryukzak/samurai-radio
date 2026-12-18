//! CAL: on macOS with the `calendar` feature, embed Info.plist (the calendar usage text macOS
//! shows in its permission prompt) into the binary's `__TEXT,__info_plist` section. `make build`
//! re-signs the binary ad hoc afterwards so the plist is bound to the signature.
fn main() {
    println!("cargo:rerun-if-changed=Info.plist");
    println!("cargo:rerun-if-changed=build.rs");
    let macos = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos");
    let calendar = std::env::var_os("CARGO_FEATURE_CALENDAR").is_some();
    if macos && calendar {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
        let p = std::path::Path::new(&dir).join("Info.plist");
        println!(
            "cargo:rustc-link-arg-bins=-Wl,-sectcreate,__TEXT,__info_plist,{}",
            p.display()
        );
    }
}
