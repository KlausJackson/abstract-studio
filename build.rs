//! Puts the icon into the .exe. `assets/icon.o` is made from `icon.rc` beforehand, so building needs no resource
//! compiler. To change the icon: replace icon.ico, then in `assets` run `windres --target=pe-x86-64 icon.rc -O coff -o icon.o`.
fn main() {
    println!("cargo:rerun-if-changed=assets/icon.o");
    if std::env::var("TARGET").is_ok_and(|t| t.contains("windows-gnu")) {
        let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
        println!("cargo:rustc-link-arg-bins={dir}/assets/icon.o");
    }
}
