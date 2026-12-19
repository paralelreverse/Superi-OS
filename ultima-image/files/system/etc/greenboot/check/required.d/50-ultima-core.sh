#!/usr/bin/env bash
# greenboot REQUIRED check: if this fails on 3 consecutive boots after an
# update, greenboot reboots into the previous (known-good) bootc deployment.
set -euo pipefail

fail() { echo "ultima greenboot: $*" >&2; exit 1; }

# The graphical stack must be present and runnable.
for bin in cosmic-comp cosmic-panel cosmic-session; do
  command -v "$bin" >/dev/null 2>&1 || fail "missing $bin"
done

# Core Ultima binaries baked into /usr/bin by the image build.
for bin in ultima-applet-start ultima-applet-control-dashboard ultima-hubd \
           ultima-secpakd ultima-perm-guard ultima-freezer ultima-searchd \
           ultima-settings-app; do
  [[ -x "/usr/bin/${bin}" ]] || fail "missing /usr/bin/${bin}"
done

# The system bus and login manager must be up, otherwise nobody can log in.
systemctl is-active --quiet dbus-broker.service || systemctl is-active --quiet dbus.service \
  || fail "system D-Bus is not running"
systemctl is-active --quiet systemd-logind.service || fail "systemd-logind is not running"

# Writable state must be writable (a read-only /var breaks every daemon).
probe="/var/lib/ultima/.greenboot-probe"
mkdir -p /var/lib/ultima
: > "$probe" || fail "/var is not writable"
rm -f "$probe"

echo "ultima greenboot: core checks passed"
