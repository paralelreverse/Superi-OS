// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.pm.PackageParser;
import android.os.SystemClock;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.zip.*;

import static tinydroid.Sys.tr;

/**
 * Apps in several parts. Installed they are a folder /data/app/<package> with base.apk and split_<name>.apk, which the
 * framework reads by itself. They come as archives (.xapk, .apks, .apkm, or a .zip with APKs in it) of up to many
 * gigabytes: the parts that this device needs are copied out piece by piece, the data of games (OBB) goes to its place.
 */
public final class Bundles {
    static final File IN = new File("/data/app"), OBB = new File(Store.ROOT, "Android/obb");

    // ---- installed: one file, or a folder ----
    /** The APK with the manifest of the app */
    public static String base(String app) { return one(app) ? app : app + "/base.apk"; }
    private static boolean one(String app) { return app.endsWith(".apk") || !new File(app).isDirectory(); }
    /** All APKs of an app, the main one first */
    public static String[] parts(String app) {
        if (one(app)) return new String[] { app };
        ArrayList<String> l = new ArrayList<>();
        String[] n = new File(app).list();
        if (n != null) { Arrays.sort(n); for (String s : n) if (s.endsWith(".apk") && !s.equals("base.apk")) l.add(app + "/" + s); }
        l.add(0, base(app));
        return l.toArray(new String[0]);
    }
    static long size(String app) { long n = 0; for (String s : parts(app)) n += new File(s).length(); return n; }
    static boolean fits(String app) { return Sys.fits(String.join(":", parts(app))); }

