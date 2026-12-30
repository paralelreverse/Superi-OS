// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.ContentValues;
import android.database.Cursor;
import android.database.sqlite.*;
import android.os.*;
import android.provider.MediaStore;
import java.io.File;
import java.util.*;

/**
 * The table behind the media store, and how it keeps up with the folders. The runtime says which files have changed since the last question; only the
 * first question of a process looks through all folders. What is inside of the files is read when somebody asks for it, once. The file is open while
 * somebody asks and a few seconds longer.
 * Whoever writes holds the monitor of this object before anything else: then nobody waits for the monitor who has the tables.
 */
final class Index {
    static final int NONE = 0, IMAGE = 1, AUDIO = 2, VIDEO = 3, LIST = 4, SUBTITLE = 5, DOCUMENT = 6;
    static final String ROOT = Store.ROOT.getPath(), SHELL = "com.android.shell";
    private static final int FOLDER = 0x3001, MOST = 40000, DEEPEST = 12;
    /** What a path says, in this order in row(); then what the file system says */
    private static final String[] PATH = { "_data", "_display_name", "title", "mime_type", "media_type", "format", "parent", "bucket_id", "bucket_display_name", "relative_path", "is_download", "is_pending", "is_trashed", "date_expires", "artist", "album", "is_music", "is_ringtone", "is_alarm", "is_notification", "is_podcast", "is_audiobook", "_size", "date_modified", "_mtime" };
    private static final int KIND = 4, SIZE = 22;
    private static final String TABLES =
        "CREATE TABLE files(_id INTEGER PRIMARY KEY AUTOINCREMENT, _data TEXT, _size INTEGER, _display_name TEXT, title TEXT, mime_type TEXT, media_type INTEGER, format INTEGER, parent INTEGER, date_added INTEGER, date_modified INTEGER, datetaken INTEGER, date_expires INTEGER,"
        + " is_drm INTEGER, is_pending INTEGER DEFAULT 0, is_trashed INTEGER DEFAULT 0, is_favorite INTEGER DEFAULT 0, is_download INTEGER DEFAULT 0, width INTEGER, height INTEGER, resolution TEXT, orientation INTEGER, owner_package_name TEXT, volume_name TEXT DEFAULT 'external_primary', relative_path TEXT, bucket_id INTEGER, bucket_display_name TEXT, group_id INTEGER,"
        + " document_id TEXT, instance_id TEXT, original_document_id TEXT, generation_added INTEGER DEFAULT 0, generation_modified INTEGER DEFAULT 0, xmp BLOB, cd_track_number TEXT, album TEXT, artist TEXT, author TEXT, composer TEXT, genre TEXT, year INTEGER, duration INTEGER, num_tracks INTEGER, writer TEXT, album_artist TEXT, disc_number TEXT, compilation TEXT, bitrate INTEGER, capture_framerate REAL,"
        + " picasa_id TEXT, isprivate INTEGER, latitude REAL, longitude REAL, mini_thumb_magic INTEGER, description TEXT, exposure_time TEXT, f_number TEXT, iso INTEGER, scene_capture_type INTEGER, tags TEXT, category TEXT, language TEXT, bookmark INTEGER, color_standard INTEGER, color_transfer INTEGER, color_range INTEGER,"
        + " title_key TEXT, artist_id INTEGER, artist_key TEXT, album_id INTEGER, album_key TEXT, track INTEGER, is_music INTEGER, is_podcast INTEGER, is_ringtone INTEGER, is_alarm INTEGER, is_notification INTEGER, is_audiobook INTEGER, genre_id INTEGER, genre_key TEXT, title_resource_uri TEXT, name TEXT, download_uri TEXT, referer_uri TEXT,"
        // when the file was changed (ms), whether it has been there at all, and how much of it has been read: 1 what lists show, 2 all
        + " _mtime INTEGER, _here INTEGER DEFAULT 0, _deep INTEGER DEFAULT 0);"
        + "CREATE UNIQUE INDEX files_data ON files(_data);CREATE INDEX files_parent ON files(parent);CREATE INDEX files_kind ON files(media_type, _deep);"
        + "CREATE TABLE local_metadata(generation INTEGER, uuid TEXT);"
        + "CREATE TABLE thumbnails(_id INTEGER PRIMARY KEY, _data TEXT, image_id INTEGER, kind INTEGER, thumb_data BLOB, width INTEGER, height INTEGER);"
        + "CREATE TABLE videothumbnails(_id INTEGER PRIMARY KEY, _data TEXT, video_id INTEGER, kind INTEGER, thumb_data BLOB, width INTEGER, height INTEGER);"
        + "CREATE TABLE album_art(album_id INTEGER PRIMARY KEY, _data TEXT);"
        + "CREATE TABLE audio_playlists_map(_id INTEGER PRIMARY KEY AUTOINCREMENT, audio_id INTEGER NOT NULL, playlist_id INTEGER NOT NULL, play_order INTEGER NOT NULL);"
        // items that somebody has let an app read (write=0) or change
        + "CREATE TABLE grants(package TEXT, item INTEGER, write INTEGER, since INTEGER, PRIMARY KEY(package, item)) WITHOUT ROWID;"
        + "CREATE VIEW audio AS SELECT * FROM files WHERE media_type=2;"
        + "CREATE VIEW songs AS SELECT * FROM files WHERE media_type=2 AND is_music=1 AND is_pending=0 AND is_trashed=0;"
        + "CREATE VIEW audio_artists AS SELECT artist_id AS _id, MIN(artist) AS artist, artist_key, COUNT(DISTINCT album_id) AS number_of_albums, COUNT(*) AS number_of_tracks FROM songs GROUP BY artist_id;"
        + "CREATE VIEW audio_albums AS SELECT album_id AS _id, album_id, MIN(album) AS album, album_key, artist_id, MIN(artist) AS artist, artist_key, COUNT(*) AS numsongs, COUNT(*) AS numsongs_by_artist, MIN(year) AS minyear, MAX(year) AS maxyear, NULL AS album_art FROM songs GROUP BY album_id;"
        + "CREATE VIEW audio_artists_albums AS SELECT album_id AS _id, album_id, MIN(album) AS album, album_key, artist_id, MIN(artist) AS artist, artist_key, (SELECT COUNT(*) FROM songs AS s WHERE s.album_id=songs.album_id) AS numsongs, COUNT(*) AS numsongs_by_artist, MIN(year) AS minyear, MAX(year) AS maxyear, NULL AS album_art FROM songs GROUP BY album_id, artist_id;"
        + "CREATE VIEW audio_genres AS SELECT genre_id AS _id, MIN(genre) AS name FROM songs WHERE genre_id IS NOT NULL GROUP BY genre_id";

