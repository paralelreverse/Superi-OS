#!/usr/bin/bash
# The rule is needed before the disk is open, so it has to be in the first stage of the start.
# ultima-port looks for this folder: with it, ProtOS can lie on two partitions.
check() { return 0; }
depends() { echo btrfs; }
install() { inst_rules 65-ultima-two-parts.rules; }
