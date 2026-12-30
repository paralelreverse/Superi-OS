package tinydroid;

import android.app.Activity;
import android.app.AlertDialog;
import android.graphics.*;
import android.graphics.drawable.*;
import android.os.*;
import android.system.OsConstants;
import android.system.StructStat;
import android.text.*;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.util.*;

import static tinydroid.Sys.tr;

/** A folder on the screen: the base of the picker that apps get and of the file manager of the home screen. */
public class Browse extends Activity {
    public static final int DEEP = 0xff0b2a6f, BLUE = 0xff1f57c3, LIGHT = 0xffdce7fa, INK = 0xff17233d, SOFT = 0xff5b6b8a;
    public static final int NAME = 0, NEW = 1, BIG = 2;
    public static final class Item {
        public File file; public String name, mime; public long size, time; public boolean dir;
        String line() { return dir ? Store.date(time) : Store.size(size) + ", " + Store.date(time); }
    }
    /** Folders one tap away */
    private static String[] places() { return new String[] { "", tr("Storage"), "Download", tr("Downloads"), "Pictures", tr("Pictures"), "DCIM", tr("Camera"), "Movies", tr("Videos"), "Music", tr("Music"), "Documents", tr("Documents"), "Computer", tr("Computer") }; }

    protected File dir = Store.ROOT;
    protected final ArrayList<Item> items = new ArrayList<>();
    /** Files that are marked, in the order of marking */
    protected final LinkedHashSet<File> marked = new LinkedHashSet<>();
    protected int sort = NAME;
    protected TextView title, path;
    protected LinearLayout root, foot;
    protected ListView list;
    TextView none;
    final Adapter rows = new Adapter();
    final Handler h = new Handler(Looper.getMainLooper());
    public int dp(float v) { return Math.round(v * getResources().getDisplayMetrics().density); }

    // ---- what the picker and the file manager do differently ----
    protected String name() { return tr("Files"); }
    protected boolean shows(Item i) { return true; }
    protected void choose(Item i) { }
    protected void hold(Item i) { }
    protected void more(View v) { }