    /** Something has happened to a row: 4 new, 8 other, 16 gone (ContentResolver.NOTIFY_...) */
    interface Told { void news(long id, int media, boolean download, int what); }
    private final Told told;
    Index(Told t) { told = t; }

    // ---- open and shut ----
    private SQLiteDatabase d;
    private int busy;
    private Handler h;
    private final Runnable shut = this::shut;
    private synchronized void shut() { if (busy == 0 && d != null) { d.close(); d = null; } }
    synchronized SQLiteDatabase open() {
        if (d == null) {
            SQLiteDatabase n = SQLiteDatabase.openOrCreateDatabase("/data/system/media.db", null, x -> { /* everything in it can be found again */ SQLiteDatabase.deleteDatabase(new File("/data/system/media.db")); walked = false; });
            n.execSQL("PRAGMA synchronous=OFF");
            if (n.getVersion() == 0) {
                n.beginTransaction();
                try { for (String s : TABLES.split(";")) n.execSQL(s); n.execSQL("INSERT INTO local_metadata VALUES(1, ?)", new Object[] { UUID.randomUUID().toString() }); n.setVersion(1); n.setTransactionSuccessful(); } finally { n.endTransaction(); }
            }
            d = n;
        }
        busy++;
        return d;
    }
    synchronized void done() {
        if (--busy > 0) return;
        if (h == null) h = new Handler(Looper.getMainLooper());
        h.removeCallbacks(shut); h.postDelayed(shut, 8000);
    }
    static long number(SQLiteDatabase d, String q, String... args) { try (Cursor c = d.rawQuery(q, args)) { return c.moveToFirst() && !c.isNull(0) ? c.getLong(0) : -1; } }

