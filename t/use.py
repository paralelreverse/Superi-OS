def show(title, cmd, as_user=False):
    say("##", title)
    if as_user:
        c, o, e = user("bash", "-c", cmd); say((o + "\n" + e)[:6000])
    else:
        say(subprocess.run(["bash", "-c", cmd], capture_output=True, text=True).stdout[:6000])
P = "busctl --user introspect org.freedesktop.portal.Desktop /org/freedesktop/portal/desktop | grep interface"
show("packages", "rpm -qa | grep -iE 'portal|cosmic' | sort; ls /usr/share/xdg-desktop-portal /usr/share/xdg-desktop-portal/portals /etc/xdg/xdg-desktop-portal; head -20 /usr/share/xdg-desktop-portal/*portals.conf")
show("environment", "systemctl --user show-environment | grep -E 'XDG|WAYLAND|DISPLAY'", True)
show("portal service", "systemctl --user status 'xdg-desktop-portal*' --no-pager -l", True)
show("interfaces", P, True)
show("journal", "journalctl -b --no-pager -o short-monotonic | grep -iE 'portal|cosmic-session|graphical-session|Reached target|ultima-.*Start|Started.*[Pp]rotOS' | tail -120")
show("its environment", "tr '\\0' '\\n' < /proc/$(pgrep -f 'libexec/xdg-desktop-portal$' | head -1)/environ | grep -E 'XDG|WAYL|DISPLAY'")
show("after a restart", "systemctl --user restart xdg-desktop-portal-cosmic; systemctl --user restart xdg-desktop-portal; sleep 3; " + P, True)
close(try_out("screenshot-again", "cosmic-screenshot", seconds=15))
show("after", "ls -l ~/Pictures ~/Pictures/*", True)
show("missing pictures", r'''for i in $(cat /home/liveuser/used.txt 2>/dev/null); do find /usr/share/icons /usr/share/pixmaps -name "$i.svg" | grep -q . || echo "NO ICON $i"; done; find /usr/share/icons -name "drive-harddisk-symbolic.svg" -o -name "network-firewall-symbolic.svg"''')
show("crash reasons and time setting", "ls -R ~/.config/cosmic | grep -i time; date; locale; localectl", True)
show("viewers", "grep -l 'application/pdf\\|image/png' /usr/share/applications/*.desktop; rpm -qa | grep -iE 'calculator|evince|papers|okular|loupe|gwenview|eog|libreoffice|reader|viewer'")
