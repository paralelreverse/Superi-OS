package tinydroid;

import android.app.Activity;
import android.content.*;
import android.content.pm.*;
import android.graphics.*;
import android.net.Uri;
import android.os.Bundle;
import android.view.*;
import android.widget.*;
import java.io.*;

import static tinydroid.Sys.tr;

/** Asks whether an app may come in or has to go: for stores, for files that somebody opens, and for apps that want to be rid of another one. */
public final class Install extends Activity {
    private LinearLayout sheet;
    private boolean busy;
    private int dp(float v) { return Math.round(v * getResources().getDisplayMetrics().density); }
    private TextView text(String s, float sp, int color, String font) { TextView t = new TextView(this); t.setText(s); t.setTextSize(sp); t.setTextColor(color); t.setTypeface(Typeface.create(font, 0)); return t; }

    /** Does this screen answer it? */
    static boolean takes(String a, Intent i, String t) {
        return PackageInstaller.ACTION_CONFIRM_INSTALL.equals(a) || Intent.ACTION_INSTALL_PACKAGE.equals(a) || Intent.ACTION_VIEW.equals(a) && "application/vnd.android.package-archive".equals(t)
            || (Intent.ACTION_DELETE.equals(a) || Intent.ACTION_UNINSTALL_PACKAGE.equals(a)) && "package".equals(i.getScheme());
    }
    /** A page of the Play Store: its address for a browser, or null if this is something else. What is meant for that app and nobody else finds nobody, as on every device without it. */
    static Uri play(Intent i) {
        Uri u = i.getData();
        if (u == null || i.getComponent() != null || i.getPackage() != null) return null;
        String s = u.getScheme();
        if ("market".equals(s)) { String q = u.getEncodedQuery(); return Uri.parse("https://play.google.com/store/" + ("search".equals(u.getHost()) ? "search" : "apps/" + u.getHost()) + (q == null ? "" : "?" + q)); }
        return ("https".equals(s) || "http".equals(s)) && "play.google.com".equals(u.getHost()) && String.valueOf(u.getPath()).startsWith("/store") ? u : null;
    }
    static final String PAGE = "tinydroid.halaman";
    /** Stores for free apps that take the address of an app in the Play Store and look for the same one */
    private static final String[] FREE = { "org.fdroid.fdroid", "com.looker.droidify" };
    private static Apps.App free() { for (String p : FREE) if (!p.equals(Pm.get().app.packageName)) { Apps.App a = Apps.find(p); if (a != null) return a; } return null; }
    /** There is no Play Store here. F-Droid may have the same app, in a store that is installed or on its site, and the computer has a browser. */
    private void play(Uri u) {
        boolean app = String.valueOf(u.getPath()).endsWith("/details");
        String q = u.getQueryParameter(app ? "id" : "q");
        show(null, tr("There is no Play Store here"), app ? q : null, app ? tr("This app is on Google Play, and ProtOS has no Google Play. If it is open source, F-Droid may have it, too.") : tr("This page is on Google Play, and ProtOS has no Google Play."), null, null, null);
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.VERTICAL); l.setGravity(Gravity.END); l.setPadding(dp(16), dp(4), dp(16), 0);
        Apps.App f = app ? free() : null;
        if (q != null) l.addView(f != null
            ? button(tr("Search in {0}", f.label), () -> { finish(); startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=" + Uri.encode(q))).setPackage(f.pkg)); })
            : button(tr("Search on the F-Droid site"), () -> { finish(); Sys.host("url https://search.f-droid.org/?q=" + Uri.encode(q)); }));
        l.addView(button(tr("Open in the computer's browser"), () -> { finish(); Sys.host("url " + u); }));
        l.addView(button(tr("Cancel"), this::finish));
        sheet.addView(l);
    }
    /** Picture, name, a line below it, and two answers. The left one can be missing. */
    private void show(Bitmap b, String name, String sub, String ask, String no, String yes, Runnable go) {
        sheet.removeAllViews();
        LinearLayout h = new LinearLayout(this);
        h.setGravity(Gravity.CENTER_VERTICAL); h.setPadding(dp(24), 0, dp(24), dp(12));
        if (b != null) { ImageView i = new ImageView(this); i.setImageBitmap(b); h.addView(i, new LinearLayout.LayoutParams(dp(48), dp(48))); }
        LinearLayout c = new LinearLayout(this);
        c.setOrientation(LinearLayout.VERTICAL); c.setPaddingRelative(b == null ? 0 : dp(16), 0, 0, 0);
        c.addView(text(name, 20, Browse.DEEP, "sans-serif-medium"));
        if (sub != null) c.addView(text(sub, 13, Browse.SOFT, "sans-serif"));
        h.addView(c, new LinearLayout.LayoutParams(0, -2, 1));
        sheet.addView(h);
        if (ask != null) { TextView q = text(ask, 16, Browse.INK, "sans-serif"); q.setPadding(dp(24), dp(4), dp(24), dp(8)); sheet.addView(q); }
        LinearLayout r = new LinearLayout(this);
        r.setGravity(Gravity.END); r.setPadding(dp(16), dp(4), dp(16), 0);
        if (no != null) r.addView(button(no, this::finish));
        if (yes != null) r.addView(button(yes, go));
        if (no != null || yes != null) sheet.addView(r);
    }
    private View button(String s, Runnable go) {
        TextView t = text(s, 15, Browse.DEEP, "sans-serif-medium");
        t.setGravity(Gravity.CENTER); t.setPadding(dp(18), 0, dp(18), 0); t.setMinHeight(dp(48)); t.setMinWidth(dp(72));
        t.setBackground(new android.graphics.drawable.RippleDrawable(android.content.res.ColorStateList.valueOf(0x221f57c3), null, Browse.round(-1, dp(24))));
        t.setOnClickListener(v -> { if (!busy) go.run(); });
        return t;
    }
    private static String version(Apps.App a) { return a.version.isEmpty() ? Store.size(a.size) : tr("Version {0}, {1}", a.version, Store.size(a.size)); }

    private int session;
    private String going;
    /** A file that came in for this question only */
    private File mine;
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        setResult(RESULT_CANCELED);
        FrameLayout f = new FrameLayout(this);
        f.setBackgroundColor(0x66000000);
        // a tap beside the sheet is no answer: too easily it would mean "no" to somebody who wants the app
        f.setClickable(true);
        sheet = new LinearLayout(this);
        sheet.setOrientation(LinearLayout.VERTICAL); sheet.setBackground(Browse.round(-1, dp(22))); sheet.setPadding(0, dp(20), 0, dp(12)); sheet.setClickable(true);
        FrameLayout.LayoutParams p = new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM);
        p.setMargins(dp(8), dp(60), dp(8), dp(8));
        f.addView(sheet, p);
        setContentView(f);
        Intent i = getIntent();
        String a = String.valueOf(i.getAction());
        Uri g = i.getParcelableExtra(PAGE);
        if (g != null) play(g);
        else if (a.equals(PackageInstaller.ACTION_CONFIRM_INSTALL)) {
            session = i.getIntExtra(PackageInstaller.EXTRA_SESSION_ID, 0);
            Installer.Session s = Installer.get().all.get(session);
            if (s == null || s.apk == null) { session = 0; finish(); return; }
            look(s.apk);
        } else if (a.equals(Intent.ACTION_DELETE) || a.equals(Intent.ACTION_UNINSTALL_PACKAGE)) {
            Apps.App x = Apps.find(i.getData() == null ? "" : i.getData().getSchemeSpecificPart());
            if (x == null || x.system) { finish(); return; }
            going = x.pkg;
            show(x.icon(), x.label, version(x), tr("Uninstall this app and delete its data?"), tr("Cancel"), tr("Uninstall"), () -> { setResult(RESULT_OK); String n = going; going = null; Installer.get().gone(n, true); finish(); });
        } else if (i.getData() != null) {
            busy = true;
            show(null, tr("Reading the file"), null, null, null, null, null);
            Uri u = i.getData();
            new Thread(() -> {
                File t = new File(Installer.DIR, "file-" + System.nanoTime() + ".apk");
                Installer.get();
                t.getParentFile().mkdirs();
                boolean ok = true;
                try (InputStream in = getContentResolver().openInputStream(u); OutputStream o = new FileOutputStream(t)) { Store.copy(in, o); } catch (IOException | RuntimeException e) { android.util.Log.w("tinydroid", "cannot read " + u + ": " + e); ok = false; }
                boolean k = ok;
                File m = t;
                String no = k ? null : tr("The file can't be read.");
                if (k && Bundles.holds(t)) { pack = t; try { m = Bundles.take(t, new File(t.getPath() + ".parts")); } catch (IOException e) { android.util.Log.w("tinydroid", "not an app: " + e); no = Bundles.plain(e); } }
                File f2 = m;
                String bad = no;
                runOnUiThread(() -> { busy = false; if (bad == null) { mine = f2; look(f2); } else { t.delete(); show(null, tr("This app can't be installed"), null, bad, null, tr("Close"), this::finish); } });
            }, "copy").start();
        } else finish();
    }
    private Apps.App app;
    private Bitmap icon;
    /** The archive that `mine` was taken out of, for the data of a game */
    private File pack;
    /** Say what this is. */
    private void look(File f) {
        app = new Apps.App();
        app.file = f.getPath(); app.main = ""; app.size = Bundles.size(app.file);
        String no = null;
        try { icon = Apps.face(app, new PackageParser().parsePackage(f, 0), f.getPath()); } catch (PackageParser.PackageParserException | IOException e) { android.util.Log.w("tinydroid", "not an app: " + e); show(null, tr("This app can't be installed"), null, tr("The file is damaged, or it is not an APK."), null, tr("Close"), this::finish); return; }
        Apps.App old = Apps.find(app.pkg);
        if (!Bundles.fits(app.file)) no = tr("This app only has code for other processors, not for arm64-v8a.");
        else if (old != null && Apps.other(app.file, old)) no = tr("Its signature doesn't match the {0} that is already installed.", old.label) + " " + tr("Uninstall the old one first if you still want to install this one.");
        if (no != null) { show(icon, app.label, version(app), no, null, tr("Close"), this::finish); return; }
        show(icon, app.label, version(app), old == null ? tr("Install this app?") : tr("Update this app? Its data stays."), tr("Cancel"), old == null ? tr("Install") : tr("Update"), this::go);
    }
    private void go() {
        setResult(RESULT_OK, new Intent().putExtra(Intent.EXTRA_INSTALL_RESULT, 1));
        if (session != 0) { int s = session; session = 0; Installer.get().setPermissionsResult(s, true); finish(); return; }
        busy = true;
        show(icon, app.label, version(app), tr("Installing"), null, null, null);
        File f = mine;
        mine = null;
        new Thread(() -> {
            if (pack != null) try { Bundles.rest(pack, app.pkg); } catch (IOException e) { android.util.Log.w("tinydroid", "data of " + app.pkg + ": " + e); }
            Apps.App a = Apps.place(f, app.pkg, Pm.get().app.packageName);
            Apps.rm(f);
            if (pack != null) pack.delete();
            runOnUiThread(() -> {
                busy = false;
                if (isDestroyed()) return;
                if (a == null) { setResult(RESULT_CANCELED); show(icon, app.label, tr("This app can't be installed"), tr("The storage may be full."), null, tr("Close"), this::finish); return; }
                show(icon, a.label, tr("Installed"), null, tr("Done"), a.main.isEmpty() ? null : tr("Open"), () -> { finish(); Atm.get().leave("open " + a.file); });
            });
        }, "install").start();
    }
    @Override protected void onDestroy() {
        super.onDestroy();
        // whoever leaves without an answer has said no
        if (session != 0) Installer.get().setPermissionsResult(session, false);
        if (going != null) Installer.get().gone(going, false);
        if (mine != null) { Apps.rm(mine); if (pack != null) pack.delete(); }
    }
}