    // ---- one transaction, one generation ----
    private boolean writing; private long gen;
    /** The generation of what is written now. Only within work(). */
    long generation() { if (gen == 0) { d.execSQL("UPDATE local_metadata SET generation=generation+1"); gen = number(d, "SELECT generation FROM local_metadata"); } return gen; }
    interface Work<T> { T with(SQLiteDatabase d); }
    /** All of it or nothing. The transaction begins with the first thing that is written, so that looking costs nothing. */
    synchronized <T> T work(Work<T> w) {
        SQLiteDatabase x = open();
        try {
            if (writing) return w.with(x);
            writing = true; gen = 0;
            x.beginTransactionNonExclusive();
            try { T r = w.with(x); x.setTransactionSuccessful(); return r; } finally { writing = false; gen = 0; x.endTransaction(); }
        } finally { done(); }
    }

    /** Is this thread in the middle of writing? What others write is told by them. */
    boolean writes() { return writing && Thread.holdsLock(this); }
    /** Change a row for somebody who has thought about it. */
    void touch(long id, ContentValues v) {
        v.put("generation_modified", generation());
        d.update("files", v, "_id=?", new String[] { "" + id });
        try (Cursor c = d.rawQuery("SELECT media_type, is_download FROM files WHERE _id=" + id, null)) { if (c.moveToFirst()) told.news(id, c.getInt(0), c.getInt(1) != 0, 8); }
    }
    void remove(long id) { boolean was = loud; loud = true; try (Cursor c = d.rawQuery("SELECT media_type, is_download, format FROM files WHERE _id=" + id, null)) { if (c.moveToFirst()) drop(id, c.getInt(2) == FOLDER ? FOLDER : c.getLong(0), c.getLong(1)); } finally { loud = was; } }

