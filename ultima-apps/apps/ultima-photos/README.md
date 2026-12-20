# Ultima Photos

`org.ultima.Photos`: offline-first photo manager (Phase 2, mockup 376). Own Cargo workspace,
built by the `app-ultima-photos` CI job.

- `crates/ultima-photos-core`: library model without UI code. Reads `user.ultima.*` xattrs
  (and `ultima-searchd`'s `metadata_store.db` fallback for FAT/exFAT/NTFS), EXIF dates,
  camera and GPS, folders as albums, sidebar counts, search, and the chronological,
  location-grouped grid sections. Unit tests live here.
- `crates/ultima-photos`: the libcosmic window and the `org.ultima.AppAutomation` service
  (bus name `org.ultima.Photos`, path `/org/ultima/AppAutomation`).
- `res/`: `.desktop` file, AppStream metainfo and the app icon.

Metadata comes from the Phase 4 indexer. Without it, photos are grouped by EXIF date (else
the date in the file name, else the file time) and by folder.

Favourites are stored in `user.ultima.favorite` on the file, or in
`~/.local/share/ultima/photos/favorites.json` on volumes without xattrs.
