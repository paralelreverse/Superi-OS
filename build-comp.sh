set -euxo pipefail; mkdir -p "$(realpath /root)" /var/tmp
dnf5 install -y git-core rustup gcc gcc-c++ clang cmake pkgconf-pkg-config libxkbcommon-devel wayland-devel mesa-libEGL-devel mesa-libgbm-devel libinput-devel systemd-devel libseat-devel libdisplay-info-devel pixman-devel fontconfig-devel libxcb-devel > /dev/null
git -c advice.detachedHead=false clone -q --depth 1 --branch "epoch-$(rpm -q cosmic-comp --qf '%{version}')" https://github.com/pop-os/cosmic-comp /src
python3 /w/comp-blur.py /src; cd /src
rustup-init -y --profile minimal --no-modify-path --default-toolchain "$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)" > /dev/null
CARGO_PROFILE_RELEASE_STRIP=symbols "$HOME/.cargo/bin/cargo" build --release --locked 2>&1 | tail -3
cp target/release/cosmic-comp /w/cosmic-comp