    public TextView text(String s, float sp, int color, String font) { TextView t = new TextView(this); t.setText(s); t.setTextSize(sp); t.setTextColor(color); t.setTextAlignment(View.TEXT_ALIGNMENT_VIEW_START); t.setTypeface(Typeface.create(font, 0)); return t; }
    static Drawable round(int color, float r) { GradientDrawable g = new GradientDrawable(); g.setColor(color); g.setCornerRadius(r); return g; }
    /** Something to tap: a round corner, a text, a ripple. */
    public TextView button(String s, int back, int color, Runnable r) {
        TextView t = text(s, 14, color, "sans-serif-medium");
        t.setTextAlignment(View.TEXT_ALIGNMENT_GRAVITY); t.setGravity(Gravity.CENTER); t.setPadding(dp(16), 0, dp(16), 0); t.setMinHeight(dp(36));
        t.setBackground(new RippleDrawable(android.content.res.ColorStateList.valueOf(0x33808080), round(back, dp(18)), null));
        t.setOnClickListener(v -> r.run());
        return t;
    }
    /** A screen that is only a question lets what lies behind it show, also behind the status bar. */
    static void clear(Activity a) { Window w = a.getWindow(); w.addFlags(WindowManager.LayoutParams.FLAG_DRAWS_SYSTEM_BAR_BACKGROUNDS); w.setStatusBarColor(0); w.getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_STABLE); }
    /** Dialogs in the colours of the rest. A title is often a question with the name of an app in it, and what matters may be its last word: Android would end it in dots after two lines. */
    public static void show(AlertDialog.Builder b) {
        AlertDialog d = b.show();
        TextView t = d.findViewById(com.android.internal.R.id.alertTitle);
        if (t != null) { t.setSingleLine(false); t.setMaxLines(6); }
        for (int i = -3; i < 0; i++) if (d.getButton(i) != null) d.getButton(i).setTextColor(BLUE);
    }
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        if (b != null) { dir = new File(b.getString("dir", dir.getPath())); sort = b.getInt("sort"); ArrayList<String> m = b.getStringArrayList("marked"); if (m != null) for (String s : m) marked.add(new File(s)); }
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        getWindow().setStatusBarColor(0);
        root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.WHITE);
        LinearLayout head = new LinearLayout(this);
        head.setOrientation(LinearLayout.VERTICAL);
        head.setBackgroundColor(DEEP);
        head.setPadding(0, dp(24), 0, dp(12));
        LinearLayout line = new LinearLayout(this);
        line.setGravity(Gravity.CENTER_VERTICAL);
        line.setPaddingRelative(dp(20), 0, dp(4), 0);
        title = text(name(), 20, Color.WHITE, "sans-serif-medium");
        title.setSingleLine(); title.setEllipsize(TextUtils.TruncateAt.END);
        line.addView(title, new LinearLayout.LayoutParams(0, -2, 1));
        View dots = new View(this) { final Paint p = new Paint(1); @Override protected void onDraw(Canvas c) { p.setColor(Color.WHITE); for (int i = -1; i <= 1; i++) c.drawCircle(getWidth() / 2f, getHeight() / 2f + i * dp(6), dp(2), p); } };
        dots.setContentDescription(tr("Menu"));
        dots.setBackground(new RippleDrawable(android.content.res.ColorStateList.valueOf(0x40ffffff), null, null));
        dots.setOnClickListener(this::more);
        line.addView(dots, new LinearLayout.LayoutParams(dp(48), dp(48)));
        head.addView(line);
        path = text("", 13, 0xffbcd0f5, "sans-serif");
        path.setSingleLine(); path.setEllipsize(TextUtils.TruncateAt.START); path.setPadding(dp(20), 0, dp(20), dp(10));
        head.addView(path);
        HorizontalScrollView hs = new HorizontalScrollView(this);
        hs.setHorizontalScrollBarEnabled(false);
        LinearLayout places = new LinearLayout(this);
        places.setPadding(dp(16), 0, dp(16), 0);
        String[] near = places();
        for (int i = 0; i < near.length; i += 2) {
            File f = near[i].isEmpty() ? Store.ROOT : new File(Store.ROOT, near[i]);
            if (i > 0 && !f.isDirectory()) continue;
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(-2, dp(32)); p.setMarginEnd(dp(8));
            TextView t = button(near[i + 1], 0xff1d3f8f, 0xffdce7fa, () -> go(f));
            t.setTextSize(13); t.setMinHeight(0); t.setPadding(dp(14), 0, dp(14), 0);
            places.addView(t, p);
        }
        hs.addView(places);
        head.addView(hs);
        root.addView(head);
        FrameLayout mid = new FrameLayout(this);
        list = new ListView(this);
        list.setDivider(null); list.setSelector(new ColorDrawable(0)); list.setAdapter(rows); list.setClipToPadding(false); list.setPadding(0, dp(6), 0, dp(6));
        list.setOnItemClickListener((l, v, i, id) -> { Item x = items.get(i); if (x.dir && marked.isEmpty()) go(x.file); else choose(x); });
        list.setOnItemLongClickListener((l, v, i, id) -> { hold(items.get(i)); return true; });
        mid.addView(list, new FrameLayout.LayoutParams(-1, -1));
        none = text("", 15, SOFT, "sans-serif");
        none.setGravity(Gravity.CENTER); none.setTextAlignment(View.TEXT_ALIGNMENT_CENTER);
        mid.addView(none, new FrameLayout.LayoutParams(-1, -1));
        root.addView(mid, new LinearLayout.LayoutParams(-1, 0, 1));
        foot = new LinearLayout(this);
        foot.setGravity(Gravity.CENTER_VERTICAL); foot.setPadding(dp(16), dp(10), dp(16), dp(10)); foot.setBackgroundColor(0xfff3f7fe); foot.setVisibility(View.GONE);
        root.addView(foot);
        setContentView(root);
    }
    @Override protected void onResume() { super.onResume(); fill(); }
    @Override protected void onStop() { super.onStop(); drop(); }
    private void drop() { pictures.clear(); synchronized (wanted) { wanted.clear(); } }
    @Override protected void onSaveInstanceState(Bundle b) { super.onSaveInstanceState(b); b.putString("dir", dir.getPath()); b.putInt("sort", sort); ArrayList<String> m = new ArrayList<>(); for (File f : marked) m.add(f.getPath()); b.putStringArrayList("marked", m); }
    @Override public void onBackPressed() { if (!up()) super.onBackPressed(); }
    /** One folder up; false at the top. */
    protected boolean up() { if (dir.equals(Store.ROOT) || dir.getParentFile() == null) return false; File c = dir; go(dir.getParentFile()); for (int i = 0; i < items.size(); i++) if (items.get(i).file.equals(c)) list.setSelection(Math.max(0, i - 3)); return true; }
    public void go(File d) { dir = d; drop(); fill(); list.setSelection(0); }
    public void fill() {
        while (!dir.isDirectory() && !dir.equals(Store.ROOT)) dir = dir.getParentFile();
        String[] l = dir.list();
        items.clear();
        if (l != null) for (String n : l) {
            if (n.startsWith(".")) continue;
            Item i = new Item();
            i.file = new File(dir, n); i.name = n;
            StructStat s = Store.stat(i.file);
            if (s == null) continue;
            i.dir = OsConstants.S_ISDIR(s.st_mode); i.size = s.st_size; i.time = s.st_mtim.tv_sec * 1000 + s.st_mtim.tv_nsec / 1000000; i.mime = i.dir ? "" : Store.mime(n);
            if (i.dir || shows(i)) items.add(i);
        }
        Collections.sort(items, (a, b) -> a.dir != b.dir ? (a.dir ? -1 : 1) : sort == NEW && a.time != b.time ? Long.compare(b.time, a.time) : sort == BIG && a.size != b.size && !a.dir ? Long.compare(b.size, a.size) : a.name.compareToIgnoreCase(b.name));
        String p = dir.getPath().substring(Math.min(dir.getPath().length(), Store.ROOT.getPath().length()));
        path.setText(tr("Storage") + p.replace("/", "  ›  "));
        none.setText(l == null ? tr("This folder can't be read") : tr("No files here yet"));
        none.setVisibility(items.isEmpty() ? View.VISIBLE : View.GONE);
        rows.notifyDataSetChanged();
    }
    public void refresh() { rows.notifyDataSetChanged(); }

    // ---- rows, each drawn by one view ----
    final class Adapter extends BaseAdapter {
        public int getCount() { return items.size(); }
        public Object getItem(int i) { return items.get(i); }
        public long getItemId(int i) { return i; }
        public View getView(int i, View v, ViewGroup p) { Row r = v != null ? (Row) v : new Row(); r.set(items.get(i)); return r; }
    }
    final class Row extends View {
        final TextPaint t = new TextPaint(1), s = new TextPaint(1);
        final Paint p = new Paint(3);
        final RectF q = new RectF();
        Item i;
        Row() { super(Browse.this); t.setTextSize(dp(15.5f)); t.setColor(INK); s.setTextSize(dp(12.5f)); s.setColor(SOFT); setBackground(new RippleDrawable(android.content.res.ColorStateList.valueOf(0x221f57c3), null, new ColorDrawable(-1))); }
        void set(Item x) { i = x; setContentDescription(x.name); setActivated(marked.contains(x.file)); invalidate(); }
        @Override protected void onMeasure(int w, int hh) { setMeasuredDimension(MeasureSpec.getSize(w), dp(62)); }
        @Override protected void onDraw(Canvas c) {
            boolean on = marked.contains(i.file);
            if (on) c.drawColor(0xffe8f0fe);
            boolean back = getLayoutDirection() == LAYOUT_DIRECTION_RTL;
            int z = dp(40), x = back ? getWidth() - dp(20) - z : dp(20), y = dp(11);
            q.set(x, y, x + z, y + z);
            Bitmap b = i.mime.startsWith("image/") ? picture(i) : null;
            if (on) { p.setColor(BLUE); c.drawCircle(q.centerX(), q.centerY(), z / 2f, p); p.setColor(-1); p.setStyle(Paint.Style.STROKE); p.setStrokeWidth(dp(2.4f)); c.drawLine(x + z * .3f, y + z * .52f, x + z * .44f, y + z * .66f, p); c.drawLine(x + z * .44f, y + z * .66f, x + z * .72f, y + z * .36f, p); p.setStyle(Paint.Style.FILL); }
            else if (b != null) { c.drawBitmap(b, null, q, p); p.setColor(0x26000000); p.setStyle(Paint.Style.STROKE); p.setStrokeWidth(1); c.drawRect(q, p); p.setStyle(Paint.Style.FILL); p.setColor(-1); }
            else icon(c, i, q, p, s);
            int w = getWidth() - z - dp(56), l = back ? x - dp(16) : x + z + dp(16);
            Paint.Align a = back ? Paint.Align.RIGHT : Paint.Align.LEFT; t.setTextAlign(a); s.setTextAlign(a);
            c.drawText(TextUtils.ellipsize(i.name, t, w, TextUtils.TruncateAt.MIDDLE).toString(), l, dp(28), t);
            c.drawText(i.line(), l, dp(47), s);
        }
    }
    /** A folder, or a sheet with the ending of the name on it. */
    public static void icon(Canvas c, Item i, RectF q, Paint p, Paint s) {
        float x = q.left, y = q.top, z = q.width();
        if (i.dir) {
            p.setColor(0xff7fa8ec); c.drawRoundRect(x + z * .06f, y + z * .16f, x + z * .52f, y + z * .5f, z * .08f, z * .08f, p);
            p.setColor(0xffa9c6f6); c.drawRoundRect(x + z * .06f, y + z * .27f, x + z * .94f, y + z * .86f, z * .09f, z * .09f, p);
            return;
        }
        p.setColor(i.mime.startsWith("image/") ? 0xffcfe3d6 : i.mime.startsWith("video/") ? 0xffe6d8f5 : i.mime.startsWith("audio/") ? 0xfffbe3cc : LIGHT);
        c.drawRoundRect(x + z * .12f, y + z * .04f, x + z * .88f, y + z * .96f, z * .1f, z * .1f, p);
        int k = i.name.lastIndexOf('.');
        String e = k > 0 && i.name.length() - k <= 5 ? i.name.substring(k + 1).toUpperCase(Locale.ROOT) : "";
        float o = s.getTextSize(); int color = s.getColor(); Paint.Align al = s.getTextAlign();
        s.setTextSize(z * (e.length() > 3 ? .24f : .28f)); s.setColor(DEEP); s.setTextAlign(Paint.Align.CENTER);
        c.drawText(e, x + z / 2, y + z * .6f, s);
        s.setTextSize(o); s.setColor(color); s.setTextAlign(al);
    }

    // ---- small pictures of the rows that are on screen ----
    static final int KEEP = 20;
    final LinkedHashMap<File, Bitmap> pictures = new LinkedHashMap<File, Bitmap>(16, .75f, true) { @Override protected boolean removeEldestEntry(Map.Entry<File, Bitmap> e) { return size() > KEEP; } };
    final ArrayDeque<File> wanted = new ArrayDeque<>();
    Thread painter;
    Bitmap picture(Item i) {
        if (pictures.containsKey(i.file)) return pictures.get(i.file);
        synchronized (wanted) {
            wanted.remove(i.file); wanted.addFirst(i.file);
            while (wanted.size() > 12) wanted.removeLast();
            // the thread ends when there is nothing left to do
            if (painter == null) { painter = new Thread(this::paint, "thumbnails"); painter.setPriority(Thread.MIN_PRIORITY); painter.start(); }
        }
        return null;
    }
    private void paint() {
        while (true) {
            File f;
            synchronized (wanted) { f = wanted.pollFirst(); if (f == null) { painter = null; return; } }
            Bitmap b = small(f, dp(40));
            h.post(() -> { if (f.getParentFile().equals(dir)) { pictures.put(f, b); if (b != null) list.invalidateViews(); } });
        }
    }
    /** A square piece of a picture, without having the whole picture in memory if there is a way around it. */
    public static Bitmap small(File f, int px) {
        try (FileInputStream in = new FileInputStream(f)) {
            BitmapFactory.Options o = new BitmapFactory.Options();
            o.inJustDecodeBounds = true;
            BitmapFactory.decodeFileDescriptor(in.getFD(), null, o);
            if (o.outWidth <= 0) return null;
            Bitmap b = null;
            int turn = 0;
            if ("image/jpeg".equals(o.outMimeType)) {
                Exif e = new Exif(f);
                turn = e.turn;
                if (e.small != null) b = BitmapFactory.decodeByteArray(e.small, 0, e.small.length);
            }
            if (b == null) {
                // a picture that would need more memory than there is stays a sheet
                if (!"image/png".equals(o.outMimeType) && (long) o.outWidth * o.outHeight > 2_600_000) return null;
                o.inJustDecodeBounds = false; o.inPreferredConfig = Bitmap.Config.RGB_565;
                o.inSampleSize = Math.max(1, Math.min(o.outWidth, o.outHeight) / px);
                in.getChannel().position(0);
                b = BitmapFactory.decodeFileDescriptor(in.getFD(), null, o);
            }
            if (b == null) return null;
            Bitmap r = Bitmap.createBitmap(px, px, Bitmap.Config.RGB_565);
            Canvas c = new Canvas(r);
            c.drawColor(0xffeef3fc);
            int m = Math.min(b.getWidth(), b.getHeight());
            c.rotate(turn, px / 2f, px / 2f);
            c.drawBitmap(b, new Rect((b.getWidth() - m) / 2, (b.getHeight() - m) / 2, (b.getWidth() + m) / 2, (b.getHeight() + m) / 2), new Rect(0, 0, px, px), new Paint(3));
            b.recycle();
            return r;
        } catch (IOException | RuntimeException e) { return null; }
    }
    /** What the notes in a photo say: which way is up, and the small picture inside. The rest of them is for the media store. */
    public static final class Exif {
        public int turn; byte[] small;
        /** Date and time, the parts of a second and the zone; the time that satellites said (ms); then how it was taken, and what a program for photos has written */
        String taken, sub, zone, says; long gps; double open, stop; int iso, scene = -1; byte[] xmp;
        /** Where the numbers for the place are: position in the file and length, one after the other */
        final ArrayList<int[]> place = new ArrayList<>();
        private byte[] d; private boolean le; private int file, start, len;
        private static final byte[] XMP = "http://ns.adobe.com/xap/1.0/\0".getBytes();
        private int u(int o, int n) { int v = 0; for (int i = 0; i < n; i++) v |= (d[o + (le ? i : n - 1 - i)] & 255) << 8 * i; return v; }
        public Exif(File f) { this(f, false); }
        Exif(File f, boolean all) {
            try (RandomAccessFile r = new RandomAccessFile(f, "r")) {
                byte[] h = new byte[4];
                long at = 2;
                boolean done = false;
                for (int k = 0; k < (all ? 20 : 8); k++) {
                    r.seek(at); r.readFully(h);
                    int n = (h[2] & 255) << 8 | h[3] & 255;
                    if ((h[0] & 255) != 255 || (h[1] & 255) == 0xda) return;
                    if ((h[1] & 255) == 0xe1 && n > 32) {
                        d = new byte[n - 2]; r.readFully(d);
                        if (d[0] == 'E' && d[1] == 'x' && !done) { done = true; file = (int) at + 4; try { notes(all); } catch (RuntimeException e) { } if (!all) return; }
                        else if (all && xmp == null && d.length > XMP.length && Arrays.equals(Arrays.copyOf(d, XMP.length), XMP)) { xmp = Arrays.copyOfRange(d, XMP.length, d.length); blank((int) at + 4 + XMP.length); }
                        d = null;
                    }
                    at += 2 + n;
                }
            } catch (IOException | RuntimeException e) { } finally { d = null; }
        }
        /** What a program for photos has written about the place, exif:GPSLatitude="..." or <exif:GPSLatitude>...</exif:GPSLatitude>, is left out of {xmp}. {from}: where that begins in the file */
        private void blank(int from) {
            String x = new String(xmp, java.nio.charset.StandardCharsets.ISO_8859_1);
            for (int i = 0; (i = x.indexOf("exif:GPS", i)) >= 0; ) {
                int a = i, n = x.length(); while (a < n && (Character.isLetterOrDigit(x.charAt(a)) || x.charAt(a) == ':')) a++;
                int e = a; while (e < n && x.charAt(e) <= ' ') e++;
                if (e < n && x.charAt(e) == '=') { e++; while (e < n && x.charAt(e) <= ' ') e++; e = e < n ? x.indexOf(x.charAt(e), e + 1) : -1; }
                else if (i > 0 && x.charAt(i - 1) == '<') { e = x.indexOf("</" + x.substring(i, a), a); if (e >= 0) e = x.indexOf('>', e); i--; }
                else { i = a; continue; }
                e = e < 0 ? n : e + 1;
                Arrays.fill(xmp, i, e, (byte) ' ');
                place.add(new int[] { from + i, e - i });
                i = e;
            }
        }
        private void notes(boolean all) {
            le = d[6] == 'I';
            int at = 6 + u(10, 4);
            for (int k = 0; k < 2 && at > 6; k++) { int next = list(at, k, all); at = next == 0 ? 0 : 6 + next; }
            if (len > 0 && start > 0) small = Arrays.copyOfRange(d, 6 + start, 6 + start + len);
        }
        private String text(int e) { int n = u(e + 4, 4), o = n > 4 ? 6 + u(e + 8, 4) : e + 8; while (n > 0 && d[o + n - 1] <= ' ') n--; return n == 0 ? null : new String(d, o, n, java.nio.charset.StandardCharsets.UTF_8); }
        private double ratio(int o) { long a = u(o, 4) & 0xffffffffL, b = u(o + 4, 4) & 0xffffffffL; return b == 0 ? 0 : (double) a / b; }
        /** 0 the picture, 1 the small one, 2 how it was taken, 3 where. Returns where the next one is. */
        private int list(int at, int which, boolean all) {
            int n = u(at, 2), deep = 0, where = 0; String day = null; long clock = -1;
            for (int i = 0; i < n; i++) {
                int e = at + 2 + 12 * i, tag = u(e, 2), far = 6 + u(e + 8, 4);
                switch (which << 16 | tag) {
                    case 0x112: { int o = u(e + 8, 2); turn = o == 3 ? 180 : o == 6 ? 90 : o == 8 ? 270 : 0; break; }
                    case 0x10e: if (all) says = text(e); break;
                    case 0x8769: deep = far; break;
                    case 0x8825: where = far; break;
                    case 0x10201: start = far - 6; break;
                    case 0x10202: len = u(e + 8, 4); break;
                    case 0x29003: taken = text(e); break;
                    case 0x29291: sub = text(e); break;
                    case 0x29011: zone = text(e); break;
                    case 0x2829a: open = ratio(far); break;
                    case 0x2829d: stop = ratio(far); break;
                    case 0x28827: iso = u(e + 8, 2); break;
                    case 0x2a406: scene = u(e + 8, 2); break;
                    case 0x3001d: day = text(e); break;
                    case 0x30007: clock = (long) ((ratio(far) * 3600 + ratio(far + 8) * 60 + ratio(far + 16)) * 1000); break;
                }
                if (which == 3) {
                    int type = u(e + 2, 2), size = u(e + 4, 4) * (type == 5 || type == 10 || type == 12 ? 8 : type == 4 || type == 9 ? 4 : type == 3 || type == 8 ? 2 : 1);
                    if (tag != 0) place.add(size > 4 ? new int[] { file + far, size } : new int[] { file + e + 8, 4 });
                }
            }
            if (all && deep > 6) try { list(deep, 2, true); } catch (RuntimeException e) { }
            if (all && where > 6) try { list(where, 3, true); } catch (RuntimeException e) { }
            if (day != null && clock >= 0) { long t = Inside.time(day + " 00:00:00"); if (t > 0) gps = t + clock; }
            return u(at + 2 + 12 * n, 4);
        }
    }
}
