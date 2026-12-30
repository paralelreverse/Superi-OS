package tinydroid;

import android.app.Activity;
import android.content.*;
import android.content.pm.*;
import android.graphics.*;
import android.net.Uri;
import android.os.*;
import android.provider.OpenableColumns;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.util.*;

import static tinydroid.Sys.tr;

/** What to do with something that an app hands out: keep it, copy it, or give it to another app. */
public final class Share extends Activity {
    private Intent what;
    private LinearLayout sheet;
    private boolean busy;
    private int dp(float v) { return Math.round(v * getResources().getDisplayMetrics().density); }

    /** Is this one for the sheet? */
    static boolean takes(Intent i) {
        String a = String.valueOf(i.getAction()), s = String.valueOf(i.getScheme());
        return a.equals(Intent.ACTION_SEND) || a.equals(Intent.ACTION_SEND_MULTIPLE) || (a.equals(Intent.ACTION_VIEW) || a.equals(Intent.ACTION_EDIT) || a.equals(Intent.ACTION_INSTALL_PACKAGE)) && (s.equals("content") || s.equals("file"));
    }
    static boolean asked(Intent i) { if (i.getComponent() != null || i.getPackage() != null) return false; if (Intent.ACTION_CHOOSER.equals(i.getAction())) { Intent x = i.getParcelableExtra(Intent.EXTRA_INTENT); return x != null; } return takes(i); }
    static Intent sheet(Intent i) { return new Intent().setComponent(new ComponentName("android", "tinydroid.Share")).putExtra(Intent.EXTRA_INTENT, i); }

