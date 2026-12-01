//! Lists the language packs in `packs/` so the `morse` CLI can bundle them
//! (`include_bytes!`); the library itself does not include them.

use std::fmt::Write as _;
use std::path::Path;

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> =
        std::fs::read_dir(&dir).map(|r| r.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "mpk")).collect()).unwrap_or_default();
    files.sort();
    let mut s = String::from("/// Packs bundled into the CLI: (file name, bytes).\npub const BUNDLED: &[(&str, &[u8])] = &[\n");
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let name = f.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        let _ = writeln!(s, "    ({name:?}, include_bytes!({:?})),", f.canonicalize().unwrap_or(f.clone()).display().to_string());
    }
    s.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").expect("OUT_DIR")).join("bundled.rs");
    std::fs::write(out, s).expect("write bundled.rs");
}
