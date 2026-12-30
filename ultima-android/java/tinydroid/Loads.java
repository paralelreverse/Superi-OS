package tinydroid;

import android.app.DownloadManager;
import android.content.*;
import android.database.*;
import android.database.sqlite.*;
import android.net.Uri;
import android.os.*;
import java.io.*;
import java.net.*;
import java.util.*;
import java.util.concurrent.*;

import static tinydroid.Sys.tr;

/** What DownloadManager talks to: a small table on disk, and threads that live as long as there is something to fetch. */
public final class Loads extends ContentProvider {
    private static final String[] COLS = { "_id INTEGER PRIMARY KEY AUTOINCREMENT", "_data", "uri", "title", "description", "mimetype", "hint", "destination INTEGER DEFAULT 2", "status INTEGER DEFAULT 190", "control INTEGER DEFAULT 0", "total_bytes INTEGER DEFAULT -1", "current_bytes INTEGER DEFAULT 0", "lastmod INTEGER", "visibility INTEGER DEFAULT 0", "mediaprovider_uri", "mediastore_uri", "allow_write INTEGER DEFAULT 0", "notificationpackage", "is_visible_in_downloads_ui INTEGER DEFAULT 1", "allowed_network_types INTEGER", "allow_roaming INTEGER", "allow_metered INTEGER", "flags INTEGER", "is_public_api INTEGER", "scanned INTEGER", "deleted INTEGER DEFAULT 0", "numfailed INTEGER DEFAULT 0", "etag", "errorMsg", "headers" };
    private static final String FROM = "(SELECT *, title AS _display_name, total_bytes AS _size, mimetype AS mime_type, lastmod AS last_modified, _data AS local_filename, mimetype AS media_type, total_bytes AS total_size, lastmod AS last_modified_timestamp, current_bytes AS bytes_so_far, 'placeholder' AS local_uri, 'placeholder' AS reason FROM d)";
    /** Fetches two at a time */
    private ThreadPoolExecutor pool;
    private final Set<Long> busy = Collections.synchronizedSet(new HashSet<>());

    interface Work<T> { T with(SQLiteDatabase d); }
    private synchronized <T> T db(Work<T> w) { SQLiteDatabase d = open(); try { return w.with(d); } finally { d.close(); } }
    private SQLiteDatabase open() {
        File f = new File("/data/user_de/0/" + Pm.get().app.packageName, "downloads.db");
        f.getParentFile().mkdirs();
        SQLiteDatabase d = SQLiteDatabase.openOrCreateDatabase(f, null);
        if (d.getVersion() == 0) {
            StringBuilder q = new StringBuilder("CREATE TABLE IF NOT EXISTS d(").append(COLS[0]);
            for (int i = 1; i < COLS.length; i++) q.append(',').append(COLS[i]);
            d.execSQL(q.append(')').toString());
            d.setVersion(1);
        }
        return d;
    }
    private static boolean known(String c) { for (String s : COLS) if (s.equals(c) || s.startsWith(c + " ")) return true; return false; }

    /** What was under way when the app was left goes on. */
    @Override public boolean onCreate() {
        if (new File("/data/user_de/0/" + Pm.get().app.packageName, "downloads.db").exists()) db(d -> { try (Cursor c = d.rawQuery("SELECT _id FROM d WHERE status BETWEEN 190 AND 196 AND control=0", null)) { while (c.moveToNext()) fetch(c.getLong(0)); } return null; });
        return true;
    }
    private synchronized void fetch(long id) {
        if (!busy.add(id)) return;
        if (pool == null) { pool = new ThreadPoolExecutor(2, 2, 2, TimeUnit.SECONDS, new LinkedBlockingQueue<>(), r -> { Thread t = new Thread(r, "download"); t.setPriority(3); return t; }); pool.allowCoreThreadTimeOut(true); }
        pool.execute(() -> {
            boolean good = false;
            try { run(id); good = true; } catch (RuntimeException e) { android.util.Log.w("tinydroid", "download", e); } finally { synchronized (this) { busy.remove(id); } }
            // somebody has asked for it again when it was over, but still in the list
            if (good) try (Cursor c = query(Uri.parse("content://downloads/all_downloads/" + id), new String[] { "_id" }, "status=190 AND control=0", null, null)) { if (c.moveToFirst()) fetch(id); }
        });
    }
    private static long number(Uri u) { try { return Long.parseLong(u.getLastPathSegment()); } catch (RuntimeException e) { return -1; } }
    private static String where(Uri u, String sel) { long i = number(u); return (i >= 0 ? "_id=" + i : "1") + (sel == null || sel.isEmpty() ? "" : " AND (" + sel + ")"); }
    private void changed(long id) { getContext().getContentResolver().notifyChange(Uri.parse("content://downloads/all_downloads/" + id), null); getContext().getContentResolver().notifyChange(Uri.parse("content://downloads/my_downloads/" + id), null); }

