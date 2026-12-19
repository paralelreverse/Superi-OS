# New Ultima apps

Each folder is its own Cargo workspace with its own `Cargo.lock`, excluded from the `ultima-apps`
workspace and built by its own CI job (see `.github/workflows/rust-workspace-ci.yml`):

- `ultima-music/`: Ultima Music
- `ultima-photos/`: Ultima Photos
- `ultima-backup/`: Ultima Backup & Recovery

They may use the shared crates in `../crates/` through path dependencies.
