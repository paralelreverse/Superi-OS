set -euxo pipefail; mkdir -p "$(realpath /root)" /var/tmp
dnf5 install -y git-core rustup gcc gcc-c++ clang cmake pkgconf-pkg-config libxkbcommon-devel wayland-devel mesa-libEGL-devel mesa-libgbm-devel libinput-devel systemd-devel libseat-devel libdisplay-info-devel pixman-devel fontconfig-devel libxcb-devel binutils zstd > /dev/null
rpm -q cosmic-comp mesa-libEGL
git -c advice.detachedHead=false clone -q --depth 1 --branch "epoch-$(rpm -q cosmic-comp --qf '%{version}')" https://github.com/pop-os/cosmic-comp /src
python3 /w/ultima-image/build/comp-blur.py /src; cd /src
rustup-init -y --profile minimal --no-modify-path --default-toolchain "$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)" > /dev/null
CARGO_PROFILE_RELEASE_DEBUG=line-tables-only CARGO_PROFILE_RELEASE_STRIP=none "$HOME/.cargo/bin/cargo" build --release --locked 2>&1 | tail -3
readelf -lW target/release/cosmic-comp | grep LOAD
{ for crash in "16b405a 16b2af9 fd543e fe197f 101e789 708909 f42d01 94232f d62fcd 9c1817 b6c11f" "16b405a 16b2af9 16b6989 fe57a1 fe97ac f4df88 101e965 708909"; do echo "== crash"; for a in $crash; do addr2line -Cfipe target/release/cosmic-comp $(printf 0x%x $((0x$a - 1))); done; done; } | tee /w/lines.txt
zstd -q -f target/release/cosmic-comp -o /w/cosmic-comp.zst
