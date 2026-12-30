#!/bin/bash
# limit.sh <MiB> <command...>: run with a hard memory limit that includes page cache.
MB=$1; shift
P=/sys/fs/cgroup/memory$(grep ':memory:' /proc/self/cgroup | cut -d: -f3); P=${P%/tinydroid}
G=$P/tinydroid
mkdir -p $G; echo $((MB<<20)) > $G/memory.limit_in_bytes || exit 1
# files that other processes have read already would not be charged to the group
python3 -I - "$@" <<'P'
import os, sys
top = set()
for a in sys.argv[1:]:
    if os.path.exists(a):
        top.add(os.path.realpath(a))
        for n in ('image', 'storage'):
            for up in ('.', '../..'):
                d = os.path.join(os.path.dirname(os.path.realpath(a)), up, n)
                if os.path.isdir(d): top.add(os.path.realpath(d))
for d in top:
    for f in [d] if os.path.isfile(d) else [os.path.join(r, f) for r, _, ff in os.walk(d) for f in ff]:
        try: h = os.open(f, os.O_RDONLY); os.fsync(h); os.posix_fadvise(h, 0, 0, os.POSIX_FADV_DONTNEED); os.close(h)
        except OSError: pass
P
echo 0 > $G/memory.max_usage_in_bytes 2>/dev/null
bash -c "echo \$\$ > $G/cgroup.procs; exec \"\$@\"" _ "$@"
R=$?
echo "limit $MB MiB: exit $R, peak charged $(( $(cat $G/memory.max_usage_in_bytes) >> 20 )) MiB, limit hit $(cat $G/memory.failcnt) times, $(grep -E '^total_(rss|cache|workingset_refault_file|pgmajfault) ' $G/memory.stat | tr '\n' ' ')"
echo 0 > $G/memory.failcnt
