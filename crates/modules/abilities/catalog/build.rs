//! `administrator_pack`, as the root's build.rs sets it: the `administrator` feature with the
//! optional Administrator pack's Source Control files present.
fn main() {
    println!("cargo:rustc-check-cfg=cfg(administrator_pack)");
    let reads = "../../../../abilities/Administrator/git_control/remote/reads.rs";
    println!("cargo:rerun-if-changed={reads}");
    if std::env::var_os("CARGO_FEATURE_ADMINISTRATOR").is_some()
        && std::path::Path::new(reads).is_file()
    {
        println!("cargo:rustc-cfg=administrator_pack");
    }
}
