// The dashboard is compiled into the binary with `rust-embed`, which requires the
// folder to exist. A fresh checkout has no `ui/dist` until `npm run build` runs in
// `ui/`, so make sure the directory is there and rebuild when the bundle changes.
fn main() {
    let dist = std::path::Path::new("ui/dist");
    if !dist.exists() {
        let _ = std::fs::create_dir_all(dist);
    }
    println!("cargo:rerun-if-changed=ui/dist");
    println!("cargo:rerun-if-changed=migrations");
    println!("cargo:rerun-if-changed=build.rs");
}
