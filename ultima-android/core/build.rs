//! Compiles SQLite, the only C code in here, and makes a list of the languages in `lang/`.
fn main() {
    println!("cargo:rerun-if-changed=sqlite");
    println!("cargo:rerun-if-changed=../lang");
    // src/lang.rs takes this list in: every file there is a language, so that nothing else has to change for a new one
    let mut l: Vec<_> = std::fs::read_dir("../lang").unwrap().map(|e| std::fs::canonicalize(e.unwrap().path()).unwrap()).filter(|p| p.extension().is_some_and(|x| x == "txt")).collect();
    l.sort();
    let l: String = l.iter().map(|p| format!("({:?}, include_str!({:?})), ", p.file_stem().unwrap(), p)).collect();
    std::fs::write(std::path::Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("lang.rs"), format!("const FILES: &[(&str, &str)] = &[{l}];\n")).unwrap();
    let mut b = cc::Build::new();
    b.file("sqlite/sqlite3.c").warnings(false);
    for (k, v) in [
        ("SQLITE_OS_OTHER", "1"), ("SQLITE_THREADSAFE", "0"), ("SQLITE_TEMP_STORE", "3"), ("SQLITE_OMIT_LOAD_EXTENSION", "1"), ("SQLITE_DEFAULT_MEMSTATUS", "0"),
        ("SQLITE_MAX_MMAP_SIZE", "0"), ("SQLITE_DEFAULT_CACHE_SIZE", "-256"), ("SQLITE_DEFAULT_LOOKASIDE", "128,40"), ("SQLITE_ENABLE_FTS3", "1"), ("SQLITE_ENABLE_FTS3_BACKWARDS", "1"), ("SQLITE_ENABLE_FTS4", "1"),
        ("SQLITE_LIKE_DOESNT_MATCH_BLOBS", "1"), ("SQLITE_OMIT_DEPRECATED", "1"), ("SQLITE_OMIT_TRACE", "1"), ("SQLITE_DEFAULT_FOREIGN_KEYS", "0"),
        ("SQLITE_OMIT_SHARED_CACHE", "1"), ("SQLITE_OMIT_JSON", "1"), ("SQLITE_OMIT_COMPILEOPTION_DIAGS", "1"), ("HAVE_LOCALTIME_R", "0"), ("SQLITE_DEFAULT_JOURNAL_SIZE_LIMIT", "1048576"), ("SQLITE_MAX_EXPR_DEPTH", "1000"),
        // as on Android: renaming a table leaves what others say about it alone
        ("SQLITE_DEFAULT_LEGACY_ALTER_TABLE", "1"), ("SQLITE_MAX_PAGE_COUNT", "1073741823"),
    ] { b.define(k, v); }
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") { b.compiler("clang").include("sqlite/include").flag("-nostdlibinc").flag("-fno-builtin-printf").opt_level_str("z"); } else { b.opt_level(2); }
    b.compile("sqlite3");
}