    @Override public synchronized Cursor query(Uri u, String[] p, String sel, String[] args, String sort) {
        SQLiteDatabase d = open();
        Cursor c = null;
        try { c = d.rawQuery("SELECT " + (p == null ? "*" : String.join(",", p)) + " FROM " + FROM + " WHERE " + where(u, sel) + (sort == null ? "" : " ORDER BY " + sort), args); return Media.Rows.of(c, d); } finally { if (c == null) d.close(); }
    }
    @Override public String getType(Uri u) { try (Cursor c = query(u, new String[] { "mimetype" }, null, null, null)) { return number(u) >= 0 && c.moveToFirst() ? c.getString(0) : "vnd.android.cursor.dir/download"; } }
    @Override public Uri insert(Uri u, ContentValues v) {
        ContentValues r = new ContentValues();
        StringBuilder h = new StringBuilder();
        for (String k : v.keySet()) { if (known(k)) r.put(k, v.getAsString(k)); else if (k.startsWith("http_header_")) h.append(v.getAsString(k)).append('\n'); }
        r.put("headers", h.toString());
        r.put("lastmod", System.currentTimeMillis());
        boolean done = Integer.valueOf(6).equals(v.getAsInteger("destination"));
        if (!done) r.put("status", 190);
        long id = db(d -> d.insertOrThrow("d", null, r));
        if (!done) fetch(id);
        return ContentUris.withAppendedId(u, id);
    }
    @Override public int update(Uri u, ContentValues v, String sel, String[] args) {
        ContentValues r = new ContentValues();
        for (String k : v.keySet()) if (known(k)) r.put(k, v.getAsString(k));
        if (r.size() == 0) return 0;
        ArrayList<Long> go = new ArrayList<>();
        int n = db(d -> { int k = d.update("d", r, where(u, sel), args); try (Cursor c = d.rawQuery("SELECT _id FROM d WHERE status BETWEEN 190 AND 196 AND control=0", null)) { while (c.moveToNext()) go.add(c.getLong(0)); } return k; });
        for (long i : go) fetch(i);
        return n;
    }
    @Override public int delete(Uri u, String sel, String[] args) {
        return db(d -> {
            try (Cursor c = d.rawQuery("SELECT _data, destination FROM " + FROM + " WHERE " + where(u, sel), args)) { while (c.moveToNext()) if (c.getString(0) != null) new File(c.getString(0)).delete(); }
            return d.delete("d", where(u, sel), args);
        });
    }
    @Override public ParcelFileDescriptor openFile(Uri u, String mode) throws FileNotFoundException {
        try (Cursor c = query(u, new String[] { "_data" }, null, null, null)) {
            if (number(u) < 0 || !c.moveToFirst() || c.getString(0) == null) throw new FileNotFoundException("No download at " + u);
            return ParcelFileDescriptor.open(new File(c.getString(0)), ParcelFileDescriptor.parseMode(mode));
        }
    }
    @Override public Bundle call(String m, String arg, Bundle x) {
        if (m.equals("create_external_public_dir") && x != null) new File(Store.ROOT, Store.clean(x.getString("dir_type", "Download"))).mkdirs();
        return new Bundle();
    }

