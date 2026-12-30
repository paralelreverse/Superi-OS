#!/bin/bash
# web.sh <image dir> [name=app.apk ...]: put the web version together in web/www. All that is there then has to go onto the server, the texts and the source code as well.
set -e
cd "$(dirname "$0")/.."; I=$1; shift
bash tools/licences.sh "$I" web/www; python3 -B tools/mkimage.py --world "$I"
D=$(mktemp -d); mkdir -p $D/apps; A=()
for a in "$@"; do ln -s "$(realpath "${a#*=}")" "$D/apps/${a%%=*}.apk"; A+=(--app "$D/apps/${a%%=*}.apk"); done
# let a development build look into the apps once: that also makes the class index
${BIN:-target/quick/tinydroid} --sys "$I" --data $D/root --log 6 "${A[@]}" --script "wait 4000"
X=$(ls -S $D/root/data/cache/classes-*.idx | head -1)
rm -f web/www/*.pack
python3 -I tools/mkpack.py "$I" target/tinydroid.dex "$X" web/www --known $D/root/data/system/apps "$@"
cargo build --release -p tinydroid-web --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/tinydroid_web.wasm web/www/tinydroid.wasm; cp LICENSE web/www/LICENSE.txt; cp "$I/NOTICE.txt" web/www/NOTICE-android.txt
# NOTICE says which apps are in it. Many are under the GPL, which wants to know where the source code of this very version is: F-Droid keeps it beside each app.
python3 -I - $D/root/data/system/apps web/www/NOTICE.txt "$@" <<'P'
import sys, urllib.request
known, out, *apps = sys.argv[1:]; r = []
def there(u):
    try: return urllib.request.urlopen(urllib.request.Request(u, method='HEAD')).status == 200
    except OSError: return False
for a in apps:
    n = a.split('=')[0]; _, pkg, label, _, version, more = open(f'{known}/data-app-{n}.apk.txt', encoding='utf-8').read().split('\n')[:6]; code = more.split()[0]
    at = [u for u in (f'https://f-droid.org/{p}/{pkg}_{code}_src.tar.gz' for p in ('repo', 'archive')) if there(u)]
    r.append(f'  {label} {version}, in app-{n}.pack\n' + (f'      Licence: see https://f-droid.org/packages/{pkg}\n      Source code: {at[0]}\n' if at else f'      {pkg}, version code {code}\n'))
    if not at: print(f'{label} {version}: F-Droid does not have its source code. Write into {out} where it is, and its licence.')
s = open('NOTICE', encoding='utf-8').read(); assert s.count('\n  None.\n') == 1
open(out, 'w', encoding='utf-8').write(s.replace('  None.\n', '\n'.join(r)) if r else s)
P
rm -rf $D; ls -la web/www
