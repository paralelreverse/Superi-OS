package tinydroid;

import android.app.Notification;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageParser;
import android.net.Uri;
import java.io.File;
import java.util.TreeSet;

/** Apps on the desktop of ProtOS: what the program around them has to know, and what comes from there. (Not a part of the original Tinydroid.) */
final class Box {
    /** The app has a window of its own on the desktop. */
    static final boolean ON = android.os.SystemProperties.getBoolean("tinydroid.window", false);
    private static final File DIR = new File("/data/system/box");
    private static String line(CharSequence s) { return s == null ? "" : s.toString().replaceAll("\\s+", " ").trim(); }

    /** Look into an APK or an archive of several: a file with "name=value" and its icon. Called by the script command `learn`. */
    static void learn(String file) {
        // Android draws icons of two layers only once there is an app, and the first one is just starting.
        if (android.app.ActivityThread.currentApplication() == null) { new android.os.Handler(android.os.Looper.getMainLooper()).postDelayed(() -> learn(file), 5); return; }
        StringBuilder o = new StringBuilder();
        DIR.mkdirs();
        try {
            String why = null;
            Apps.App a = null;
            if (Bundles.named(file)) { a = Bundles.arrived(file); if (a == null) why = "It could not be unpacked."; }
            else if (!Bundles.fits(file)) why = "It is made for other processors than those of phones today (ARM64).";
            else { a = Apps.add(file); if (a == null) why = "It is damaged, or it needs a newer Android."; }
            if (a != null) {
                PackageParser.Package p = new PackageParser().parsePackage(new File(a.file), 0);
                o.append("file=").append(a.file).append("\npackage=").append(a.pkg).append("\nname=").append(line(a.label)).append("\nversion=").append(line(a.version)).append("\ncode=").append(a.code).append("\nstart=").append(a.main).append('\n');
                byte[][] c = Sys.certs(Bundles.base(a.file));
                if (c != null) for (int i = 1; i < c.length; i++) { StringBuilder h = new StringBuilder(); for (byte b : java.security.MessageDigest.getInstance("SHA-256").digest(c[i])) h.append(String.format("%02x", b)); o.append("signed=").append(h).append('\n'); }
                for (String s : new TreeSet<>(p.requestedPermissions)) if (s.startsWith("android.permission.")) o.append("wants=").append(s.substring(19)).append('\n');
                TreeSet<String> types = new TreeSet<>();
                for (PackageParser.Activity x : p.activities) for (IntentFilter i : x.intents) if (i.hasAction(Intent.ACTION_VIEW) && x.info.enabled) for (int k = 0; k < i.countDataTypes(); k++) types.add(i.getDataType(k));
                for (String t : types) if (t.matches("[a-zA-Z0-9.+-]+(/[a-zA-Z0-9.+*-]+)?")) o.append("opens=").append(t).append('\n');
                Apps.write(new File(DIR, "icon.png"), java.nio.file.Files.readAllBytes(new File(Apps.DIR, Apps.key(a.file) + ".png").toPath()));
            }
            if (why != null) o.append("error=").append(why).append('\n');
        } catch (Throwable e) { android.util.Log.e("tinydroid", "learn " + file, e); o.append("error=This is no Android app, or it is damaged.\n"); }
        try { Apps.write(new File(DIR, "info"), o.toString().getBytes("UTF-8")); } catch (Throwable e) { android.util.Log.e("tinydroid", "learn", e); }
        Sys.host("learned " + file);
    }
    /** Somebody has opened this file with the app. */
    static void see(String file) {
        try {
            Uri u = Store.uri(new File(file));
            Intent i = new Intent(Intent.ACTION_VIEW).setDataAndType(u, Store.mime(file)).setPackage(Pm.get().app.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            Atm.get().start(i, i.getType(), null, -1);
        } catch (Throwable e) { android.util.Log.e("tinydroid", "see " + file, e); }
    }
    /** What an app has to say goes to the desktop. Not what only shows that it works (music, a download), and nothing twice. */
    static void note(Notification n, boolean again) {
        if (!ON || (n.flags & (Notification.FLAG_ONGOING_EVENT | Notification.FLAG_FOREGROUND_SERVICE | Notification.FLAG_GROUP_SUMMARY)) != 0 || again && (n.flags & Notification.FLAG_ONLY_ALERT_ONCE) != 0) return;
        CharSequence t = n.extras.getCharSequence(Notification.EXTRA_TITLE), s = n.extras.getCharSequence(Notification.EXTRA_TEXT);
        if (t == null && s == null) return;
        String a = line(t), b = line(s);
        Sys.host("note " + (a.length() > 200 ? a.substring(0, 200) : a) + "\t" + (b.length() > 500 ? b.substring(0, 500) : b));
    }
}
