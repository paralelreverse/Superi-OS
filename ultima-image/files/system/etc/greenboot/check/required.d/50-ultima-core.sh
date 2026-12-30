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

# The login screen or the desktop must really be there: the same cosmic-comp for ten seconds. An old PC
# with a hard drive gets three minutes for that. Somebody who starts in text mode does not need it.
if [ "$(systemctl get-default)" = graphical.target ] && ! grep -qE ' (3|single|rescue|systemd\.unit=[^ ]*)( |$)' /proc/cmdline; then
  screen=""
  for _ in $(seq 18); do
    pid="$(pgrep -o -x cosmic-comp || true)"
    sleep 10
    if [ -n "$pid" ] && [ "$(cat "/proc/$pid/comm" 2>/dev/null)" = cosmic-comp ]; then screen=yes; break; fi
  done
  [ -n "$screen" ] || fail "the login screen does not come up"
fi

# Writable state must be writable (a read-only /var breaks every daemon).
probe="/var/lib/ultima/.greenboot-probe"
mkdir -p /var/lib/ultima
: > "$probe" || fail "/var is not writable"
rm -f "$probe"

echo "ultima greenboot: core checks passed"