    // ---- what a path says ----
    static int kind(String m) {
        switch (m) {
            case "audio/x-mpegurl": case "audio/mpegurl": case "application/x-mpegurl": case "application/vnd.apple.mpegurl": case "audio/x-scpls": case "application/vnd.ms-wpl": case "application/xspf+xml": case "video/x-ms-asf": return LIST;
            case "application/x-subrip": case "application/ttml+xml": case "text/vtt": case "application/lrc": case "application/x-ass": return SUBTITLE;
            case "application/pdf": case "application/epub+zip": case "application/msword": case "application/rtf": return DOCUMENT;
        }
        if (m.startsWith("image/")) return IMAGE;
        if (m.startsWith("audio/")) return AUDIO;
        if (m.startsWith("video/")) return VIDEO;
        return m.startsWith("text/") || m.startsWith("application/vnd.openxmlformats-officedocument.") || m.startsWith("application/vnd.oasis.opendocument.") || m.startsWith("application/vnd.ms-") && !m.endsWith("fontobject") ? DOCUMENT : NONE;
    }
    /** {pending or trashed, seconds, name}, or null */
    static String[] marked(String n) {
        if (n.length() < 12 || n.charAt(0) != '.') return null;
        boolean p = n.regionMatches(true, 1, "pending-", 0, 8);
        if (!p && !n.regionMatches(true, 1, "trashed-", 0, 8)) return null;
        int i = 9; while (i < n.length() && n.charAt(i) >= '0' && n.charAt(i) <= '9') i++;
        return i == 9 || i > 27 || i >= n.length() - 1 || n.charAt(i) != '-' ? null : new String[] { p ? "pending" : "trashed", n.substring(9, i), n.substring(i + 1) };
    }
    private static Long yes(boolean b) { return b ? 1L : 0L; }
    /** The columns of PATH. {mime} null: as the name says */
    private static Object[] row(String p, boolean dir, String mime, boolean hidden, long parent, long size, long ms) {
        Object[] v = new Object[PATH.length];
        int s = p.lastIndexOf('/');
        String n = p.substring(s + 1), at = p.substring(0, s), in = at.length() > ROOT.length() ? at.substring(ROOT.length() + 1) + "/" : "/";
        String[] m = dir ? null : marked(n);
        if (m != null) { n = m[2]; v[13] = Long.parseLong(m[1]); }
        int i = n.lastIndexOf('.');
        if (!dir && mime == null) mime = Store.mime(n);
        int k = dir || hidden ? NONE : kind(mime);
        v[0] = p; v[1] = n; v[2] = i > 0 && !dir ? n.substring(0, i) : n; v[3] = mime; v[KIND] = (long) k;
        v[5] = (long) (dir ? FOLDER : k == IMAGE ? 0x3800 : k == AUDIO ? 0xB900 : k == VIDEO ? 0xB980 : 0x3000); v[6] = parent;
        v[7] = (long) at.toLowerCase(Locale.ROOT).hashCode(); v[8] = in.equals("/") ? null : at.substring(at.lastIndexOf('/') + 1); v[9] = in;
        v[10] = yes(in.regionMatches(true, 0, "Download/", 0, 9)); v[11] = yes(m != null && m[0].equals("pending")); v[12] = yes(m != null && m[0].equals("trashed"));
        if (k == AUDIO) {
            v[14] = MediaStore.UNKNOWN_STRING; v[15] = v[8];
            String l = p.toLowerCase(Locale.ROOT);
            boolean a = l.contains("/ringtones/"), b = l.contains("/alarms/"), c = l.contains("/notifications/"), d = l.contains("/podcasts/"), e = l.contains("/audiobooks/");
            v[16] = yes(l.contains("/music/") || !(a || b || c || d || e)); v[17] = yes(a); v[18] = yes(b); v[19] = yes(c); v[20] = yes(d); v[21] = yes(e);
        }
        v[SIZE] = size; v[SIZE + 1] = ms / 1000; v[SIZE + 2] = ms;
        return v;
    }
    static void put(ContentValues v, String k, Object o) { if (o == null) v.putNull(k); else if (o instanceof Long) v.put(k, (Long) o); else if (o instanceof byte[]) v.put(k, (byte[]) o); else v.put(k, o.toString()); }
    /** Everything about a path that does not need the file */
    ContentValues path(String p, String mime) {
        Object[] r = row(p, false, mime, hidden(p), folder(new File(p).getParent()), 0, 0);
        ContentValues v = new ContentValues();
        for (int i = 0; i < SIZE; i++) put(v, PATH[i], r[i]);
        String o = owner(p); if (o != null) v.put("owner_package_name", o);
        return v;
    }
    /** What lies in the folder of an app in Android belongs to it. */
    private static String owner(String p) {
        if (!p.startsWith(ROOT + "/Android/")) return null;
        String[] s = p.substring(ROOT.length() + 9).split("/");
        return s.length > 2 && (s[0].equals("media") || s[0].equals("data") || s[0].equals("obb")) ? s[1] : null;
    }
    /** Folders whose files are nobody's business */
    private static boolean out(String p) { return p.endsWith("/.thumbnails") || p.equals(ROOT + "/Android/data") || p.equals(ROOT + "/Android/obb"); }
    static boolean outside(String p) { return !p.startsWith(ROOT + "/") || p.contains("/.thumbnails/") || p.startsWith(ROOT + "/Android/data/") || p.startsWith(ROOT + "/Android/obb/"); }
    private final HashMap<String, Boolean> veiled = new HashMap<>();
    private final HashMap<String, Long> numbers = new HashMap<>();
    /** Is it, or one of the folders that it is in, not meant to be seen? */
    private boolean hidden(String p) {
        int s = p.lastIndexOf('/');
        String n = p.substring(s + 1);
        return n.startsWith(".") && marked(n) == null || veiled(p.substring(0, s));
    }
    private boolean veiled(String d) {
        if (d.length() <= ROOT.length()) return new File(ROOT, ".nomedia").exists();
        Boolean b = veiled.get(d);
        if (b == null) { int s = d.lastIndexOf('/'); b = d.charAt(s + 1) == '.' || veiled(d.substring(0, s)) || new File(d, ".nomedia").exists(); veiled.put(d, b); }
        return b;
    }
    /** The number of a folder, which gets a row if it has none */
    private long folder(String p) {
        if (p == null || p.length() <= ROOT.length()) return 0;
        Long k = numbers.get(p);
        if (k == null) {
            k = number(d, "SELECT _id FROM files WHERE _data=?", p);
            if (k < 0) { File f = new File(p); k = add(row(p, true, null, veiled(p), folder(f.getParent()), 4096, f.lastModified()), null, true); }
            numbers.put(p, k);
        }
        return k;
    }