    // ---- archives ----
    /** Is this the name of an archive with an app in it? A .zip can be one, too: `holds` knows. */
    public static boolean named(String n) { n = n.toLowerCase(Locale.ROOT); return n.endsWith(".xapk") || n.endsWith(".apks") || n.endsWith(".apkm") || n.endsWith(".zip"); }
    /** Are there apps in this archive? (An APK is an archive as well, but it is an app.) */
    public static boolean holds(File f) {
        try (RandomAccessFile z = new RandomAccessFile(f, "r")) { boolean apk = false; for (Item i : list(z)) { if (i.name.equals("AndroidManifest.xml")) return false; apk |= i.apk(); } return apk; } catch (IOException e) { return false; }
    }
    private static final class Item {
        String name; int flags, method, crc; long at, packed, size;
        boolean apk() { return name.toLowerCase(Locale.ROOT).endsWith(".apk"); }
        boolean obb() { return name.toLowerCase(Locale.ROOT).endsWith(".obb"); }
        String last() { return name.substring(name.lastIndexOf('/') + 1); }
    }
    private static int u16(byte[] b, int o) { return b[o] & 255 | (b[o + 1] & 255) << 8; }
    private static int i32(byte[] b, int o) { return u16(b, o) | u16(b, o + 2) << 16; }
    private static long u32(byte[] b, int o) { return i32(b, o) & 0xffffffffL; }
    private static long i64(byte[] b, int o) { return u32(b, o) | (long) i32(b, o + 4) << 32; }
    private static final long BIG = 0xffffffffL;
    /** What the directory of an archive says. The reader of the runtime maps whole files and stops at 4 GB, this one does neither. */
    private static List<Item> list(RandomAccessFile f) throws IOException {
        long len = f.length();
        byte[] b = new byte[(int) Math.min(len, 65535 + 22 + 20)];
        f.seek(len - b.length); f.readFully(b);
        int e = b.length - 22;
        while (e >= 0 && i32(b, e) != 0x06054b50) e--;
        if (e < 0) throw new Fault("The file is incomplete, or it is not an app package.");
        long size = u32(b, e + 12), at = u32(b, e + 16);
        if (e >= 20 && i32(b, e - 20) == 0x07064b50) {
            byte[] z = new byte[56];
            f.seek(i64(b, e - 12)); f.readFully(z);
            if (i32(z, 0) == 0x06064b50) { size = i64(z, 40); at = i64(z, 48); }
        }
        if (size < 0 || size > 32 << 20 || at < 0 || at + size > len) throw new Fault("The list of its contents is damaged.");
        byte[] d = new byte[(int) size];
        f.seek(at); f.readFully(d);
        ArrayList<Item> l = new ArrayList<>();
        for (int o = 0; o + 46 <= d.length && i32(d, o) == 0x02014b50; ) {
            int n = u16(d, o + 28), x = o + 46 + n, end = x + u16(d, o + 30);
            if (end > d.length) throw new Fault("The list of its contents is damaged.");
            Item i = new Item();
            i.name = new String(d, o + 46, n, StandardCharsets.UTF_8);
            i.flags = u16(d, o + 8); i.method = u16(d, o + 10); i.crc = i32(d, o + 16); i.packed = u32(d, o + 20); i.size = u32(d, o + 24); i.at = u32(d, o + 42);
            // numbers that do not fit into 32 bits follow in a field of their own
            for (; x + 4 <= end; x += 4 + u16(d, x + 2)) if (u16(d, x) == 1) {
                int y = x + 4;
                if (i.size == BIG && y + 8 <= end) { i.size = i64(d, y); y += 8; }
                if (i.packed == BIG && y + 8 <= end) { i.packed = i64(d, y); y += 8; }
                if (i.at == BIG && y + 8 <= end) i.at = i64(d, y);
            }
            if (!i.name.endsWith("/")) l.add(i);
            o = end + u16(d, o + 32);
        }
        return l;
    }
    /** Says how far it is, if it takes longer. */
    private static final class Meter {
        final String what; final long all; long done, told = SystemClock.uptimeMillis();
        /** `what`: the name of the package, or null for the data of a game */
        Meter(String what, long all) { this.what = what; this.all = all; }
        void add(int n) { done += n; long t = SystemClock.uptimeMillis(); if (t - told > 900) { told = t; long p = done * 100 / Math.max(all, 1); Sys.host("toast 2000 " + (what == null ? tr("Installing game data: {0}%", p) : tr("Installing {0}: {1}%", what, p))); } }
    }
    /** Copies one file out of an archive. */
    private static void out(RandomAccessFile f, Item i, File to, Meter m) throws IOException {
        byte[] b = new byte[256 << 10], q = null;
        f.seek(i.at); f.readFully(b, 0, 30);
        if (i32(b, 0) != 0x04034b50 || (i.flags & 1) != 0 || i.method != 0 && i.method != 8) throw new Fault("{0} can't be read from the package.", i.last());
        f.seek(i.at + 30 + u16(b, 26) + u16(b, 28));
        to.getParentFile().mkdirs();
        CRC32 c = new CRC32();
        long left = i.packed;
        Inflater z = i.method == 0 ? null : new Inflater(true);
        try (FileOutputStream o = new FileOutputStream(to)) {
            if (z != null) q = new byte[256 << 10];
            while (z == null ? left > 0 : !z.finished()) {
                int n = 0;
                if (z == null || z.needsInput()) {
                    n = (int) Math.min(left, b.length);
                    if (n > 0 && (n = f.read(b, 0, n)) <= 0) throw new Fault("The package ends too early.");
                    left -= n; m.add(n);
                }
                // the inflater wants to see one byte more than there is
                if (z != null) { if (z.needsInput()) z.setInput(b, 0, Math.max(n, 1)); n = z.inflate(q); if (n == 0 && z.needsInput() && left < 0) throw new Fault("The package ends too early."); if (left == 0 && n == 0) left = -1; }
                byte[] r = z == null ? b : q;
                o.write(r, 0, n); c.update(r, 0, n);
            }
        } catch (DataFormatException e) { throw new Fault("{0} is damaged.", i.last()); } finally { if (z != null) z.end(); }
        if ((int) c.getValue() != i.crc) throw new Fault("{0} is damaged.", i.last());
    }

