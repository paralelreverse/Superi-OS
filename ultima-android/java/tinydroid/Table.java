package tinydroid;

import android.content.*;
import android.database.*;
import android.database.sqlite.*;
import android.net.Uri;
import android.os.*;
import java.io.File;
import java.util.*;

/**
 * A provider of the system that is a few tables: people, calendars, calls, messages. Until an app writes something there is no file, only empty tables in memory while
 * somebody asks; a few seconds later nothing of it is left open. All apps see the same file, as on a phone.
 */
abstract class Table extends ContentProvider {
    private final String name;
    private SQLiteDatabase d;
    private boolean real;
    /** How many are at work now, and what has changed meanwhile: whoever listens hears it once, when all of it is there. */
    private int busy;
    private final LinkedHashSet<Uri> news = new LinkedHashSet<>();
    private Handler h;
    private final HashMap<String, Set<String>> columns = new HashMap<>();
    private final Runnable shut = () -> { synchronized (Table.this) { if (busy == 0 && d != null) { d.close(); d = null; } } };

    Table(String name) { this.name = name; }
    abstract void make(SQLiteDatabase d);
    @Override public boolean onCreate() { return true; }

    interface Work<T> { T with(SQLiteDatabase d); }
    private synchronized SQLiteDatabase open(boolean write) {
        File f = new File("/data/system", name + ".db");
        // (whoever still reads the empty ones has a hold on them)
        if (d != null && !real && (write || f.exists())) { d.close(); d = null; }
        if (d == null) {
            real = write || f.exists();
            SQLiteDatabase n = real ? SQLiteDatabase.openOrCreateDatabase(f, null) : SQLiteDatabase.create(null);
            if (n.getVersion() == 0) { n.beginTransaction(); try { make(n); n.setVersion(1); n.setTransactionSuccessful(); } finally { n.endTransaction(); } }
            d = n;
        }
        d.acquireReference();
        busy++;
        return d;
    }
    private void done(SQLiteDatabase was) {
        was.releaseReference();
        Uri[] n = {};
        synchronized (this) {
            if (--busy > 0) return;
            synchronized (news) { if (!news.isEmpty()) { n = news.toArray(n); news.clear(); } }
            if (h == null) h = new Handler(Looper.getMainLooper());
            h.removeCallbacks(shut); h.postDelayed(shut, 8000);
        }
        for (Uri u : n) getContext().getContentResolver().notifyChange(u, null);
    }
    <T> T read(Work<T> w) { SQLiteDatabase d = open(false); try { return w.with(d); } finally { done(d); } }
    /** All of it or nothing */
    <T> T write(Work<T> w) {
        SQLiteDatabase d = open(true);
        try { d.beginTransaction(); try { T r = w.with(d); d.setTransactionSuccessful(); return r; } finally { d.endTransaction(); } } finally { done(d); }
    }
    /** Called by somebody who writes. As in `columns`, he has the only way to the tables and must not wait for one who holds this provider and waits for that. */
    void changed(Uri... u) { synchronized (news) { news.addAll(Arrays.asList(u)); } }
    @Override public ContentProviderResult[] applyBatch(ArrayList<ContentProviderOperation> l) throws OperationApplicationException {
        SQLiteDatabase d = open(true);
        try { d.beginTransaction(); try { ContentProviderResult[] r = super.applyBatch(l); d.setTransactionSuccessful(); return r; } finally { d.endTransaction(); } } finally { done(d); }
    }
    @Override public int bulkInsert(Uri u, ContentValues[] v) { return write(d -> super.bulkInsert(u, v)); }

    // ---- who may ----
    /** The app is in this process, and ContentProvider never doubts its own process. */
    void need(boolean write, Uri u) {
        String p = write ? getWritePermission() : getReadPermission();
        if (p != null && Binder.getCallingUid() >= 10000 && getContext().checkPermission(p, Binder.getCallingPid(), Binder.getCallingUid()) != 0)
            throw new SecurityException("Permission Denial: " + (write ? "writing " : "reading ") + getClass().getName() + " uri " + u + " from pid=" + Binder.getCallingPid() + ", uid=" + Binder.getCallingUid() + " requires " + p + ", or grantUriPermission()");
    }