    // ---- rows ----
    private SQLiteStatement put;
    private static final String PUT; static { StringBuilder a = new StringBuilder("INSERT INTO files("), b = new StringBuilder(") VALUES("); for (String s : PATH) { a.append(s).append(','); b.append("?,"); } PUT = a + "date_added,owner_package_name,generation_added,generation_modified,_here" + b + "?,?,?,?,1)"; }
    /** Files that were there before the store was have been added when they were written. */
    private boolean fresh;
    private long add(Object[] v, String by, boolean dir) {
        if (put == null) put = d.compileStatement(PUT);
        int n = v.length;
        put.clearBindings();
        for (int i = 0; i < n; i++) if (v[i] instanceof Long) put.bindLong(i + 1, (Long) v[i]); else if (v[i] != null) put.bindString(i + 1, (String) v[i]);
        String own = owner((String) v[0]); if (own == null) own = by;
        long g = generation();
        put.bindLong(n + 1, fresh ? (Long) v[SIZE + 1] : System.currentTimeMillis() / 1000);
        if (own != null) put.bindString(n + 2, own);
        put.bindLong(n + 3, g); put.bindLong(n + 4, g);
        long id = put.executeInsert();
        if (!dir) tell(id, (Long) v[KIND], (Long) v[10], 4);
        return id;
    }
    private void tell(long id, long kind, long down, int what) { if (loud) told.news(id, (int) kind, down != 0, what); }
    /** Nobody has to hear of what has changed while no process was there. */
    private boolean loud;
    private void drop(long id, long kind, long down) {
        String[] a = { "" + id };
        d.delete("files", "_id=?", a);
        d.delete("audio_playlists_map", "audio_id=?1 OR playlist_id=?1", a); d.delete("grants", "item=?", a);
        unpicture(id, (int) kind);
        generation();
        if (kind != FOLDER) tell(id, kind, down, 16);
    }
    /** The small picture does not fit any more. */
    static File picture(long id, int kind) { return new File(ROOT, (kind == VIDEO ? "Movies" : kind == AUDIO ? "Music" : "Pictures") + "/.thumbnails/" + id + ".jpg"); }
    static void unpicture(long id, int kind) { if (kind == IMAGE || kind == VIDEO || kind == AUDIO) picture(id, kind).delete(); }
    /** It is gone, with everything in it. */
    void gone(String p) {
        try (Cursor c = d.rawQuery("SELECT _id, media_type, is_download, format, _here FROM files WHERE _data=?1 OR _data>?1||'/' AND _data<?1||'0'", new String[] { p })) { while (c.moveToNext()) if (c.getInt(4) != 0) drop(c.getLong(0), c.getInt(3) == FOLDER ? FOLDER : c.getLong(1), c.getLong(2)); }
        numbers.clear();
    }
    /** Put the new state of a file into its row. {all}: what was read out of it does not count any more */
    private void renew(long id, Object[] v, String by, boolean all, boolean old) {
        ContentValues c = new ContentValues();
        // what an app has said about its own new file holds until the file changes
        if (old) c.putNull("datetaken");
        for (int i = all ? 0 : SIZE; i < v.length; i++) put(c, PATH[i], v[i]);
        c.put("_here", 1); c.put("_deep", 0); c.put("generation_modified", generation());
        d.update("files", c, "_id=?", new String[] { "" + id });
        if (by != null) d.execSQL("UPDATE files SET owner_package_name=? WHERE _id=? AND owner_package_name IS NULL", new Object[] { by, id });
        unpicture(id, (int) (long) (Long) v[KIND]);
        if ((Long) v[5] != FOLDER) tell(id, (Long) v[KIND], (Long) v[10], 8);
    }
    /** It has another name now, and so has everything in it. */
    void renamed(String a, String b) {
        numbers.clear(); veiled.clear();
        if (outside(b)) { gone(a); return; }
        ArrayList<Object[]> l = new ArrayList<>();
        try (Cursor c = d.rawQuery("SELECT _id, _data, format, mime_type, _size, _mtime FROM files WHERE _data=?1 OR _data>?1||'/' AND _data<?1||'0' ORDER BY _data", new String[] { a })) { while (c.moveToNext()) l.add(new Object[] { c.getLong(0), b + c.getString(1).substring(a.length()), c.getInt(2), c.getString(3), c.getLong(4), c.getLong(5) }); }
        if (l.isEmpty()) return;
        gone(b); d.delete("files", "_data=?", new String[] { b });
        String x = a.substring(a.lastIndexOf('.') + 1), y = b.substring(b.lastIndexOf('.') + 1);
        for (Object[] o : l) {
            String p = (String) o[1];
            boolean dir = (Integer) o[2] == FOLDER;
            // an app may have said what it is; a new ending says it again
            Object[] v = row(p, dir, x.equalsIgnoreCase(y) || l.size() > 1 ? (String) o[3] : null, hidden(p), folder(p.substring(0, p.lastIndexOf('/'))), (Long) o[4], (Long) o[5]);
            ContentValues c = new ContentValues();
            for (int i = 0; i < 14; i++) put(c, PATH[i], v[i]);
            // titles of sounds are written in them
            if ((Long) v[KIND] == AUDIO) { c.remove("title"); c.put("_deep", 0); }
            c.put("generation_modified", generation());
            d.update("files", c, "_id=?", new String[] { "" + o[0] });
            if (!dir) tell((Long) o[0], (Long) v[KIND], (Long) v[10], 8);
        }
    }