    // ---- which parts ----
    private static final List<String> CPUS = Arrays.asList("arm64_v8a", "armeabi_v7a", "armeabi", "x86", "x86_64", "mips", "mips64", "riscv64");
    private static final List<String> DPIS = Arrays.asList("ldpi", "mdpi", "tvdpi", "hdpi", "xhdpi", "xxhdpi", "xxxhdpi");
    private static final int[] DPI = { 120, 160, 213, 240, 320, 480, 640 };
    /** Formats of textures, the best for us first */
    private static final List<String> TEX = Arrays.asList("etc2", "astc", "etc1_rgb8", "s3tc", "dxt1", "pvrtc", "atc", "latc", "3dc", "paletted");
    /** What a part is for: {module, one of the words above or a language}, or null if everybody needs it. */
    static String[] kind(String name) {
        String n = name.substring(name.lastIndexOf('/') + 1).toLowerCase(Locale.ROOT);
        n = n.substring(0, n.length() - 4);
        int i = n.lastIndexOf("config.");
        // bundletool writes base-xhdpi.apk, with a number behind it if there are several kinds of the same for newer systems
        if (i < 0) { i = n.lastIndexOf('-'); if (i < 0 || !name.startsWith("splits/")) return null; String k = n.substring(i + 1).replaceAll("_\\d+$", ""); return k.equals("master") ? null : new String[] { n.substring(0, i), k }; }
        return new String[] { n.substring(0, i), n.substring(i + 7) };
    }
    private static int worth(String k) {
        int i = CPUS.indexOf(k);
        if (i >= 0) return i == 0 ? 1 : 0;
        i = DPIS.indexOf(k);
        // pictures that are too big can be made smaller, the other way round it is ugly
        if (i >= 0) { int d = Sys.display()[2]; return DPI[i] >= d ? 2000 - (DPI[i] - d) : 1000 - (d - DPI[i]); }
        i = TEX.indexOf(k);
        if (i >= 0) return 100 - i;
        String l = k.replaceAll("[_-].*", ""), me = Locale.getDefault().getLanguage();
        if (l.length() > 3) return 1;
        return l.equals("en") || l.equals(me) || l.equals("in") && me.equals("id") || l.equals("id") && me.equals("in") || l.equals("iw") && me.equals("he") ? 1 : 0;
    }
    /** For the processor, the screen and the languages of this device */
    private static List<Item> choose(List<Item> all) throws IOException {
        boolean set = false, cpu = false, mine = false;
        for (Item i : all) if (i.apk()) set |= i.name.startsWith("splits/");
        LinkedHashMap<String, Item> r = new LinkedHashMap<>();
        HashMap<String, Integer> best = new HashMap<>();
        for (Item i : all) {
            // standalones/ are for old systems, instant/ for apps that nobody installs
            if (!i.apk() || set && !i.name.startsWith("splits/")) continue;
            String[] k = kind(i.name);
            String key;
            int w = 1;
            if (k == null) key = set ? i.name.replaceAll("_\\d+\\.apk$", ".apk") : i.name;
            else {
                w = worth(k[1]);
                if (CPUS.contains(k[1])) { cpu = true; mine |= w > 0; key = "cpu"; } else key = DPIS.contains(k[1]) ? "dpi" : TEX.contains(k[1]) ? "tex" : k[1];
                key = k[0] + "/" + key;
                if (w == 0) continue;
            }
            // of two that are alike the later one is for newer systems
            if (best.getOrDefault(key, 0) <= w) { best.put(key, w); r.put(key, i); }
        }
        if (r.isEmpty()) throw new Fault("There is no app in it.");
        if (cpu && !mine) throw new Fault("This app only has code for other processors, not for arm64-v8a.");
        return new ArrayList<>(r.values());
    }

