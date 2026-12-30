#!/bin/bash
# prof.sh <binary> [lines]: names for /tmp/gl/prof.pcs
sort /tmp/gl/prof.pcs | uniq -c | sort -rn > /tmp/gl/prof.cnt
awk '{print $2}' /tmp/gl/prof.cnt | addr2line -e $1 -s | awk '{print $1}' > /tmp/gl/prof.lin
paste <(awk '{print $1}' /tmp/gl/prof.cnt) /tmp/gl/prof.lin | awk '{n[$2]+=$1; t+=$1} END {for (k in n) printf "%6.2f%% %s\n", n[k]*100/t, k}' | sort -rn | head -${2:-40}
