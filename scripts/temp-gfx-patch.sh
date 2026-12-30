exec > /dev/ttyS0 2>&1 < /dev/null; export SYSTEMD_PAGER=cat PAGER=cat
echo "@@ patch"; ls /sys/module | grep -i nv
cat > /tmp/gfx <<'EOG'
#!/usr/bin/bash
# Every program that draws tries all graphics drivers that are listed in the system. Two of them must
# not be tried on every PC, so they are taken off the list before the desktop starts:
#
# - NVIDIA's driver, where it does not run (no NVIDIA card, or one that uses nouveau). A program loads it,
#   finds no card and drops it again. If it starts another program in that moment, it crashes: the Store
#   did, about once in 200 first starts. It also costs time and memory on every start.
# - Mesa's software Vulkan on a processor without F16C (most from before 2013). It lacks something the
#   desktop needs there, and its programs crash as they start. Without it they draw with OpenGL.
#
# A setting (VK_LOADER_DRIVERS_DISABLE) does not help: COSMIC's programs replace it with their own.
set -e
leave_out=()
[[ -d /sys/module/nvidia ]] || leave_out+=('*nvidia*')
grep -qw f16c /proc/cpuinfo || leave_out+=('lvp_icd.*')
[[ ${#leave_out[@]} -gt 0 ]] || exit 0

for list in /usr/share/vulkan/icd.d /usr/share/glvnd/egl_vendor.d; do
  [[ -d $list ]] || continue
  copy=/run/ultima-graphics/$(basename "$list")
  mkdir -p "$copy"
  cp -a "$list/." "$copy/"
  for name in "${leave_out[@]}"; do find "$copy" -maxdepth 1 -name "$name" -delete; done
  chcon --reference="$list" "$copy" 2>/dev/null || true
  mount --bind -o ro "$copy" "$list"
  echo "$list: $(ls "$copy" | tr '\n' ' ')"
done
EOG
time bash /tmp/gfx; ls -Z /usr/share/vulkan/icd.d /usr/share/glvnd/egl_vendor.d
