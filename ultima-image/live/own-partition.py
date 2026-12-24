#!/usr/bin/python3
"""Runs in the live image build: ProtOS can be installed on the disk that the installer itself is on.

ProtOS Setup puts the installer in a partition next to Windows. The installer locks the whole disk that it was
started from, which is right for a USB stick, but here it would say "No disks selected". Started that way
(protos.setup=1), it locks only its own partition: that one stays, even with "Use entire disk", and
ultima-setup-cleanup takes it away after the installation.
"""
import importlib.util, py_compile

path = importlib.util.find_spec("pyanaconda.modules.storage.devicetree.model").origin
code = open(path, encoding="utf-8").read()
assert "    def _mark_protected_device(self, device, include_subtree=False):\n" in code, "the installer has changed"
code += '''

def _started_from_the_disk():
    with open("/proc/cmdline") as f:
        return "protos.setup=1" in f.read().split()


if _started_from_the_disk():
    _mark_with_disk = InstallerStorage._mark_protected_device

    def _mark_only_the_partition(self, device, include_subtree=False):
        _mark_with_disk(self, device, include_subtree and getattr(device, "type", "") != "partition")

    InstallerStorage._mark_protected_device = _mark_only_the_partition
'''
open(path, "w", encoding="utf-8").write(code)
py_compile.compile(path, doraise=True)
print("the installer can use the disk that it is on")
