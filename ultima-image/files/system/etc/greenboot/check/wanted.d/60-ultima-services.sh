#!/usr/bin/env bash
# greenboot WANTED check: reports problems in the boot log but never triggers
# a rollback on its own.
set -uo pipefail
rc=0
for unit in cups.socket pcscd.socket; do
  systemctl is-enabled --quiet "$unit" 2>/dev/null || { echo "ultima greenboot: $unit not enabled"; rc=1; }
done
if [[ -r /var/lib/ultima/hibernate-status ]]; then
  echo "ultima greenboot: hibernation: $(head -n1 /var/lib/ultima/hibernate-status)"
fi
exit "$rc"
