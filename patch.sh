cat > /etc/anaconda/profile.d/ultima.conf <<'K'
[Profile]
profile_id = ultima
base_profile = fedora

[Profile Detection]
os_id = fedora
variant_id = protos

[Bootloader]
efi_dir = fedora
menu_auto_hide = True

[Storage]
default_scheme = BTRFS
btrfs_compression = zstd:1
default_partitioning =
    /     (min 10 GiB)
    /var  (btrfs)

[Storage Constraints]
# As in anaconda.conf, but the start partition that Windows makes (100 MB) is large enough: no warning about it.
min_partition_sizes =
    /         250 MiB
    /usr      250 MiB
    /tmp      50  MiB
    /var      384 MiB
    /home     100 MiB
    /boot     1 GiB
    /boot/efi 60 MiB

[Localization]
use_geolocation = False
K
chmod 644 /etc/anaconda/profile.d/ultima.conf; grep -c efi /etc/anaconda/profile.d/ultima.conf