    // ---- taking them ----
    /** Copies the parts that we need into a folder. What comes back is that folder, or the only APK there was. */
    static File take(File archive, File dir) throws IOException {
        try (RandomAccessFile z = new RandomAccessFile(archive, "r")) {
            List<Item> all = list(z), l = choose(all);
            long n = 0, more = 0;
            for (Item i : l) n += i.size;
            for (Item i : all) if (i.obb()) more += i.size;
            Apps.rm(dir); dir.mkdirs();
            long room = dir.getUsableSpace();
            if (room < n + more + (32 << 20)) throw new Fault("There isn't enough storage space: {0} needed, {1} free.", Store.size(n + more), Store.size(room));
            Meter m = new Meter(archive.getName(), n);
            int k = 0;
            for (Item i : l) out(z, i, new File(dir, k++ + ".apk"), m);
            return order(dir);
        }
    }
    /** The data of a game goes where the app looks for it. */
    static void rest(File archive, String pkg) throws IOException {
        try (RandomAccessFile z = new RandomAccessFile(archive, "r")) {
            long n = 0;
            List<Item> l = new ArrayList<>();
            for (Item i : list(z)) if (i.obb()) { l.add(i); n += i.size; }
            Meter m = new Meter(null, n);
            for (Item i : l) { File to = new File(new File(OBB, pkg), Store.clean(i.last())); if (to.length() != i.size) out(z, i, to, m); }
        }
    }
    /** Gives the parts of one app their names, after what their manifests say. The message of the exception is the one of Android's package installer. */
    static File order(File dir) throws IOException {
        File[] l = dir.listFiles();
        PackageParser.ApkLite b = null;
        ArrayList<PackageParser.ApkLite> all = new ArrayList<>();
        if (l != null) for (File f : l) {
            String n = f.getName();
            if (n.endsWith(".dm") || n.endsWith(".idsig")) { f.delete(); continue; }
            PackageParser.ApkLite a;
            try { a = PackageParser.parseApkLite(f, 0); } catch (PackageParser.PackageParserException e) { throw new IOException(e.error == -100 || e.error == 0 ? "INSTALL_PARSE_FAILED_NOT_APK: " + n : android.content.pm.PackageManager.installStatusToString(e.error, String.valueOf(e.getMessage()))); }
            all.add(a);
            if (a.splitName == null) { if (b != null) throw new IOException("INSTALL_FAILED_INVALID_APK: Split null was defined multiple times"); b = a; }
        }
        if (b == null) throw new IOException("INSTALL_FAILED_INVALID_APK: Missing existing base package");
        for (PackageParser.ApkLite a : all) {
            if (!a.packageName.equals(b.packageName)) throw new IOException("INSTALL_FAILED_INVALID_APK: " + a.splitName + " package " + a.packageName + " inconsistent with " + b.packageName);
            if (a.versionCode != b.versionCode) throw new IOException("INSTALL_FAILED_INVALID_APK: " + a.splitName + " version code " + a.versionCode + " inconsistent with " + b.versionCode);
        }
        if (all.size() == 1 && b.isSplitRequired) throw new IOException("INSTALL_FAILED_MISSING_SPLIT: Missing split for " + b.packageName);
        for (PackageParser.ApkLite a : all) {
            File to = new File(dir, a.splitName == null ? "base.apk" : "split_" + Store.clean(a.splitName) + ".apk"), from = new File(a.codePath);
            if (!from.getName().equals(to.getName()) && !from.renameTo(to)) throw new IOException("INSTALL_FAILED_INTERNAL_ERROR: cannot rename " + from.getName());
        }
        return all.size() == 1 ? new File(dir, "base.apk") : dir;
    }
    /** Why something cannot be installed: `getMessage` is for the log, `getLocalizedMessage` for people. */
    private static final class Fault extends IOException {
        private final String said;
        Fault(String en, Object... with) { super(Sys.en(en, with)); said = tr(en, with); }
        @Override public String getLocalizedMessage() { return said; }
    }
    /** What went wrong, for people: also what Android says about it */
    public static String plain(IOException e) {
        String s = String.valueOf(e.getLocalizedMessage());
        return s.startsWith("INSTALL_FAILED_MISSING_SPLIT") ? tr("This is only a part of the app. Use the whole package (.xapk, .apks, .apkm).") : s.startsWith("INSTALL_") ? tr("The package is incomplete or damaged.") : s;
    }
    /** Installs what is in an archive and returns the path of the app; the message of the exception says why it cannot. */
    public static String unpack(File archive) throws IOException { synchronized (IN) {
        String[] old = IN.list();
        if (old != null) for (String s : old) if (s.startsWith(".parts")) Apps.rm(new File(IN, s));
        File dir = new File(IN, ".parts" + System.currentTimeMillis());
        try {
            File app = take(archive, dir);
            String pkg = new PackageParser().parsePackage(app, 0).packageName;
            Apps.App a = Apps.find(pkg);
            if (!fits(app.getPath())) throw new Fault("This app only has code for other processors, not for arm64-v8a.");
            if (a != null && Apps.other(app.getPath(), a)) throw new Fault("Its signature doesn't match the {0} that is already installed.", a.label);
            rest(archive, pkg);
            a = Apps.place(app, pkg, null);
            if (a == null) throw new Fault("The storage may be full.");
            return a.file;
        } catch (PackageParser.PackageParserException e) { android.util.Log.w("tinydroid", "not an app: " + e); throw new Fault("The package is incomplete or damaged."); } finally { Apps.rm(dir); }
    } }

    // ---- archives that lie among the apps: brought by the window, the command line or somebody who put them there ----
    /** The one that was opened, and those that were tried in this process */
    static String wanted;
    static final Set<String> tried = new HashSet<>();
    static Apps.App arrived(String file) {
        File f = new File(file);
        tried.add(file);
        try {
            String to = unpack(f);
            if (file.equals(wanted)) new android.os.Handler(android.os.Looper.getMainLooper()).post(() -> Atm.get().leave("open " + to));
            return Apps.load(new File(to));
        } catch (IOException e) { android.util.Log.w("tinydroid", "not installed: " + file + ": " + e.getMessage()); Sys.host("toast 7000 " + tr("Not installed. {0}", plain(e))); return null; }
        // it was a copy for us, unless it is there for this run only
        finally { if (!Apps.lent(f)) f.delete(); }
    }
}
