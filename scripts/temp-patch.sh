#!/bin/bash
exec > /dev/ttyS0 2>&1; set -x
mkdir -p /etc/systemd/system; cat > /run/ultima-old-processor <<'X'
#!/usr/bin/bash
# The desktop draws with Vulkan, on a PC without a driver for it with Mesa's software Vulkan. On a
# processor without F16C (most from before 2013) that lacks something the desktop needs, and its
# programs crash as they start. Without the software driver they draw with OpenGL, which works.
# A setting (VK_LOADER_DRIVERS_DISABLE) does not help: COSMIC's programs replace it with their own.
set -e
drivers=/usr/share/vulkan/icd.d
mkdir -p /run/ultima-vulkan
cp -a "$drivers/." /run/ultima-vulkan/
rm -f /run/ultima-vulkan/lvp_icd.*
chcon --reference="$drivers" /run/ultima-vulkan 2>/dev/null || true
mount --bind -o ro /run/ultima-vulkan "$drivers"
X
chmod +x /run/ultima-old-processor
sed 's#/usr/libexec/ultima/#/run/#' > /etc/systemd/system/ultima-old-processor.service <<'X'
[Unit]
Description=Leave out the software Vulkan driver that old processors cannot run
ConditionCPUFeature=!f16c
RequiresMountsFor=/usr/share/vulkan/icd.d /run
Before=display-manager.service greetd.service cosmic-greeter.service

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/libexec/ultima/ultima-old-processor

[Install]
WantedBy=graphical.target
X
systemctl daemon-reload; systemctl start ultima-old-processor.service; systemctl status --no-pager ultima-old-processor.service; ls /usr/share/vulkan/icd.d; findmnt /usr/share/vulkan/icd.d