    // ---- looking ----
    private int left;
    /** Compare a folder and all below it with its rows. */
    private void walk(String dir, long id, boolean veil, int depth, Map<String, String> made) {
        Object[] l = Sys.folder(dir);
        if (l == null) return;
        String[] names = (String[]) l[0]; long[] s = (long[]) l[1];
        if (!veil) for (String n : names) if (n.equals(".nomedia")) { veil = true; break; }
        // number, size, time, kind, seen, folder
        HashMap<String, long[]> have = new HashMap<>();
        try (Cursor c = d.rawQuery("SELECT _id, substr(_data, " + (/* as SQLite counts */ dir.codePointCount(0, dir.length()) + 2) + "), _size, _mtime, media_type, _here, format, is_download FROM files WHERE parent=" + id, null)) { while (c.moveToNext()) have.put(c.getString(1), new long[] { c.getLong(0), c.getLong(2), c.isNull(3) ? -1 : c.getLong(3), c.getLong(4), c.getLong(5), c.getLong(6), c.getLong(7) }); }
        ArrayList<Object[]> below = new ArrayList<>();
        for (int i = 0; i < names.length && left > 0; i++) {
            String n = names[i];
            boolean f = (s[i * 4] & 0170000) == 0040000;
            if (f && out(dir + "/" + n)) continue;
            left--;
            boolean hide = veil || n.charAt(0) == '.' && marked(n) == null;
            long[] r = have.remove(n);
            boolean turned = r != null && (hide ? r[3] != NONE : r[3] == NONE && kind(Store.mime(n)) != NONE);
            // nearly all of them are as they were: they cost nothing
            if (r != null && !f && r[5] != FOLDER && !turned && r[4] != 0 && r[1] == s[i * 4 + 1] && r[2] == s[i * 4 + 2]) continue;
            String p = dir + "/" + n;
            if (r != null && f != (r[5] == FOLDER)) { gone(p); r = null; }
            if (r == null) { long k = add(row(p, f, null, hide, id, s[i * 4 + 1], s[i * 4 + 2]), made.get(p), f); if (f) below.add(new Object[] { p, k, hide }); continue; }
            if (f) { below.add(new Object[] { p, r[0], hide }); continue; }
            renew(r[0], row(p, false, turned ? null : mime(r[0]), hide, id, s[i * 4 + 1], s[i * 4 + 2]), made.get(p), turned, r[4] != 0);
        }
        // what has no file yet stays
        if (left > 0) for (Map.Entry<String, long[]> e : have.entrySet()) { long[] r = e.getValue(); if (r[4] == 0) continue; if (r[5] == FOLDER) gone(dir + "/" + e.getKey()); else drop(r[0], r[3], r[6]); }
        have = null;
        for (Object[] b : below) if (depth < DEEPEST) { String p = (String) b[0]; if (p.equals(PC)) pc((Long) b[1], made); else walk(p, (Long) b[1], (Boolean) b[2], depth + 1, made); }
    }
    private String mime(long id) { try (Cursor c = d.rawQuery("SELECT mime_type FROM files WHERE _id=" + id, null)) { return c.moveToFirst() ? c.getString(0) : null; } }
    /** Nobody says what happens in the folder of the computer: it is looked through again now and then, the more seldom the longer that takes. */
    private static final String PC = Store.PC.getPath();
    private long next;
    private void pc(long id, Map<String, String> made) { long t = SystemClock.elapsedRealtime(); walk(PC, id, false, 1, made); t = SystemClock.elapsedRealtime() - t; next = SystemClock.elapsedRealtime() + Math.max(3000, 20 * t); }
    private void look(String p, Map<String, String> made) {
        if (outside(p) || out(p)) return;
        int s = p.lastIndexOf('/');
        String n = p.substring(s + 1), up = p.substring(0, s);
        // everything beside it is seen, or no longer
        if (n.equals(".nomedia")) { veiled.clear(); if (new File(up).isDirectory()) walk(up, folder(up), veiled(up), up.length() > ROOT.length() ? 1 : 0, made); }
        android.system.StructStat t = Store.stat(new File(p));
        if (t == null) { gone(p); return; }
        boolean dir = android.system.OsConstants.S_ISDIR(t.st_mode), hide = hidden(p);
        long ms = t.st_mtim.tv_sec * 1000 + t.st_mtim.tv_nsec / 1000000;
        long id = -1, size = 0, time = 0, here = 0, format = 0;
        try (Cursor c = d.rawQuery("SELECT _id, _size, _mtime, _here, format FROM files WHERE _data=?", new String[] { p })) { if (c.moveToFirst()) { id = c.getLong(0); size = c.getLong(1); time = c.getLong(2); here = c.getLong(3); format = c.getLong(4); } }
        if (id >= 0 && dir != (format == FOLDER)) { gone(p); id = -1; }
        if (dir) { id = folder(p); if (made.containsKey(p)) walk(p, id, hide || veiled(p), 1, made); return; }
        if (id < 0) add(row(p, false, null, hide, folder(up), t.st_size, ms), made.get(p), false);
        else if (here == 0 || size != t.st_size || time != ms) renew(id, row(p, false, mime(id), hide, folder(up), t.st_size, ms), made.get(p), false, here != 0);
        else if (made.get(p) != null) d.execSQL("UPDATE files SET owner_package_name=? WHERE _id=? AND owner_package_name IS NULL", new Object[] { made.get(p), id });
    }
    private boolean walked;
    boolean walked() { return walked; }
    /** Make the table as the folders are. */
    synchronized void sync() {
        String[] l = Sys.stirred();
        boolean pc = walked && next > 0 && SystemClock.elapsedRealtime() > next;
        if (l == null && walked && !pc) return;
        work(d -> {
            put = null; veiled.clear(); numbers.clear(); loud = walked; left = MOST;
            try {
                fresh = !walked && number(d, "SELECT 1 FROM files LIMIT 1") < 0;
                boolean all = !walked;
                HashMap<String, String> made = new HashMap<>();
                LinkedHashSet<String> look = new LinkedHashSet<>();
                ArrayList<String[]> back = new ArrayList<>();
                String by = null;
                if (l != null) for (String s : l) {
                    String p = s.substring(1);
                    switch (s.charAt(0)) {
                        case '*': all = true; break;
                        case 'a': by = p; break;
                        case 'c': made.put(p, by); look.add(p); break;
                        case 's': made.put(p, SHELL); look.add(p); break;
                        case 'm': look.add(p); break;
                        case 'r': {
                            int i = p.indexOf('\t');
                            String a = p.substring(0, i), b = p.substring(i + 1);
                            renamed(a, b);
                            back.add(new String[] { b, a });
                            for (String x : look.toArray(new String[0])) if (within(x, a)) { look.remove(x); look.add(b + x.substring(a.length())); }
                            for (String x : made.keySet().toArray(new String[0])) if (within(x, a)) made.put(b + x.substring(a.length()), made.remove(x));
                            look.add(a); look.add(b);
                        }
                    }
                }
                // whoever changes the notes of a photo puts it aside, writes it anew, and deletes the old one: it is still the same item
                for (int i = back.size() - 1; i >= 0; i--) { String[] r = back.get(i); if (new File(r[1]).isFile() && !new File(r[0]).exists()) renamed(r[0], r[1]); }
                if (all) { walk(ROOT, 0, false, 0, made); if (!walked) expire(d); } else {
                    for (String p : look) look(p, made);
                    if (pc) { long k = number(d, "SELECT _id FROM files WHERE _data=?", PC); if (k >= 0) pc(k, made); }
                }
            } finally { if (put != null) put.close(); put = null; veiled.clear(); numbers.clear(); loud = true; fresh = false; }
            return null;
        });
        walked = true;
    }
    private static boolean within(String p, String d) { return p.startsWith(d) && (p.length() == d.length() || p.charAt(d.length()) == '/'); }
    /** What was given up, or thrown away a month ago, goes for good; so does what an app wanted to write and never did. */
    private void expire(SQLiteDatabase d) {
        long now = System.currentTimeMillis() / 1000;
        try (Cursor c = d.rawQuery("SELECT _id, _data, media_type, is_download FROM files WHERE date_expires<" + now + " OR _here=0 AND date_added<" + (now - 7 * 86400), null)) { while (c.moveToNext()) { String p = c.getString(1); if (p != null && (p.startsWith(PC + "/") || new File(p).exists() && !new File(p).delete())) continue; drop(c.getLong(0), c.getLong(2), c.getLong(3)); } }
        d.delete("grants", "since<" + (now - 7 * 86400), null);
    }
    /** Look at one file now, and forget what was read out of it. */
    synchronized void again(String p) { work(d -> { veiled.clear(); numbers.clear(); d.execSQL("UPDATE files SET _deep=0 WHERE _data=?", new Object[] { p }); look(p, Collections.emptyMap()); return null; }); }

