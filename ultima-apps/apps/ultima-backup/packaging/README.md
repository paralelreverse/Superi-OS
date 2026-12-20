# Ultima Backup & Recovery: install layout

| Built / source file | Install path |
|---|---|
| `target/release/ultima-backup` | `/usr/bin/ultima-backup` |
| `target/release/ultima-backup-helper` | `/usr/libexec/ultima/ultima-backup-helper` (root:root, 0755, not setuid) |
| `res/org.ultima.Backup.desktop` | `/usr/share/applications/org.ultima.Backup.desktop` |
| `res/org.ultima.Backup.metainfo.xml` | `/usr/share/metainfo/org.ultima.Backup.metainfo.xml` |
| `res/icons/hicolor/scalable/apps/org.ultima.Backup.svg` | `/usr/share/icons/hicolor/scalable/apps/org.ultima.Backup.svg` |
| `packaging/polkit-1/actions/org.ultima.backup.policy` | `/usr/share/polkit-1/actions/org.ultima.backup.policy` |
| `packaging/dbus-1/services/org.ultima.Backup.service` | `/usr/share/dbus-1/services/org.ultima.Backup.service` |
| `packaging/systemd/user/ultima-backup-auto.{service,timer,path}` | `/usr/lib/systemd/user/` |

Enable the user units globally: `systemctl --global enable ultima-backup-auto.timer ultima-backup-auto.path`.

Runtime packages: `borgbackup` (with FUSE support for browsing backups), `libsecret` (`secret-tool`),
`udisks2`, `xdg-utils`, `polkit`, `bootc`, `greenboot`, and systemd 258+ for `systemd-factory-reset`.
Reset This PC also needs `repart.d` definitions with `FactoryReset=yes` for the partitions to erase.
