set -euxo pipefail; mkdir -p "$(realpath /root)" /var/tmp
dnf5 install -y git-core rustup gcc gcc-c++ clang cmake pkgconf-pkg-config libxkbcommon-devel wayland-devel mesa-libEGL-devel fontconfig-devel freetype-devel openssl-devel dbus-devel > /dev/null
git -c advice.detachedHead=false clone -q --depth 1 --branch "epoch-$(rpm -q cosmic-term --qf '%{version}')" https://github.com/pop-os/cosmic-term /src
python3 /w/term-close.py /src; cd /src
rustup-init -y --profile minimal --no-modify-path --default-toolchain "$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)" > /dev/null
CARGO_PROFILE_RELEASE_STRIP=symbols "$HOME/.cargo/bin/cargo" build --release --locked 2>&1 | tail -30
cp target/release/cosmic-term /w/cosmic-term