    // ---- fetching ----
    private boolean set(long id, Object... kv) { ContentValues v = new ContentValues(); for (int i = 0; i < kv.length; i += 2) v.put((String) kv[i], kv[i + 1] == null ? null : String.valueOf(kv[i + 1])); v.put("lastmod", System.currentTimeMillis()); boolean r = db(d -> d.update("d", v, "_id=" + id, null)) > 0; changed(id); return r; }
    private static String guess(String url, String disp, String mime) {
        String n = null;
        if (disp != null) { int i = disp.toLowerCase(Locale.ROOT).indexOf("filename="); if (i >= 0) { n = disp.substring(i + 9).trim(); int e = n.indexOf(';'); if (e > 0) n = n.substring(0, e); n = n.replace("\"", ""); } }
        if (n == null || n.isEmpty()) n = Uri.parse(url).getLastPathSegment();
        if (n == null || n.isEmpty()) n = "download";
        return n;
    }
    private void run(long id) {
        String url, hint, head, title, mime, data; int dest, show; long have;
        try (Cursor c = query(Uri.parse("content://downloads/all_downloads/" + id), new String[] { "uri", "hint", "headers", "title", "mimetype", "_data", "destination", "visibility", "etag" }, null, null, null)) {
            if (!c.moveToFirst()) return;
            url = c.getString(0); hint = c.getString(1); head = c.getString(2); title = c.getString(3); mime = c.getString(4); data = c.getString(5); dest = c.getInt(6); show = c.getInt(7);
        }
        if (!Misc.online()) { set(id, "status", 195); return; }
        int bad = 491;
        String why = "";
        for (int turn = 0; turn < 4; turn++) {
            if (turn > 0) { set(id, "status", 194); try { Thread.sleep(700L << turn); } catch (InterruptedException e) { return; } }
            HttpURLConnection c = null;
            try {
                have = data != null ? new File(data).length() : 0;
                c = (HttpURLConnection) new URL(url).openConnection();
                c.setConnectTimeout(20000); c.setReadTimeout(20000);
                c.setRequestProperty("User-Agent", "AndroidDownloadManager/11 (Linux; U; Android 11; Tinydroid Build/TINYDROID)");
                c.setRequestProperty("Accept-Encoding", "identity");
                if (head != null) for (String l : head.split("\n")) { int i = l.indexOf(':'); if (i > 0) c.setRequestProperty(l.substring(0, i).trim(), l.substring(i + 1).trim()); }
                if (have > 0) c.setRequestProperty("Range", "bytes=" + have + "-");
                int st = c.getResponseCode();
                if (st == 416 && have > 0) { new File(data).delete(); continue; }
                if (st >= 500 && turn < 3) { bad = st; continue; }
                if (st != 200 && st != 206) { bad = st >= 300 && st < 400 ? 497 : st; why = c.getResponseMessage(); break; }
                if (st == 200) have = 0;
                if (mime == null && c.getContentType() != null) { mime = c.getContentType(); int i = mime.indexOf(';'); if (i > 0) mime = mime.substring(0, i); mime = mime.trim(); }
                if (data == null) {
                    File f = hint != null ? Media.real(Uri.parse(hint).getPath()) : new File(dest == 0 ? Store.DOWN : new File("/data/user/0/" + Pm.get().app.packageName, "cache/downloads"), Store.clean(guess(c.getURL().toString(), c.getHeaderField("Content-Disposition"), mime)));
                    f.getParentFile().mkdirs();
                    f = Store.reserve(f.getParentFile(), hint != null ? null : mime, f.getName());
                    data = f.getPath();
                }
                if (title == null || title.isEmpty()) title = new File(data).getName();
                long len = c.getContentLengthLong(), n = have, last = 0;
                if (!set(id, "status", 192, "_data", data, "mimetype", mime, "title", title, "total_bytes", len < 0 ? -1 : len + have, "current_bytes", n)) { new File(data).delete(); return; }
                byte[] b = new byte[64 << 10];
                try (InputStream i = c.getInputStream(); OutputStream o = new FileOutputStream(data, have > 0)) {
                    int k;
                    while ((k = i.read(b)) > 0) {
                        o.write(b, 0, k); n += k;
                        long now = SystemClock.uptimeMillis();
                        // somebody may have taken it off the list
                        if (now - last > 500) { last = now; if (!set(id, "current_bytes", n)) { new File(data).delete(); return; } }
                    }
                }
                if (len >= 0 && n < len + have) { bad = 495; continue; }
                if (!set(id, "status", 200, "current_bytes", n, "total_bytes", n)) { new File(data).delete(); return; }
                String t = title;
                if (show == 1 || show == 3) Store.toast(tr("Downloaded: {0}", t));
                done(id);
                return;
            } catch (MalformedURLException | ClassCastException e) { bad = 400; why = String.valueOf(e.getMessage()); break; }
            catch (IOException e) { bad = 495; why = e.toString(); }
            finally { if (c != null) c.disconnect(); }
        }
        set(id, "status", bad, "errorMsg", why);
        if (show == 1 || show == 3 || show == 0) Store.toast(tr("Couldn't download {0}", title == null ? url : title));
        done(id);
    }
    private static void done(long id) {
        Intent i = new Intent(DownloadManager.ACTION_DOWNLOAD_COMPLETE).setPackage(Pm.get().app.packageName).putExtra(DownloadManager.EXTRA_DOWNLOAD_ID, id);
        new Handler(Looper.getMainLooper()).post(() -> { Am a = Am.get(); a.broadcastIntentWithFeature(null, null, i, null, null, 0, null, null, null, 0, null, false, false, 0); });
    }
}