    // ---- questions ----
    private static boolean plain(String c) { for (int i = 0; i < c.length(); i++) if (!(Character.isLetterOrDigit(c.charAt(i)) || c.charAt(i) == '_')) return false; return !c.isEmpty() && !Character.isDigit(c.charAt(0)); }
    /** The columns of a table or view */
    Set<String> columns(SQLiteDatabase d, String of) {
        Set<String> s;
        synchronized (columns) { s = columns.get(of); }
        // nobody asks the tables with a lock in his hand
        if (s == null) { s = new HashSet<>(); try (Cursor c = d.rawQuery("SELECT * FROM " + of + " LIMIT 0", null)) { s.addAll(Arrays.asList(c.getColumnNames())); } synchronized (columns) { columns.put(of, s); } }
        return s;
    }
    /** The app's values stay as they are; yes and no are numbers here. */
    static ContentValues own(ContentValues v) { ContentValues r = v == null ? new ContentValues() : new ContentValues(v); for (String k : r.keySet().toArray(new String[0])) if (r.get(k) instanceof Boolean) r.put(k, r.getAsBoolean(k) ? 1 : 0); return r; }
    static boolean none(String s) { return s == null || s.trim().isEmpty(); }
    static String and(String a, String b) { return none(b) ? none(a) ? "1" : a : none(a) ? b : a + " AND (" + b + ")"; }
    static String str(String s) { return DatabaseUtils.sqlEscapeString(s); }
    static boolean yes(Uri u, String k) { String v = u.getQueryParameter(k); return "1".equals(v) || "true".equalsIgnoreCase(v); }
    static long num(String s) { try { return Long.parseLong(s); } catch (RuntimeException e) { return -1; } }
    static String seg(List<String> s, int i) { return i < s.size() ? s.get(i) : ""; }
    /** {of}: a view, its rows that this is about, and what the app adds. A column that nobody has here is empty. */
    Cursor ask(Uri u, String of, String where, String[] p, String sel, String[] args, String group, String sort) { return ask(u, of, of, where, p, sel, args, group, sort); }
    /** {like}: a view with the same columns, if {of} is made for this question only */
    Cursor ask(Uri u, String of, String like, String where, String[] p, String sel, String[] args, String group, String sort) {
        return read(d -> {
            StringBuilder s = new StringBuilder("SELECT ");
            if (yes(u, "distinct")) s.append("DISTINCT ");
            Set<String> k = columns(d, like);
            if (p == null || p.length == 0) s.append('*');
            else for (int i = 0; i < p.length; i++) { if (i > 0) s.append(','); if ("_count".equals(p[i])) s.append("COUNT(*) AS _count"); else { if (plain(p[i]) && !k.contains(p[i])) s.append("NULL AS "); s.append(p[i]); } }
            s.append(" FROM ").append(of).append(" WHERE ").append(and(where, sel));
            if (group != null) s.append(" GROUP BY ").append(group);
            if (!none(sort)) s.append(" ORDER BY ").append(sort);
            String l = u.getQueryParameter("limit");
            if (num(l) >= 0) s.append(" LIMIT ").append(num(l));
            Cursor c = Kept.of(d.rawQuery(s.toString(), args), d);
            c.setNotificationUri(getContext().getContentResolver(), u.buildUpon().clearQuery().build());
            return c;
        });
    }
    /** The numbers of the rows that this is about */
    long[] ids(SQLiteDatabase d, String of, String col, String where, String[] args) {
        try (Cursor c = d.rawQuery("SELECT DISTINCT " + col + " FROM " + of + " WHERE " + and(where, null), args)) { long[] r = new long[c.getCount()]; for (int i = 0; c.moveToNext(); i++) r[i] = c.getLong(0); return r; }
    }
    static String in(long[] l) { StringBuilder s = new StringBuilder("("); for (int i = 0; i < l.length; i++) s.append(i > 0 ? "," : "").append(l[i]); return s.append(')').toString(); }
    static String one(SQLiteDatabase d, String q, String... args) { try (Cursor c = d.rawQuery(q, args)) { return c.moveToFirst() ? c.getString(0) : null; } }
    /** What a table can hold of it */
    ContentValues fit(SQLiteDatabase d, String table, ContentValues v) {
        ContentValues r = new ContentValues();
        Set<String> k = columns(d, table);
        if (v != null) for (Map.Entry<String, Object> e : v.valueSet()) if (k.contains(e.getKey())) { Object o = e.getValue(); if (o == null) r.putNull(e.getKey()); else if (o instanceof byte[]) r.put(e.getKey(), (byte[]) o); else if (o instanceof Boolean) r.put(e.getKey(), (Boolean) o ? 1 : 0); else r.put(e.getKey(), o.toString()); }
        return r;
    }
    /** An answer keeps the tables open as long as it has not read all of them. */
    static final class Kept extends CursorWrapper {
        private SQLiteDatabase d;
        private Kept(Cursor c) { super(c); }
        static Cursor of(Cursor c, SQLiteDatabase d) {
            Kept k = new Kept(c);
            int n = c.getCount();
            CursorWindow w = ((AbstractWindowedCursor) c).getWindow();
            if (n > 0 && (w == null || w.getStartPosition() != 0 || w.getNumRows() != n)) { d.acquireReference(); k.d = d; }
            return k;
        }
        // as in Media.Rows
        @Override public void deactivate() { }
        @Override public boolean requery() { return !isClosed(); }
        @Override public void close() { super.close(); SQLiteDatabase x = d; d = null; if (x != null) x.releaseReference(); }
    }
}
