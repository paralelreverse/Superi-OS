use std::path::PathBuf;
use std::fs;

// Ultima Files ships its own desktop entry and metainfo (res/org.ultima.Files.*) instead
// of upstream's xdgen-translated com.system76.CosmicFiles ones. They are copied to
// target/xdgen, where the justfile's install recipe expects them.
fn main() {
    let id = "org.ultima.Files";
    let output = PathBuf::from("target/xdgen");
    fs::create_dir_all(&output).unwrap();
    for ext in ["desktop", "metainfo.xml"] {
        let src = format!("res/{id}.{ext}");
        println!("cargo:rerun-if-changed={src}");
        fs::copy(&src, output.join(format!("{id}.{ext}"))).unwrap();
    }
}
