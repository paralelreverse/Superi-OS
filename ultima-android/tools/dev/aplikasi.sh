#!/bin/bash
# aplikasi.sh <group> [folder]: open-source apps from f-droid.org to try things with, as <package>.apk in ~/aplikasi/<group>. What is there stays; to get a new version, delete it.
# 1: feeds and news, 2: sound and video, 3: small tools, 4: big ones and other toolkits, 5: more of what people talk, look and listen with, 6: games and much native code
case ${1:?which group: 1 to 6} in
1) l="com.capyreader.app com.fsck.k9 com.jerboa com.keylesspalace.tusky com.nononsenseapps.feeder de.freehamburger eu.toldi.infinityforlemmy me.ash.reader org.joinmastodon.android org.wikipedia";;
2) l="com.brouken.player com.github.andreyasadchy.xtra com.github.ashutoshgngwr.noice com.github.libretube com.zionhuang.music de.danoeh.antennapod is.xyz.mpv net.programmierecke.radiodroid2 org.courville.nova org.framasoft.peertube org.jellyfin.mobile org.oxycblt.auxio org.schabi.newpipe org.videolan.vlc";;
3) l="com.beemdevelopment.aegis com.looker.droidify de.markusfisch.android.binaryeye org.billthefarmer.editor org.breezyweather org.fossify.calendar org.fossify.clock org.fossify.contacts org.fossify.filemanager org.fossify.gallery org.fossify.messages org.fossify.notes org.isoron.uhabits org.kde.kdeconnect_tp org.tasks";;
4) l="app.organicmaps com.ichi2.anki com.kunzisoft.keepass.libre com.standardnotes dev.imranr.obtainium.fdroid eu.faircode.email im.vector.app io.github.muntashirakon.AppManager net.thunderbird.android org.fdroid.fdroid org.localsend.localsend_app org.mian.gitnex org.sufficientlysecure.keychain";;
5) l="chat.simplex.app com.adilhanney.saber com.artifex.mupdf.viewer.app com.b44t.messenger com.foobnix.pro.pdf.reader com.nextcloud.talk2 com.zulipmobile cx.ring deckers.thibault.aves.libre eu.siacs.conversations io.element.android.x org.koreader.launcher.fdroid org.pixeldroid.app";;
6) l="com.retroarch com.serwylo.lexica com.shatteredpixel.shatteredpixeldungeon com.unciv.app io.anuke.mindustry name.boyle.chris.sgtpuzzles net.minetest.minetest org.openttd.fdroid org.ppsspp.ppsspp org.secuso.privacyfriendlysudoku";;
*) sed -n 2,3p "$0"; exit 2;;
esac
D=${2:-$HOME/aplikasi/$1}; mkdir -p "$D"; F=https://f-droid.org; H=$(cd "$(dirname "$0")" && pwd); bad=0
for p in $l; do
  [ -f "$D/$p.apk" ] && continue
  # an app may have a package for each kind of processor, all of them with the same name of the version: wanted is the one for arm64, or one without native code
  for v in $(curl -fsL --retry 3 $F/api/v1/packages/$p | python3 -I -c 'import json, sys; j = json.load(sys.stdin); v = j["packages"]; n = next(x["versionName"] for x in v if x["versionCode"] == j["suggestedVersionCode"]); print(*[x["versionCode"] for x in v if x["versionName"] == n])'); do
    n=$(python3 -I "$H/zipget.py" $F/repo/${p}_$v.apk 2> /dev/null) || continue
    grep -q '^lib/arm64-v8a/' <<< "$n" || ! grep -q '^lib/' <<< "$n" || continue
    echo "$p $v"; curl -fsL --retry 3 -o "$D/$p.part" $F/repo/${p}_$v.apk && mv "$D/$p.part" "$D/$p.apk" && break
  done
  [ -f "$D/$p.apk" ] || { echo "$p: no package for arm64 found"; bad=1; }
done
ls -laS "$D"; exit $bad
