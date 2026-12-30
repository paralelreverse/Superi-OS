`sqlite3.c` is the unmodified SQLite 3.55.0 amalgamation (public domain, https://sqlite.org).
`include/` holds the few declarations it needs from a C library when it is built for WebAssembly;
their implementations are in `src/natives/sqlite.rs`.
