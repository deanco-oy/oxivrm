//! Tells the shared source which wgpu it is built with.

fn main() {
    println!("cargo::rustc-cfg=oxivrm_wgpu30");
    println!("cargo::rerun-if-changed=build.rs");
}
