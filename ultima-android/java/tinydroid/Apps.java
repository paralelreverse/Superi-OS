package tinydroid;

import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.*;
import android.content.res.*;
import android.graphics.*;
import android.graphics.drawable.*;
import android.util.DisplayMetrics;
import java.io.*;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;

import static tinydroid.Sys.tr;

/**
 * What is installed. An APK is opened once, when it is first seen; from then on
 * a few hundred bytes of text and one small picture answer for it, however big
 * the app is.
 */
public final class Apps {
    public static final class App {
        public String file, pkg, label, main, version;
        public int code, target, icon, theme;
        public long size, time;
        public boolean home, system;
        /** Is its name in the language of the device? It may have been looked into when that was another one. */
        public boolean named;
        /** Memory in KiB the app used when it was last left, 0 if unknown. */
        public int ram() { try { return Integer.parseInt(read(new File(DIR, key(file) + ".ram")).trim()); } catch (Exception e) { return 0; } }
        public Bitmap icon() { return BitmapFactory.decodeFile(known(file, ".png").getPath()); }
        public boolean saved() { return state(pkg).exists(); }
    }
    static final File DIR = new File("/data/system/apps");
    /** Counts what comes and goes, for a home screen that is there meanwhile */
    public static int turn;
    /** Apps that come with the system were looked into when the image was made. */
    static final File BUILTIN = new File("/system/etc/apps");
    static File known(String file, String ext) { File f = new File(DIR, key(file) + ext); return f.exists() || !file.startsWith("/system/") ? f : new File(BUILTIN, key(file) + ext); }
    static final int ICON = 56;
    static String key(String file) { return file.substring(1).replace('/', '-'); }
    static File state(String pkg) { return new File("/data/system/state", pkg); }

    static String read(File f) throws IOException {
        try (FileInputStream i = new FileInputStream(f)) { byte[] b = new byte[(int) f.length()]; int n = 0, k; while (n < b.length && (k = i.read(b, n, b.length - n)) > 0) n += k; return new String(b, 0, n, "UTF-8"); }
    }
    static void write(File f, byte[] b) {
        f.getParentFile().mkdirs();
        // somebody may read it meanwhile, or this process may end: it is there completely, or as it was. (Windows does not replace a file that somebody has open)
        File n = new File(f.getPath() + "." + android.os.Process.myTid() + "~");
        try { try (FileOutputStream o = new FileOutputStream(n)) { o.write(b); } if (!n.renameTo(f)) try (FileOutputStream o = new FileOutputStream(f)) { o.write(b); } } catch (IOException e) { android.util.Log.w("tinydroid", "write " + f, e); } finally { n.delete(); }
    }
    /** APK files and folders of those that belong together, whether anything is known about them or not. */
    static List<File> files() {
        ArrayList<File> l = new ArrayList<>();
        for (String d : new String[] { "/system/app", "/data/app" }) { File[] f = new File(d).listFiles(); if (f != null) for (File x : f) if (x.getName().endsWith(".apk") || !x.getName().startsWith(".") && new File(x, "base.apk").exists()) l.add(x); }
        return l;
    }
    /** Is this file there for this run only? */
    static boolean lent(File f) { return Arrays.asList(android.os.SystemProperties.get("tinydroid.lent").split("/")).contains(f.getName()); }
    /** The languages of the device, in which an app was asked for its name */
    public static String tongues() { return android.os.SystemProperties.get("tinydroid.locales"); }
    static App load(File f) {
        try {
            String[] s = read(known(f.getPath(), ".txt")).split("\n", -1);
            App a = new App();
            long size = Bundles.size(f.getPath());
            if (!s[0].equals("2 " + size)) return null;
            a.file = f.getPath(); a.pkg = s[1]; a.label = s[2]; a.main = s[3]; a.version = s[4];
            String[] n = s[5].split(" ");
            a.code = Integer.parseInt(n[0]); a.target = Integer.parseInt(n[1]); a.icon = Integer.parseInt(n[2]); a.theme = Integer.parseInt(n[3]); a.home = n[4].equals("1");
            a.size = size; a.time = f.lastModified(); a.system = a.file.startsWith("/system/"); a.named = a.system || n.length > 5 && n[5].equals(tongues());
            return a;
        } catch (Exception e) { return null; }
    }
    /** Apps that are known already. */
    public static List<App> list() { ArrayList<App> l = new ArrayList<>(); for (File f : files()) { App a = load(f); if (a != null) l.add(a); } return l; }
    /** Files nobody has looked into yet. */
    public static List<String> fresh() {
        ArrayList<String> l = new ArrayList<>();
        for (File f : files()) if (load(f) == null) l.add(f.getPath());
        String[] n = Bundles.IN.list();
        if (n != null) for (String s : n) { String f = Bundles.IN + "/" + s; if (!s.startsWith(".") && Bundles.named(s) && !Bundles.tried.contains(f)) l.add(f.equals(Bundles.wanted) ? 0 : l.size(), f); }
        return l;
    }
    static App find(String pkg) { for (App a : list()) if (a.pkg.equals(pkg)) return a; return null; }