    /** Several activities take this: somebody has to say which. */
    static Intent which(Intent i, String type) { return sheet(i).putExtra(WHICH, true).putExtra("type", type); }
    private static final String WHICH = "tinydroid.which";
    private void those(String type) {
        PackageManager pm = getPackageManager();
        List<ResolveInfo> l = Pm.get().activities(what, type, 0x10000);
        for (ResolveInfo r : l) {
            if (r.priority != l.get(0).priority) break;
            CharSequence n = r.loadLabel(pm), app = r.activityInfo.applicationInfo.loadLabel(pm);
            Bitmap b = Bitmap.createBitmap(dp(40), dp(40), Bitmap.Config.ARGB_8888);
            android.graphics.drawable.Drawable d = r.loadIcon(pm);
            d.setBounds(0, 0, dp(40), dp(40)); d.draw(new Canvas(b));
            row(n.toString(), n.toString().contentEquals(app) ? null : app.toString(), b, null, () -> {
                // whoever has asked gets the answer of the one that was chosen
                Intent i = new Intent(what).setComponent(new ComponentName(r.activityInfo.packageName, r.activityInfo.name)).addFlags(Intent.FLAG_ACTIVITY_FORWARD_RESULT | Intent.FLAG_ACTIVITY_PREVIOUS_IS_TOP);
                try { startActivity(i); } catch (RuntimeException e) { android.util.Log.w("tinydroid", "which: " + e); }
                finish();
            });
        }
    }
    private TextView text(String s, float sp, int color, String font) { TextView t = new TextView(this); t.setText(s); t.setTextSize(sp); t.setTextColor(color); t.setTypeface(Typeface.create(font, 0)); return t; }
    private void row(String s, String sub, Bitmap b, String ico, Runnable r) {
        LinearLayout l = new LinearLayout(this);
        l.setGravity(Gravity.CENTER_VERTICAL); l.setPadding(dp(24), dp(8), dp(24), dp(8)); l.setMinimumHeight(dp(60));
        l.setBackground(new android.graphics.drawable.RippleDrawable(android.content.res.ColorStateList.valueOf(0x221f57c3), null, new android.graphics.drawable.ColorDrawable(-1)));
        ImageView i = new ImageView(this);
        if (b == null) {
            // drawn like the rows of the file list
            Browse.Item k = new Browse.Item();
            k.dir = ico == null; k.name = "x." + ico; k.mime = "";
            b = Bitmap.createBitmap(dp(40), dp(40), Bitmap.Config.ARGB_8888);
            Browse.icon(new Canvas(b), k, new RectF(0, 0, dp(40), dp(40)), new Paint(1), new Paint(1));
        }
        i.setImageBitmap(b);
        l.addView(i, new LinearLayout.LayoutParams(dp(40), dp(40)));
        LinearLayout c = new LinearLayout(this);
        c.setOrientation(LinearLayout.VERTICAL); c.setPaddingRelative(dp(16), 0, 0, 0);
        c.addView(text(s, 16, Browse.INK, "sans-serif"));
        if (sub != null) c.addView(text(sub, 13, Browse.SOFT, "sans-serif"));
        l.addView(c, new LinearLayout.LayoutParams(0, -2, 1));
        l.setOnClickListener(v -> { if (!busy) r.run(); });
        sheet.addView(l);
    }
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        what = getIntent().getParcelableExtra(Intent.EXTRA_INTENT);
        if (what == null) { finish(); return; }
        FrameLayout f = new FrameLayout(this);
        f.setBackgroundColor(0x66000000);
        f.setOnClickListener(v -> finish());
        ScrollView s = new ScrollView(this);
        sheet = new LinearLayout(this);
        sheet.setOrientation(LinearLayout.VERTICAL); sheet.setBackground(Browse.round(-1, dp(22))); sheet.setPadding(0, dp(18), 0, dp(12)); sheet.setClickable(true);
        boolean which = getIntent().getBooleanExtra(WHICH, false);
        List<Uri> l = which ? new ArrayList<>() : streams(what);
        CharSequence t = which ? null : what.getCharSequenceExtra(Intent.EXTRA_TEXT);
        boolean view = which || !String.valueOf(what.getAction()).startsWith(Intent.ACTION_SEND);
        TextView h = text(view ? tr("Open with") : tr("Share"), 20, Browse.DEEP, "sans-serif-medium");
        h.setPadding(dp(24), 0, dp(24), dp(2));
        sheet.addView(h);
        String about = l.size() > 1 ? tr("{0} {0|file|files}", l.size()) : l.size() == 1 ? name(l.get(0)) : t == null ? "" : t.toString().replace('\n', ' ');
        TextView a = text(about, 14, Browse.SOFT, "sans-serif");
        if (which) a.setVisibility(View.GONE);
        a.setSingleLine(); a.setEllipsize(android.text.TextUtils.TruncateAt.END); a.setPadding(dp(24), 0, dp(24), dp(10));
        sheet.addView(a);
        if (which) those(getIntent().getStringExtra("type"));
        else for (Apps.Door d : Apps.doors(what, type(), about)) row(d.label, d.label.equals(d.app.label) ? null : d.app.label, d.app.icon(), null, () -> hand(d));
        if (l.size() == 1 && type().equals("application/vnd.android.package-archive")) row(tr("Install the app"), tr("It opens right after that"), null, "apk", this::install);
        if (!l.isEmpty() || t != null) row(tr("Save to Files"), tr("In the Downloads folder"), null, null, this::keep);
        if (t != null) row(tr("Copy text"), null, null, "txt", () -> { getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("", t)); Store.toast(tr("Text copied")); finish(); });
        s.addView(sheet);
        FrameLayout.LayoutParams p = new FrameLayout.LayoutParams(-1, -2, Gravity.BOTTOM);
        p.setMargins(dp(8), dp(60), dp(8), dp(8));
        f.addView(s, p);
        setContentView(f);
    }
    private String type() {
        String t = what.getType();
        if (t == null || t.endsWith("/*")) for (Uri u : streams(what)) { String m = "content".equals(u.getScheme()) ? getContentResolver().getType(u) : Store.mime(String.valueOf(u.getPath())); if (m != null) t = m; }
        return t == null ? "*/*" : t;
    }
    static List<Uri> streams(Intent i) {
        ArrayList<Uri> l = new ArrayList<>();
        Object s = i.getExtras() == null ? null : i.getExtras().get(Intent.EXTRA_STREAM);
        if (s instanceof Uri) l.add((Uri) s); else if (s instanceof List) for (Object o : (List<?>) s) if (o instanceof Uri) l.add((Uri) o);
        if (l.isEmpty() && i.getData() != null && !String.valueOf(i.getAction()).startsWith(Intent.ACTION_SEND)) l.add(i.getData());
        if (l.isEmpty() && i.getClipData() != null) for (int k = 0; k < i.getClipData().getItemCount(); k++) if (i.getClipData().getItemAt(k).getUri() != null) l.add(i.getClipData().getItemAt(k).getUri());
        return l;
    }
    private String name(Uri u) {
        String n = null;
        if ("content".equals(u.getScheme())) try (android.database.Cursor c = getContentResolver().query(u, new String[] { OpenableColumns.DISPLAY_NAME }, null, null, null)) { if (c != null && c.moveToFirst()) n = c.getString(0); } catch (RuntimeException e) { }
        if (n == null) n = u.getLastPathSegment();
        return n == null ? "file" : n.substring(n.lastIndexOf('/') + 1);
    }
    /** Copies everything into a folder, in the background. */
    private void copy(File dir, Fin then) {
        busy = true;
        new Thread(() -> {
            ArrayList<File> r = new ArrayList<>();
            String bad = null;
            dir.mkdirs();
            try {
                List<Uri> l = streams(what);
                for (Uri u : l) {
                    File f = Store.reserve(dir, "content".equals(u.getScheme()) ? getContentResolver().getType(u) : null, name(u));
                    try (InputStream i = getContentResolver().openInputStream(u); OutputStream o = new FileOutputStream(f)) { Store.copy(i, o); } catch (IOException | RuntimeException e) { f.delete(); throw e; }
                    r.add(f);
                }
                if (l.isEmpty()) {
                    String t = String.valueOf(what.getCharSequenceExtra(Intent.EXTRA_TEXT)), n = what.getStringExtra(Intent.EXTRA_SUBJECT);
                    if (n == null) n = t.trim().split("\n")[0];
                    File f = Store.reserve(dir, "text/plain", n.length() > 40 ? n.substring(0, 40) : n.isEmpty() ? "text" : n);
                    try (OutputStream o = new FileOutputStream(f)) { o.write(t.getBytes("UTF-8")); }
                    r.add(f);
                }
            } catch (IOException | RuntimeException e) { android.util.Log.w("tinydroid", "share: " + e); bad = tr("The file can't be read."); }
            String b = bad;
            runOnUiThread(() -> { busy = false; if (b != null) { Store.toast(b); finish(); } else then.done(r); });
        }, "copy").start();
    }
    interface Fin { void done(List<File> f); }
    private void keep() { copy(Store.DOWN, r -> { Store.toast(r.size() == 1 ? tr("Saved to Downloads: {0}", r.get(0).getName()) : tr("{0} {0|file|files} saved to Downloads", r.size())); finish(); }); }
    private void install() { copy(new File("/data/app"), r -> { finish(); Atm.get().leave("open " + r.get(0).getPath()); }); }
    /** Another app gets a copy, because this one will not be there any more to be asked. */
    private void hand(Apps.Door d) {
        List<Uri> l = streams(what);
        boolean all = true;
        for (Uri u : l) all &= Store.DOCS.equals(u.getAuthority()) || Store.MEDIA.equals(u.getAuthority());
        if (l.isEmpty() || all) { go(d, l); return; }
        // what was handed out before has been taken by now
        Store.remove(Store.HAND);
        copy(new File(Store.HAND, String.valueOf(System.currentTimeMillis() / 1000)), r -> { ArrayList<Uri> u = new ArrayList<>(); for (File f : r) u.add(Store.uri(f)); go(d, u); });
    }
    private void go(Apps.Door d, List<Uri> l) {
        Intent i = new Intent(what);
        i.setClipData(null); i.removeExtra(Intent.EXTRA_STREAM);
        i.setSelector(null); i.setComponent(new ComponentName(d.app.pkg, d.name));
        String t = type();
        if (String.valueOf(i.getAction()).startsWith(Intent.ACTION_SEND)) { i.setDataAndType(null, t); StringBuilder s = new StringBuilder(); for (Uri u : l) s.append(u).append('\n'); if (l.size() > 0) i.putExtra("tinydroid.streams", s.toString()); } else i.setDataAndType(l.get(0), t);
        finish();
        Atm.get().leave("open " + d.app.file + " " + i.toUri(Intent.URI_INTENT_SCHEME));
    }
    /** The other side of it: streams travel as text. */
    static Intent arrived(Intent i) {
        String s = i.getStringExtra("tinydroid.streams");
        if (s == null) return i;
        ArrayList<Uri> l = new ArrayList<>();
        for (String u : s.split("\n")) if (!u.isEmpty()) l.add(Uri.parse(u));
        i.removeExtra("tinydroid.streams");
        ClipData c = null;
        for (Uri u : l) { ClipData.Item x = new ClipData.Item(u); if (c == null) c = new ClipData("", new String[] { String.valueOf(i.getType()) }, x); else c.addItem(x); }
        i.setClipData(c);
        if (Intent.ACTION_SEND_MULTIPLE.equals(i.getAction())) i.putParcelableArrayListExtra(Intent.EXTRA_STREAM, l); else i.putExtra(Intent.EXTRA_STREAM, l.get(0));
        return i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION);
    }
}
