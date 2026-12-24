python3 - <<'P'
p="/usr/share/anaconda/interactive-defaults.ks"; s=open(p).read()
i=s.index("usermod"); j=s.index("%end",i)
open(p,"w").write(s[:j]+"setfiles /etc/selinux/targeted/contexts/files/file_contexts /etc /var/home\n"+s[j:])
P
tail -20 /usr/share/anaconda/interactive-defaults.ks