    // ---- what apps take from each other ----
    static final class Door { App app; String name, label; }
    /** The filters for things that are sent or opened lie next to what else is known about an app, read when somebody shares. */
    private static void doors(String file, PackageParser.Package p) {
        android.os.Parcel q = android.os.Parcel.obtain();
        ArrayList<Object[]> l = new ArrayList<>();
        for (PackageParser.Activity x : p.activities) for (IntentFilter i : x.intents) if (x.info.enabled && i.hasCategory(Intent.CATEGORY_DEFAULT) && (i.hasAction(Intent.ACTION_SEND) || i.hasAction(Intent.ACTION_SEND_MULTIPLE) || i.hasAction(Intent.ACTION_EDIT) || i.hasAction(Intent.ACTION_VIEW) && (i.countDataSchemes() == 0 || i.hasDataScheme("content") || i.hasDataScheme("file")))) l.add(new Object[] { x, i });
        q.writeInt(l.size());
        for (Object[] o : l) { PackageParser.Activity x = (PackageParser.Activity) o[0]; q.writeString(x.info.name); q.writeString(x.info.nonLocalizedLabel == null ? "" : x.info.nonLocalizedLabel.toString()); ((IntentFilter) o[1]).writeToParcel(q, 0); }
        write(new File(DIR, key(file) + ".act"), q.marshall());
        q.recycle();
    }
    /** Components of other apps that take this; `name` is what the data is called. */
    static List<Door> doors(Intent i, String type, String name) {
        ArrayList<Door> l = new ArrayList<>();
        String act = String.valueOf(i.getAction());
        android.net.Uri u = act.startsWith(Intent.ACTION_SEND) ? null : android.net.Uri.parse("content://" + Store.DOCS + "/document/primary%3A" + android.net.Uri.encode(name));
        for (App a : list()) {
            if (a.home || a.pkg.equals(Pm.get().app.packageName)) continue;
            File f = new File(DIR, key(a.file) + ".act");
            android.os.Parcel p = android.os.Parcel.obtain();
            try {
                if (!f.exists()) doors(a.file, new PackageParser().parsePackage(new File(a.file), 0));
                byte[] b = java.nio.file.Files.readAllBytes(f.toPath());
                p.unmarshall(b, 0, b.length); p.setDataPosition(0);
                for (int n = p.readInt(); n > 0; n--) {
                    Door d = new Door(); d.app = a; d.name = p.readString(); d.label = p.readString();
                    if (d.label.isEmpty()) d.label = a.label;
                    IntentFilter x = IntentFilter.CREATOR.createFromParcel(p);
                    boolean twice = false;
                    for (Door o : l) twice |= o.app == a && o.name.equals(d.name);
                    if (!twice && x.match(act, type, u == null ? null : "content", u, null, "tinydroid") >= 0) l.add(d);
                }
            } catch (Exception e) { android.util.Log.w("tinydroid", "filters of " + a.pkg + ": " + e); } finally { p.recycle(); }
        }
        return l;
    }
    /** Have other people signed this APK than the app that is there? */
    static boolean other(String file, App a) { byte[][] s = Sys.certs(Bundles.base(file)), t = Sys.certs(Bundles.base(a.file)); return a.system || s != null && t != null && t.length > 1 && !Adb.same(s, t); }
    /** An APK or a folder of them (`Bundles.order`) that was checked gets its place among the apps, that of an older version if there is one. `from`: the app that brought it */
    static App place(File apk, String pkg, String from) {
        App old = find(pkg);
        boolean parts = apk.isDirectory();
        File to = new File(Bundles.IN, parts ? pkg : pkg + ".apk");
        to.getParentFile().mkdirs();
        if (old != null) { rm(state(pkg)); rm(new File("/data/app-lib/" + pkg)); forget(old); if (parts || !old.file.equals(to.getPath())) rm(new File(old.file)); }
        // one by one: Windows does not rename a folder as long as somebody reads one of the files in it
        if (parts) { rm(to); to.mkdirs(); for (String s : Bundles.parts(apk.getPath())) { File f = new File(s); if (!Store.move(f, new File(to, f.getName()))) { rm(to); return null; } } }
        else if (!Store.move(apk, to)) return null;
        to.setLastModified(System.currentTimeMillis());
        App a = add(to.getPath());
        if (a == null) { rm(to); return null; }
        if (from != null) write(new File(DIR, key(a.file) + ".from"), from.getBytes());
        turn++;
        Pm.get().changed(pkg);
        Am.get().news(Intent.ACTION_PACKAGE_ADDED, pkg, old != null);
        if (old != null) Am.get().news(Intent.ACTION_PACKAGE_REPLACED, pkg, true);
        return a;
    }
    /** The app that has really brought this one, as long as it is there. Null for everything else: a file that somebody has opened from outside, adb, the system */
    static String from(App a) { File f = new File(DIR, key(a.file) + ".from"); try { String s = f.exists() ? read(f) : null; return s == null || s.equals(Pm.get().app.packageName) || find(s) != null ? s : null; } catch (IOException e) { return null; } }
    /**
     * A new file can be another version of an app that is there: it takes its place and keeps its data, if the same
     * people have signed it. Returns why it may not come in, else null. Files that were only lent for this run
     * (tinydroid some.apk) replace nothing.
     */
    static String arrive(String file) {
        File f = new File(file);
        if (!file.startsWith("/data/app/") || load(f) != null || lent(f)) return null;
        String pkg;
        try { pkg = new PackageParser().parsePackage(f, 0).packageName; } catch (PackageParser.PackageParserException e) { return null; }
        String why = Bundles.fits(file) ? null : tr("This app only has code for other processors, not for arm64-v8a.");
        for (App a : list()) if (why == null && a.pkg.equals(pkg) && !a.file.equals(file)) {
            if (other(file, a)) { why = tr("Its signature doesn't match the {0} that is already installed.", a.label); break; }
            rm(state(pkg)); rm(new File("/data/app-lib/" + pkg)); forget(a);
            rm(new File(a.file));
        }
        if (why == null) return null;
        rm(f);
        return tr("Not installed. {0}", why);
    }
    /** Name, icon and main activity of an APK, wherever it lies. */
    static Bitmap face(App a, PackageParser.Package p, String file) throws IOException {
        a.pkg = p.packageName; a.version = p.mVersionName == null ? "" : p.mVersionName; a.code = p.mVersionCode; a.target = p.applicationInfo.targetSdkVersion;
        PackageParser.Activity m = null;
        for (PackageParser.Activity x : p.activities) for (IntentFilter i : x.intents) if (i.hasAction(Intent.ACTION_MAIN)) {
            if (i.hasCategory(Intent.CATEGORY_HOME)) a.home = true;
            if (m == null && i.hasCategory(Intent.CATEGORY_LAUNCHER) && x.info.enabled) m = x;
        }
        if (m == null && a.home) for (PackageParser.Activity x : p.activities) for (IntentFilter i : x.intents) if (m == null && i.hasCategory(Intent.CATEGORY_HOME)) m = x;
        int label = p.applicationInfo.labelRes; CharSequence name = p.applicationInfo.nonLocalizedLabel;
        a.icon = p.applicationInfo.icon; a.theme = p.applicationInfo.theme;
        if (m != null) { a.main = m.info.name; if (m.info.labelRes != 0) label = m.info.labelRes; else if (m.info.nonLocalizedLabel != null) { name = m.info.nonLocalizedLabel; label = 0; } if (m.info.icon != 0) a.icon = m.info.icon; }
        int[] d = Sys.display();
        DisplayMetrics dm = new DisplayMetrics();
        dm.setToDefaults(); dm.densityDpi = d[2]; dm.density = dm.scaledDensity = d[2] / 160f; dm.widthPixels = d[0]; dm.heightPixels = d[1]; dm.xdpi = dm.ydpi = d[2];
        AssetManager.Builder q0 = new AssetManager.Builder().addApkAssets(ApkAssets.loadFromPath("/system/framework/framework-res.apk", ApkAssets.PROPERTY_SYSTEM));
        for (String s : Bundles.parts(file)) q0.addApkAssets(ApkAssets.loadFromPath(s));
        try (AssetManager am = q0.build()) {
            @SuppressWarnings("deprecation") Resources r = new Resources(am, dm, new Configuration(Boot.config()));
            if (label != 0) try { name = r.getText(label); } catch (Resources.NotFoundException e) { }
            a.label = name == null ? a.pkg : name.toString().replace('\n', ' ');
            int px = ICON * d[2] / 160;
            Bitmap b = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888);
            try {
                Drawable i = r.getDrawable(a.icon != 0 ? a.icon : android.R.drawable.sym_def_app_icon, null);
                Canvas c = new Canvas(b);
                if (i instanceof AdaptiveIconDrawable) {
                    // both layers reach 25 % beyond the visible square on every side
                    AdaptiveIconDrawable z = (AdaptiveIconDrawable) i;
                    Paint q = new Paint(1);
                    Bitmap k = Bitmap.createBitmap(px, px, Bitmap.Config.ARGB_8888);
                    Canvas kc = new Canvas(k);
                    for (Drawable y : new Drawable[] { z.getBackground(), z.getForeground() }) if (y != null) { y.setBounds(-px / 4, -px / 4, px + px / 4, px + px / 4); y.draw(kc); }
                    q.setShader(new BitmapShader(k, Shader.TileMode.CLAMP, Shader.TileMode.CLAMP));
                    c.drawRoundRect(0, 0, px, px, px * 0.27f, px * 0.27f, q);
                    k.recycle();
                } else { i.setBounds(0, 0, px, px); i.draw(c); }
            } catch (Throwable e) { android.util.Log.w("tinydroid", "icon of " + a.pkg + ": " + e); }
            return b;
        }
    }
    /** Look into an APK and remember what matters. */
    public static App add(String file) {
        try {
            if (Bundles.named(file)) return Bundles.arrived(file);
            String why = arrive(file);
            if (why != null) { Sys.host("toast 6000 " + why); return null; }
            File f = new File(file);
            PackageParser.Package p = new PackageParser().parsePackage(f, 0);
            App a = new App();
            a.file = file; a.main = ""; a.size = Bundles.size(file);
            // (before its name: should that be another language by then, the app is asked once more)
            String in = tongues();
            Bitmap b = face(a, p, file);
            ByteArrayOutputStream o = new ByteArrayOutputStream();
            b.compress(Bitmap.CompressFormat.PNG, 100, o);
            b.recycle();
            write(new File(DIR, key(file) + ".png"), o.toByteArray());
            doors(file, p);
            write(new File(DIR, key(file) + ".txt"), ("2 " + a.size + "\n" + a.pkg + "\n" + a.label + "\n" + a.main + "\n" + a.version + "\n" + a.code + " " + a.target + " " + a.icon + " " + a.theme + " " + (a.home ? 1 : 0) + " " + in).getBytes("UTF-8"));
            return a;
        } catch (Throwable e) {
            android.util.Log.e("tinydroid", "cannot install " + file, e);
            return null;
        }
    }
    static void rm(File f) {
        // what a link leads to stays
        try { if (android.system.OsConstants.S_ISLNK(android.system.Os.lstat(f.getPath()).st_mode)) { f.delete(); return; } } catch (android.system.ErrnoException e) { return; }
        File[] l = f.listFiles(); if (l != null) for (File x : l) rm(x); f.delete(); }
    /** Forget everything an app has stored, and what it has been allowed. */
    public static void clear(App a) { clear(a.pkg); }
    static void clear(String pkg) { for (File f : new File[] { new File("/data/user/0", pkg), new File("/data/user_de/0", pkg), state(pkg), new File(Pm.GRANTS, pkg), new File(Store.ROOT, "Android/data/" + pkg) }) rm(f); }
    /** What is known about a file is not true any more. */
    static void forget(App a) { lost(a.file); }
    /** What is known about an app that is not there any more, or not as it was */
    static void lost(String file) { for (String e : new String[] { ".txt", ".png", ".ram", ".end", ".act", ".from" }) new File(DIR, key(file) + e).delete(); }
    public static void remove(App a) {
        clear(a);
        rm(new File("/data/app-lib/" + a.pkg));
        forget(a);
        Accounts.gone(a.pkg);
        Sync.gone(a.pkg);
        rm(new File(a.file)); rm(new File(Bundles.OBB, a.pkg));
        turn++;
        Sys.host("removed " + a.file);
        Pm.get().changed(a.pkg);
        Am.get().news(Intent.ACTION_PACKAGE_REMOVED, a.pkg, false);
        Am.get().news(Intent.ACTION_PACKAGE_FULLY_REMOVED, a.pkg, false);
    }
    static ActivityInfo info(App a) {
        ActivityInfo i = new ActivityInfo();
        ApplicationInfo p = i.applicationInfo = new ApplicationInfo();
        p.packageName = i.packageName = a.pkg; p.uid = Pm.UID + 1; p.targetSdkVersion = a.target; p.icon = i.icon = a.icon; p.theme = a.theme; p.processName = i.processName = a.pkg; p.nonLocalizedLabel = i.nonLocalizedLabel = a.label; p.enabled = i.enabled = i.exported = true; p.flags = ApplicationInfo.FLAG_INSTALLED | (a.system ? ApplicationInfo.FLAG_SYSTEM : 0) | ApplicationInfo.FLAG_HAS_CODE; Pm.place(p, Bundles.base(a.file));
        i.name = a.main;
        return i;
    }
}