    // ---- what is in the files ----
    /** Read the files of these kinds that nobody has read yet. {id}: only this one. As long as an app writes a file, what the app says about it holds. */
    void deep(int level, String kinds, long id) {
        for (;;) {
            ArrayList<Object[]> l = new ArrayList<>();
            SQLiteDatabase x = open();
            // the files are read while others may ask
            try (Cursor c = x.rawQuery("SELECT _id, _data, media_type, _mtime, _size, mime_type FROM files WHERE media_type IN (" + kinds + ") AND _deep<" + level + " AND _here=1 AND is_pending=0" + (id >= 0 ? " AND _id=" + id : "") + " LIMIT 100", null)) { while (c.moveToNext()) l.add(new Object[] { c.getLong(0), c.getString(1), c.getInt(2), c.getLong(3), c.getString(5) }); } finally { done(); }
            if (l.isEmpty()) return;
            ArrayList<ContentValues> v = new ArrayList<>();
            for (Object[] o : l) { ContentValues c = new ContentValues(); try { Inside.read((String) o[1], (Integer) o[2], (Long) o[3], (String) o[4], level, c); } catch (RuntimeException e) { android.util.Log.w("tinydroid", "media: " + o[1] + ": " + e); } c.put("_deep", level); v.add(c); }
            work(d -> { for (int i = 0; i < v.size(); i++) d.update("files", v.get(i), "_id=? AND _mtime=? AND _data=?", new String[] { "" + l.get(i)[0], "" + l.get(i)[3], "" + l.get(i)[1] }); return null; });
            if (l.size() < 100) return;
        }
    }
}
