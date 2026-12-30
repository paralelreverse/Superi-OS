package id.tinydroid.home;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.Context;
import android.content.Intent;
import android.graphics.*;
import android.graphics.drawable.*;
import android.os.*;
import android.text.TextUtils;
import android.view.*;
import android.widget.*;
import java.util.*;
import tinydroid.Apps;
import tinydroid.Sys;

import static tinydroid.Sys.tr;

/** The home screen: a clock, what the whole system costs, and the apps. */
public class Home extends Activity {
    static final int BATAS = 50;
    final Handler h = new Handler(Looper.getMainLooper());
    final List<Apps.App> apps = new ArrayList<>();
    final Map<String, Bitmap> icons = new HashMap<>();
    int waiting, seen;
    Grid grid;
    TextView clock, date, used;
    Gauge gauge;
    int dp(float v) { return Math.round(v * getResources().getDisplayMetrics().density); }

    TextView text(float sp, int color, String font) { TextView t = new TextView(this); t.setTextSize(sp); t.setTextColor(color); t.setTypeface(Typeface.create(font, 0)); t.setIncludeFontPadding(false); return t; }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        LinearLayout root = new LinearLayout(this);
        // a device that lies has the clock beside the apps and not above them
        boolean lies = getResources().getConfiguration().orientation == android.content.res.Configuration.ORIENTATION_LANDSCAPE;
        root.setOrientation(lies ? LinearLayout.HORIZONTAL : LinearLayout.VERTICAL);
        root.setBackground(new Clouds(getResources().getDisplayMetrics().density));
        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.VERTICAL);
        top.setPadding(dp(24), dp(60), dp(24), 0);
        clock = text(68, Color.WHITE, "sans-serif-light");
        date = text(16, 0xffdbe8ff, "sans-serif");
        top.addView(clock);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-2, -2); lp.topMargin = dp(6);
        top.addView(date, lp);
        root.addView(top, lies ? new LinearLayout.LayoutParams(dp(250), -1) : new LinearLayout.LayoutParams(-1, dp(236)));

        LinearLayout sheet = new LinearLayout(this);
        sheet.setOrientation(LinearLayout.VERTICAL);
        GradientDrawable g = new GradientDrawable();
        g.setColor(Color.WHITE);
        float r = dp(26);
        g.setCornerRadii(lies ? new float[] { r, r, 0, 0, 0, 0, r, r } : new float[] { r, r, r, r, 0, 0, 0, 0 });
        sheet.setBackground(g);
        sheet.setPadding(dp(12), dp(lies ? 34 : 18), dp(12), 0);
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.BOTTOM);
        row.setPadding(dp(12), 0, dp(12), 0);
        used = text(24, 0xff0b2a6f, "sans-serif-medium");
        TextView of = text(14, 0xff4a5a78, "sans-serif");
        of.setText(tr("RAM of the whole system, limit {0} MB", BATAS));
        row.addView(used);
        LinearLayout.LayoutParams ol = new LinearLayout.LayoutParams(0, -2, 1); ol.setMarginStart(dp(10)); ol.bottomMargin = dp(2);
        row.addView(of, ol);
        sheet.addView(row);
        gauge = new Gauge(this);
        LinearLayout.LayoutParams gl = new LinearLayout.LayoutParams(-1, dp(8)); gl.setMargins(dp(12), dp(10), dp(12), dp(10));
        sheet.addView(gauge, gl);
        grid = new Grid(this);
        sheet.addView(grid, new LinearLayout.LayoutParams(-1, 0, 1));
        root.addView(sheet, lies ? new LinearLayout.LayoutParams(0, -1, 1) : new LinearLayout.LayoutParams(-1, 0, 1));
        setContentView(root);
        reload();
    }

    @Override protected void onResume() { super.onResume(); h.post(tick); h.post(meter); }
    @Override protected void onPause() { super.onPause(); h.removeCallbacks(tick); h.removeCallbacks(meter); }
    @Override public void onBackPressed() { }

    final Runnable tick = new Runnable() { public void run() {
        Date d = new Date();
        // without the part of the day, which is plain to see
        clock.setText(android.text.format.DateFormat.getTimeFormat(Home.this).format(d).replaceAll("[^\\p{Nd}:.]+", ""));
        Locale l = getResources().getConfiguration().getLocales().get(0);
        date.setText(new java.text.SimpleDateFormat(android.text.format.DateFormat.getBestDateTimePattern(l, "EEEEdMMMMy"), l).format(d));
        h.postDelayed(this, 60_000 - System.currentTimeMillis() % 60_000 + 20);
    } };
    final Runnable meter = new Runnable() { int last = -1; public void run() {
        if (seen != Apps.turn && waiting == 0) reload();
        long[] m = Sys.memory();
        int mb = Math.round((m[1] != 0 ? m[1] : m[0]) / 1024f);
        if (mb != last) { last = mb; used.setText(mb + " MB"); gauge.set(mb / (float) BATAS); }
        h.postDelayed(this, 2000);
    } };

    /** Show what is known, then look into new files one at a time. */
    void reload() {
        apps.clear();
        seen = Apps.turn;
        for (Apps.App a : Apps.list()) if (!a.home && !a.main.isEmpty()) apps.add(a);
        // the file manager and the settings are parts of this app
        for (String[] x : new String[][] { { "/berkas", "Berkas", tr("Files") }, { "/setelan", "Atur", tr("Settings") } }) {
            Apps.App f = new Apps.App();
            f.file = x[0]; f.pkg = getPackageName(); f.main = "id.tinydroid.home." + x[1]; f.label = x[2]; f.version = "";
            apps.add(f);
        }
        apps.sort((x, y) -> x.label.compareToIgnoreCase(y.label));
        final List<String> w = Apps.fresh();
        waiting = w.size();
        grid.fill();
        if (w.isEmpty()) { names(); return; }
        new Thread(() -> { Apps.App a = Apps.add(w.get(0)); h.post(a == null && new java.io.File(w.get(0)).exists() ? () -> { Toast.makeText(this, tr("This APK can't be read"), 1).show(); waiting = 0; grid.fill(); } : this::reload); }, "installer").start();
    }
    private static String asked;
    /** What apps are called in the language that the device speaks now: they are asked once more, one after the other, and keep their old names until then. */
    void names() {
        final List<String> l = new ArrayList<>();
        for (Apps.App a : apps) if (!own(a) && !a.named) l.add(a.file);
        if (l.isEmpty() || Apps.tongues().equals(asked)) return;
        asked = Apps.tongues();
        new Thread(() -> { for (String f : l) Apps.add(f); h.post(this::reload); }, "names").start();
    }
    void open(Apps.App a) { startActivity(new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setClassName(a.pkg, a.main)); }
    static boolean own(Apps.App a) { return a.file.equals("/berkas") || a.file.equals("/setelan"); }
    void menu(Apps.App a) {
        if (own(a)) { open(a); return; }
        final List<String> l = new ArrayList<>();
        l.add(tr("Open"));
        l.add(tr("Clear data"));
        if (!a.system) l.add(tr("Uninstall"));
        new AlertDialog.Builder(this).setTitle(a.label + " " + a.version).setItems(l.toArray(new String[0]), (d, i) -> {
            if (i == 0) open(a); else if (i == 1) { Apps.clear(a); Toast.makeText(this, tr("Cleared the data of {0}", a.label), 0).show(); } else { Apps.remove(a); reload(); }
        }).show();
    }

    /** Four columns of apps, drawn by one view. */
    class Grid extends ScrollView {
        final Cells c;
        Grid(Context x) { super(x); setVerticalScrollBarEnabled(false); c = new Cells(x); addView(c, new FrameLayout.LayoutParams(-1, -2)); }
        void fill() { c.requestLayout(); c.invalidate(); }
    }
    class Cells extends View {
        final Paint p = new Paint(3), t = new Paint(1), s = new Paint(1);
        final Rect src = new Rect(); final RectF dst = new RectF();
        final int H = dp(100); int down = -1;
        final Runnable hold = new Runnable() { public void run() { if (down >= 0 && down < apps.size()) { int k = down; down = -1; invalidate(); menu(apps.get(k)); } } };
        Cells(Context x) { super(x); t.setTextSize(dp(12.5f)); t.setColor(0xff17233d); t.setTextAlign(Paint.Align.CENTER); s.setTextSize(dp(11)); s.setColor(0xff5b6b8a); s.setTextAlign(Paint.Align.CENTER); setContentDescription(tr("Apps")); }
        /** The first one is on the right where one reads from there. */
        private boolean back() { return getLayoutDirection() == LAYOUT_DIRECTION_RTL; }
        int count() { return apps.size() + waiting + 1; }
        @Override protected void onMeasure(int w, int hh) { setMeasuredDimension(MeasureSpec.getSize(w), (count() + 3) / 4 * H + dp(8)); }
        @Override protected void onDraw(Canvas c) {
            int w = getWidth() / 4, i56 = dp(56);
            for (int i = 0; i < count(); i++) {
                int x = (back() ? 3 - i % 4 : i % 4) * w, y = i / 4 * H, cx = x + w / 2, top = y + dp(8);
                dst.set(cx - i56 / 2f, top, cx + i56 / 2f, top + i56);
                if (i == down) { p.setColor(0x14000000); c.drawRoundRect(x + dp(2), y + dp(2), x + w - dp(2), y + H - dp(4), dp(14), dp(14), p); }
                String n, m = "";
                if (i < apps.size()) {
                    Apps.App a = apps.get(i);
                    n = a.label;
                    int r = a.ram();
                    if (r > 0) m = Math.round(r / 1024f) + " MB";
                    if (own(a)) { if (a.file.equals("/berkas")) files(c); else knobs(c); c.drawText(n, cx, top + i56 + dp(17), t); continue; }
                    Bitmap b = icons.get(a.pkg);
                    if (b == null) { b = a.icon(); if (b != null) icons.put(a.pkg, b); }
                    p.setColor(0xff000000);
                    if (b != null) c.drawBitmap(b, null, dst, p); else { p.setColor(0xffd5e3fb); c.drawRoundRect(dst, dp(14), dp(14), p); }
                } else {
                    boolean add = i == count() - 1;
                    n = add ? tr("Open APK") : tr("Installing");
                    p.setColor(add ? 0xffe4edfc : 0xffd5e3fb);
                    c.drawRoundRect(dst, dp(16), dp(16), p);
                    p.setColor(0xff1f57c3);
                    float q = dp(2.2f) / 2f, k = dp(11), cy = top + i56 / 2f;
                    if (add) { c.drawRoundRect(cx - k, cy - q, cx + k, cy + q, q, q, p); c.drawRoundRect(cx - q, cy - k, cx + q, cy + k, q, q, p); }
                    else for (int j = -1; j <= 1; j++) c.drawCircle(cx + j * dp(10), cy, dp(3), p);
                }
                c.drawText(fit(n, w - dp(6)), cx, top + i56 + dp(17), t);
                if (!m.isEmpty()) c.drawText(m, cx, top + i56 + dp(31), s);
            }
        }
        /** A folder in the colours of the clouds */
        void files(Canvas c) {
            float x = dst.left, y = dst.top, z = dst.width();
            p.setColor(0xff0b2a6f); c.drawRoundRect(dst, dp(15), dp(15), p);
            p.setColor(0xff5a91e4); c.drawRoundRect(x + z * .22f, y + z * .27f, x + z * .52f, y + z * .5f, z * .05f, z * .05f, p);
            p.setColor(0xffe9f2ff); c.drawRoundRect(x + z * .22f, y + z * .35f, x + z * .78f, y + z * .72f, z * .06f, z * .06f, p);
        }
        /** Three sliders */
        void knobs(Canvas c) {
            float x = dst.left, y = dst.top, z = dst.width(), h = z * .035f;
            p.setColor(0xff0b2a6f); c.drawRoundRect(dst, dp(15), dp(15), p);
            float[] at = { .62f, .38f, .55f };
            for (int i = 0; i < 3; i++) {
                float v = y + z * (.3f + .2f * i), k = x + z * at[i];
                p.setColor(0xff5a91e4); c.drawRoundRect(x + z * .22f, v - h, x + z * .78f, v + h, h, h, p);
                p.setColor(0xffe9f2ff); c.drawCircle(k, v, z * .075f, p);
            }
        }
        String fit(String n, float w) { if (t.measureText(n) <= w) return n; int k = t.breakText(n, true, w - t.measureText("…"), null); return n.substring(0, k).trim() + "…"; }
        @Override public boolean onTouchEvent(MotionEvent e) {
            int i = (int) (e.getY() / H) * 4 + Math.min(3, (int) ((back() ? getWidth() - 1 - e.getX() : e.getX()) * 4 / getWidth()));
            switch (e.getAction()) {
                case MotionEvent.ACTION_DOWN: down = i < count() ? i : -1; h.postDelayed(hold, ViewConfiguration.getLongPressTimeout()); invalidate(); return true;
                case MotionEvent.ACTION_UP: h.removeCallbacks(hold); if (down == i && i >= 0) { if (i < apps.size()) open(apps.get(i)); else if (i == count() - 1) Sys.host("pick"); } down = -1; invalidate(); return true;
                case MotionEvent.ACTION_CANCEL: h.removeCallbacks(hold); down = -1; invalidate(); return true;
            }
            return true;
        }
    }
    static class Gauge extends View {
        final Paint p = new Paint(1); float v;
        Gauge(Context c) { super(c); }
        void set(float x) { v = Math.min(1, x); invalidate(); }
        @Override protected void onDraw(Canvas c) { float w = getWidth(), h = getHeight(), r = h / 2; if (getLayoutDirection() == LAYOUT_DIRECTION_RTL) c.scale(-1, 1, w / 2, 0); p.setColor(0xffdce7fa); c.drawRoundRect(0, 0, w, h, r, r, p); p.setColor(0xff1f57c3); c.drawRoundRect(0, 0, Math.max(h, w * v), h, r, r, p); }
    }
    /** Mega mendung, the layered clouds of Cirebon batik: a few circles, no bitmap. */
    static class Clouds extends Drawable {
        static final int[] C = { 0xff113585, 0xff1a49a8, 0xff2c66cb, 0xff5a91e4, 0xff9dc2f5, 0xffe9f2ff };
        // cloud: centre x, y and size, then puffs: dx, dy, r
        static final float[][] K = { { 306, 66, 0.95f, 0, 0, 16, 20, -7, 20, 44, 2, 15, -22, 5, 11, 64, 8, 8 }, { 372, 158, 0.8f, 0, 0, 20, -26, 8, 14, -46, 12, 9, 20, -12, 22 }, { 14, 232, 1f, 0, 0, 24, 30, -10, 18, 54, 2, 14, 74, 9, 8 }, { 222, 214, 0.75f, 0, 0, 18, 26, 6, 13, -26, 6, 13, 44, 12, 7, -46, 11, 8 } };
        final Paint p = new Paint(1); final float d;
        Clouds(float d) { this.d = d; }
        @Override public void draw(Canvas c) {
            c.drawColor(0xff0b2a6f);
            c.save();
            c.clipRect(0, 0, getBounds().width(), 270 * d);
            // the clock stands on the other side then
            if (getLayoutDirection() == View.LAYOUT_DIRECTION_RTL) c.scale(-1, 1, getBounds().width() / 2f, 0);
            for (float[] k : K) for (int l = 0; l < C.length; l++) {
                p.setColor(C[l]);
                float out = (C.length - 1 - l) * 5.5f;
                for (int i = 3; i < k.length; i += 3) c.drawCircle((k[0] + k[i] * k[2]) * d, (k[1] + k[i + 1] * k[2]) * d, (k[i + 2] * k[2] + out) * d, p);
            }
            c.restore();
        }
        @Override public void setAlpha(int a) { }
        @Override public void setColorFilter(ColorFilter f) { }
        @Override public int getOpacity() { return PixelFormat.OPAQUE; }
    }
}
