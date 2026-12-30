// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.app.PendingIntent;
import android.app.RecoverableSecurityException;
import android.app.RemoteAction;
import android.content.*;
import android.content.res.AssetFileDescriptor;
import android.database.*;
import android.database.sqlite.*;
import android.graphics.*;
import android.net.Uri;
import android.os.*;
import android.provider.MediaStore;
import java.io.*;
import java.util.*;
import java.util.regex.*;

import static tinydroid.Sys.tr;

/** The media store as apps see it: addresses, questions, and what may be done by whom. The rows are in Index; the rules are those of Android 11. */
public final class Media extends ContentProvider implements Index.Told {
    // ---- for the rest of the system ----
    private static Media here;
    private static Media get() { if (here == null) Store.provider(Store.MEDIA); return here; }
    static File real(String p) { return new File(p.startsWith("/sdcard") ? Store.ROOT + p.substring(7) : p.startsWith("/storage/self/primary") ? Store.ROOT + p.substring(21) : p); }
    /** The address of a file, for an app that somebody gives it to: it may open it from now on. */
    static Uri uri(File f) {
        Media m = get();
        Uri u = m.address(f, "external");
        if (u == null) return Store.uri(f);
        grant(Collections.singletonList(u), false);
        return u;
    }
    /** Somebody has said that the app that runs may read these items, or change them. */
    static void grant(List<Uri> l, boolean write) {
        String p = Pm.get().app.packageName;
        get().ix.work(d -> { for (Uri u : l) d.execSQL("INSERT OR REPLACE INTO grants SELECT ?1, ?2, MAX(?3, IFNULL((SELECT write FROM grants WHERE package=?1 AND item=?2), 0)), ?4", new Object[] { p, ContentUris.parseId(u), write ? 1 : 0, System.currentTimeMillis() / 1000 }); return null; });
    }
    /** Called by the runtime a moment after files have changed, if anybody listens. */
    static void stirred(String s) {
        Media m = here;
        // whoever has not asked yet does not know anything that could be old
        if (m == null || !m.ix.walked()) { ((Context) Boot.thread.getSystemContext()).getContentResolver().notifyChange(Uri.parse("content://media/external"), null); return; }
        try { m.ix.sync(); } finally { m.flush(); }
    }
    private final Index ix = new Index(this);
    @Override public boolean onCreate() { here = this; return true; }

    // ---- who asks ----
    private static final class Who {
        final String pkg; final int sdk;
        /** the system or the shell; that or an app for files; from the time before Android 10 */
        final boolean system, all, old, read, write;
        Who(String p, boolean s) {
            Pm m = Pm.get();
            pkg = p; system = s; sdk = s || m.pkg(p) == null ? 30 : m.pkg(p).applicationInfo.targetSdkVersion;
            all = s || Ops.get().mode(android.app.AppOpsManager.OP_MANAGE_EXTERNAL_STORAGE, p) == 0;
            old = !s && Ops.get().mode(android.app.AppOpsManager.OP_LEGACY_STORAGE, p) == 0;
            read = all || m.perm("android.permission.READ_EXTERNAL_STORAGE", p) == 0 || m.perm("android.permission.WRITE_EXTERNAL_STORAGE", p) == 0; write = all || old && m.perm("android.permission.WRITE_EXTERNAL_STORAGE", p) == 0;
        }
        String own() { return "owner_package_name=" + Table.str(pkg); }
    }
    private Who who() {
        int uid = Binder.getCallingUid();
        if (uid == android.os.Process.SHELL_UID) return new Who(Index.SHELL, true);
        // the screens of the system run in the process of the app, and say that they are "android"
        String p = uid == 1000 ? null : getCallingPackageUnchecked();
        return p == null || p.equals("android") || Pm.get().home() ? new Who("android", true) : new Who(p, false);
    }

    // ---- addresses ----
    private static final int NONE = 0, IMAGES = 1, AUDIO = 2, VIDEO = 3, FILES = 4, DOWNLOADS = 5, LISTS = 6, THUMBS = 7, FILMTHUMBS = 8, GENRES = 9, GENRE = 10, GENRESOF = 11, MEMBERS = 12, ARTISTS = 13, ALBUMSOF = 14, ALBUMS = 15, COVERS = 16, SCANNER = 17, FSID = 18, VERSION = 19;
    private static final class What {
        int k = NONE; long id = -1, sub = -1; boolean inside, small; final Uri uri;
        private static long num(String s) { return s.isEmpty() ? -1 : Table.num(s); }
        What(Uri u) {
            uri = u;
            List<String> l = u.getPathSegments();
            String v = Table.seg(l, 0), a = Table.seg(l, 1), b = Table.seg(l, 2), c = Table.seg(l, 3), e = Table.seg(l, 4), f = Table.seg(l, 5);
            int n = l.size();
            inside = v.equals("internal");
            if (n > 0 && !inside && !v.equals("external") && !v.equals("external_primary") && !(n == 2 && v.equals("none"))) { if (n > 1) throw new IllegalArgumentException("Volume " + v + " not found"); return; }
            long x = num(c), y = num(f);
            // a number has to be one
            if (a.equals("file") || a.equals("downloads")) { id = num(b); if (n == 2 || n == 3 && id >= 0) k = a.equals("file") ? FILES : DOWNLOADS; }
            else if (n == 2) k = a.equals("media_scanner") ? SCANNER : a.equals("fs_id") ? FSID : a.equals("version") ? VERSION : NONE;
            else if (n > 3 && x < 0) { if (a.equals("audio") && b.equals("genres") && c.equals("all") && e.equals("members") && n == 5) k = GENRE; }
            else {
                id = x;
                if (n <= 4) switch (a + "/" + b) {
                    case "images/media": k = IMAGES; break; case "video/media": k = VIDEO; break; case "audio/media": k = AUDIO; break;
                    case "images/thumbnails": k = THUMBS; break; case "video/thumbnails": k = FILMTHUMBS; break;
                    case "audio/genres": k = GENRES; break; case "audio/playlists": k = LISTS; break; case "audio/artists": k = ARTISTS; break; case "audio/albums": k = ALBUMS; break; case "audio/albumart": k = COVERS; break;
                } else if (n == 5 || n == 6 && y >= 0) { sub = y; switch (a + "/" + b + "/" + e) {
                    case "images/media/thumbnail": if (n == 5) { k = IMAGES; small = true; } break; case "video/media/thumbnail": if (n == 5) { k = VIDEO; small = true; } break;
                    case "audio/media/albumart": if (n == 5) { k = AUDIO; small = true; } break; case "audio/media/genres": k = GENRESOF; break;
                    case "audio/genres/members": if (n == 5) k = GENRE; break; case "audio/playlists/members": k = MEMBERS; break; case "audio/artists/albums": if (n == 5) k = ALBUMSOF; break;
                } }
            }
        }
        /** One file, or the collection of files */
        boolean files() { return k >= IMAGES && k <= LISTS; }
        boolean item() { return files() && id >= 0; }
        int media() { return k == LISTS ? Index.LIST : k <= VIDEO ? k : 0; }
        Uri with(long id) { return uri.buildUpon().clearQuery().appendPath("" + id).build(); }
    }
    private static final String[] SEG = { "file", "images/media", "audio/media", "video/media", "audio/playlists" };
    private static Uri at(String volume, int media, long id) { return Uri.parse("content://media/" + volume + "/" + SEG[media <= Index.LIST ? media : 0] + "/" + id); }
    private Uri address(File f, String volume) {
        String p = real(f.getPath()).getPath();
        ix.sync();
        SQLiteDatabase d = ix.open();
        try (Cursor c = d.rawQuery("SELECT _id, media_type FROM files WHERE _data=?", new String[] { p })) { return c.moveToFirst() ? at(volume, c.getInt(1), c.getLong(0)) : null; } finally { ix.done(); flush(); }
    }

    // ---- columns ----
    private static final String BASE = "_id,_data,_size,_display_name,date_added,date_modified,datetaken,mime_type,is_drm,is_pending,is_trashed,date_expires,width,height,resolution,owner_package_name,volume_name,relative_path,bucket_id,bucket_display_name,group_id,document_id,instance_id,original_document_id,orientation,is_favorite,is_download,generation_added,generation_modified,xmp,cd_track_number,album,artist,author,composer,genre,title,year,duration,num_tracks,writer,album_artist,disc_number,compilation,bitrate,capture_framerate,";
    private static final String SOUND = "title_key,bookmark,artist_id,artist_key,album_id,album_key,track,is_music,is_podcast,is_ringtone,is_alarm,is_notification,is_audiobook,genre_id,genre_key,title_resource_uri";
    private static final String[] COLUMNS = { "", BASE + "picasa_id,isprivate,latitude,longitude,mini_thumb_magic,description,exposure_time,f_number,iso,scene_capture_type", BASE + SOUND,
        BASE + "description,isprivate,tags,category,language,latitude,longitude,mini_thumb_magic,bookmark,color_standard,color_transfer,color_range", BASE + "format,parent,media_type", BASE + "download_uri,referer_uri,description", BASE + "name",
        "_id,_data,image_id,kind,thumb_data,width,height", "_id,_data,video_id,kind,thumb_data,width,height", "_id,name", BASE + SOUND + ",audio_id", "_id,name", "", "_id,artist,artist_key,number_of_albums,number_of_tracks",
        "_id,album_id,album,artist_id,artist,artist_key,numsongs,numsongs_by_artist,minyear,maxyear,album_key,album_art", "_id,album_id,album,artist_id,artist,artist_key,numsongs,numsongs_by_artist,minyear,maxyear,album_key,album_art", "album_id,_data" };
    private static final HashMap<Integer, HashMap<String, String>> MAPS = new HashMap<>();
    private static HashMap<String, String> map(int k) {
        synchronized (MAPS) {
            HashMap<String, String> m = MAPS.get(k);
            if (m == null) {
                MAPS.put(k, m = new HashMap<>());
                if (k == MEMBERS) { for (String s : (BASE + SOUND).split(",")) m.put(s, "audio." + s + " AS " + s); m.put("_id", "audio_playlists_map._id AS _id"); for (String s : new String[] { "audio_id", "playlist_id", "play_order" }) m.put(s, s); }
                else for (String s : COLUMNS[k].split(",")) m.put(s, s);
                if (k == GENRE) m.put("audio_id", "_id AS audio_id");
                m.put("_count", "COUNT(*) AS _count");
            }
            return m;
        }
    }
    /** What apps from before Android 10 may ask for besides columns: other names, and sums */
    private static final String AS = "( (?:as )?[_a-z0-9]+)?";
    private static List<Pattern> odd;
    private static synchronized List<Pattern> odd() {
        if (odd == null) { odd = new ArrayList<>(); for (String s : new String[] { "[_a-z0-9]+" + AS, "[_a-z]+\\.[_a-z0-9*]+" + AS, "(min|max|sum|avg|total|count|cast)\\((distinct )?([_a-z0-9]+" + AS + "|\\*)\\)" + AS, "\\*" + AS, "case when .+ end" + AS, "\"content://media/[a-z]+/audio/media\"", "substr\\(.+\\)" + AS, "'[^']*'" + AS }) odd.add(Pattern.compile(s, Pattern.CASE_INSENSITIVE)); }
        return odd;
    }

    // ---- which rows ----
    private static String or(String a, String b) { return a == null || b == null ? null : a + " OR " + b; }
    /** The rows of a collection that an app may see (or change), null for all of them */
    private static String may(What w, Who o, boolean write) {
        if (o.all) return null;
        String r;
        if (write) r = o.write ? null : w.files() ? o.own() : null;
        else switch (w.k) {
            case IMAGES: case VIDEO: case LISTS: r = o.read ? null : o.own(); break;
            case AUDIO: r = o.read ? null : or(o.own(), "is_ringtone=1 OR is_alarm=1 OR is_notification=1"); break;
            case FILES: r = o.old && o.read ? null : o.read ? or(o.own(), "media_type IN (1,2,3,4,5)") : o.own(); break;
            case DOWNLOADS: r = o.old && o.read ? null : o.own(); break;
            default: r = o.read ? null : "0";
        }
        // one that was chosen for it
        return r != null && w.item() ? or(r, "_id IN (SELECT item FROM grants WHERE package=" + Table.str(o.pkg) + (write ? " AND write=1)" : ")")) : r;
    }
    private static int match(Bundle x, String key, int plain) { int m = x.getInt(key, MediaStore.MATCH_DEFAULT); return m == MediaStore.MATCH_DEFAULT ? plain : m; }
    private static final String[] TABLE = { null, "files", "files", "files", "files", "files", "files", "thumbnails", "videothumbnails", "audio_genres", "songs", "audio_genres", "audio_playlists_map, audio", "audio_artists", "audio_artists_albums", "audio_albums", "album_art" };
    private static SQLiteQueryBuilder rows(What w, Who o, boolean write, Bundle x) {
        SQLiteQueryBuilder q = new SQLiteQueryBuilder();
        q.setTables(TABLE[w.k]);
        q.setStrict(true);
        if (!o.system) { q.setProjectionMap(map(w.k)); q.setStrictColumns(true); q.setStrictGrammar(true); if (o.sdk < 29) q.setProjectionGreylist(odd()); }
        // of the system there is nothing but its sounds
        if (w.inside && w.k != AUDIO) q.appendWhereStandalone("0");
        String m = may(w, o, write);
        if (m != null) q.appendWhereStandalone(m);
        if (w.media() != 0) q.appendWhereStandalone("media_type=" + w.media());
        switch (w.k) {
            case DOWNLOADS: q.appendWhereStandalone("is_download=1"); if (w.id >= 0) q.appendWhereStandalone("_id=" + w.id); break;
            case GENRE: q.appendWhereStandalone(w.id < 0 ? "genre_id IS NOT NULL" : "genre_id=" + w.id); break;
            case GENRESOF: q.appendWhereStandalone("_id IN (SELECT genre_id FROM files WHERE _id=" + w.id + ")"); if (w.sub >= 0) q.appendWhereStandalone("_id=" + w.sub); break;
            case MEMBERS: q.appendWhereStandalone("audio._id=audio_id AND playlist_id=" + w.id); if (w.sub >= 0) q.appendWhereStandalone("audio_playlists_map._id=" + w.sub); break;
            case ALBUMSOF: q.appendWhereStandalone("artist_id=" + w.id); break;
            case COVERS: if (w.id >= 0) q.appendWhereStandalone("album_id=" + w.id); break;
            default: if (w.id >= 0) q.appendWhereStandalone("_id=" + w.id);
        }
        if (w.files()) {
            int plain = w.id >= 0 ? MediaStore.MATCH_INCLUDE : MediaStore.MATCH_EXCLUDE;
            int[] n = { match(x, MediaStore.QUERY_ARG_MATCH_PENDING, MediaStore.getIncludePending(w.uri) ? MediaStore.MATCH_INCLUDE : plain), match(x, MediaStore.QUERY_ARG_MATCH_TRASHED, plain), match(x, MediaStore.QUERY_ARG_MATCH_FAVORITE, MediaStore.MATCH_INCLUDE) };
            String[] c = { "is_pending", "is_trashed", "is_favorite" };
            for (int i = 0; i < 3; i++) if (n[i] != MediaStore.MATCH_INCLUDE) q.appendWhereStandalone(c[i] + (n[i] == MediaStore.MATCH_ONLY ? "=1" : "=0"));
        }
        // words to look for in the names of sounds
        String f = w.uri.getQueryParameter("filter");
        if (f != null && (w.k == AUDIO || w.k >= GENRE && w.k <= ALBUMS)) for (String s : f.trim().split("\\s+")) {
            if (s.isEmpty()) continue;
            String k = Table.str("%" + MediaStore.Audio.keyFor(s).replace("\\", "\\\\").replace("%", "\\%").replace("_", "\\_") + "%") + " ESCAPE '\\'";
            q.appendWhereStandalone(w.k == ARTISTS ? "artist_key LIKE " + k : w.k == ALBUMS || w.k == ALBUMSOF ? "artist_key||' '||album_key LIKE " + k : "artist_key||' '||album_key||' '||title_key LIKE " + k);
        }
        return q;
    }

    // ---- questions ----
    private static final String SIZES = "width,height,resolution,orientation,datetaken", RARE = "xmp,document_id,instance_id,original_document_id,description,exposure_time,f_number,iso,scene_capture_type", TIMES = "duration,bitrate,capture_framerate,color_", SOUNDS = SOUND + ",title,album,artist,author,composer,genre,year,cd_track_number,num_tracks,writer,album_artist,disc_number,compilation";
    private static boolean any(String all, String names) { for (String s : names.split(",")) if (all.contains(s)) return true; return false; }
    /** Read what the question is about out of the files that are new. */
    private void read(What w, String all) {
        if (w.k >= THUMBS && w.k <= FILMTHUMBS || w.k > ALBUMS) return;
        boolean a = w.k == AUDIO || w.k >= GENRES, films = w.k == VIDEO, some = w.k >= FILES && w.k <= LISTS;
        String k = "";
        if (w.k == IMAGES || some) if (all == null || any(all, SIZES)) k = ",1";
        if (films || some) if (all == null || any(all, SIZES) || any(all, TIMES) || any(all, SOUNDS)) k += ",3";
        if (w.k >= GENRES || (a || some) && (all == null || any(all, TIMES) || any(all, SOUNDS))) k += ",2";
        long id = w.files() ? w.id : -1;
        if (!k.isEmpty()) ix.deep(1, k.substring(1), id);
        if ((w.k == IMAGES || some) && (all == null ? id >= 0 : any(all, RARE))) ix.deep(2, "1", id);
    }
    private static Matcher limited(String sort) { return Pattern.compile("(?is)^(.*?)\\s*\\bLIMIT\\s+(.+)$").matcher(sort); }
    /** A selection that was cut in two where it said GROUP BY has parentheses that are open. */
    private static String balance(String s) {
        int n = 0; char q = 0;
        for (int i = 0; i < s.length(); i++) { char c = s.charAt(i); if (q != 0) { if (c == q) q = 0; } else if (c == '\'' || c == '"' || c == '`') q = c; else if (c == '(') n++; else if (c == ')') n--; }
        for (; n > 0; n--) s += ")";
        for (; n < 0; n++) s = "(" + s;
        return s;
    }
    @Override public Cursor query(Uri u, String[] p, String sel, String[] args, String sort) { Bundle b = new Bundle(); b.putString(ContentResolver.QUERY_ARG_SQL_SELECTION, sel); b.putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, args); b.putString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER, sort); return query(u, p, b, null); }
    @Override public Cursor query(Uri u, String[] p, Bundle x, CancellationSignal stop) {
        if (x == null) x = Bundle.EMPTY;
        What w = new What(u);
        Who o = who();
        switch (w.k) {
            case NONE: throw new UnsupportedOperationException("Unknown or unsupported URL: " + u);
            case SCANNER: return one("volume", "external_primary");
            case FSID: return one("fsid", 1);
            case VERSION: return one("version", 1);
        }
        ArrayList<String> heard = new ArrayList<>();
        String sel = x.getString(ContentResolver.QUERY_ARG_SQL_SELECTION), sort = x.getString(ContentResolver.QUERY_ARG_SQL_SORT_ORDER), limit = x.getString(ContentResolver.QUERY_ARG_SQL_LIMIT), group = x.getString(ContentResolver.QUERY_ARG_SQL_GROUP_BY), having = x.getString(ContentResolver.QUERY_ARG_SQL_HAVING);
        String[] args = x.getStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS);
        for (String s : new String[] { ContentResolver.QUERY_ARG_SQL_SELECTION, ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, ContentResolver.QUERY_ARG_SQL_GROUP_BY, ContentResolver.QUERY_ARG_SQL_HAVING, ContentResolver.QUERY_ARG_SQL_SORT_ORDER, ContentResolver.QUERY_ARG_SQL_LIMIT, MediaStore.QUERY_ARG_MATCH_PENDING, MediaStore.QUERY_ARG_MATCH_TRASHED, MediaStore.QUERY_ARG_MATCH_FAVORITE }) if (x.containsKey(s) && (x.get(s) != null)) heard.add(s);
        String[] g = x.getStringArray(ContentResolver.QUERY_ARG_GROUP_COLUMNS), by = x.getStringArray(ContentResolver.QUERY_ARG_SORT_COLUMNS);
        if (group == null && g != null && g.length > 0) { group = String.join(", ", g); heard.add(ContentResolver.QUERY_ARG_GROUP_COLUMNS); }
        if (sort == null && by != null && by.length > 0) {
            sort = String.join(", ", by); heard.add(ContentResolver.QUERY_ARG_SORT_COLUMNS);
            if (x.containsKey(ContentResolver.QUERY_ARG_SORT_LOCALE)) { sort += " COLLATE LOCALIZED"; heard.add(ContentResolver.QUERY_ARG_SORT_LOCALE); }
            else if (x.containsKey(ContentResolver.QUERY_ARG_SORT_COLLATION)) { int c = x.getInt(ContentResolver.QUERY_ARG_SORT_COLLATION); if (c == java.text.Collator.PRIMARY || c == java.text.Collator.SECONDARY) sort += " COLLATE NOCASE"; heard.add(ContentResolver.QUERY_ARG_SORT_COLLATION); }
            if (x.containsKey(ContentResolver.QUERY_ARG_SORT_DIRECTION)) { sort += x.getInt(ContentResolver.QUERY_ARG_SORT_DIRECTION) == ContentResolver.QUERY_SORT_DIRECTION_DESCENDING ? " DESC" : " ASC"; heard.add(ContentResolver.QUERY_ARG_SORT_DIRECTION); }
        }
        if (limit == null && x.containsKey(ContentResolver.QUERY_ARG_LIMIT)) { limit = "" + x.getInt(ContentResolver.QUERY_ARG_LIMIT); heard.add(ContentResolver.QUERY_ARG_LIMIT); if (x.containsKey(ContentResolver.QUERY_ARG_OFFSET)) { limit += " OFFSET " + x.getInt(ContentResolver.QUERY_ARG_OFFSET); heard.add(ContentResolver.QUERY_ARG_OFFSET); } }
        SQLiteQueryBuilder q = rows(w, o, false, x);
        if (Table.yes(u, "distinct")) q.setDistinct(true);
        // what older apps have always done, though nobody has ever promised it
        if (o.sdk < 30 || o.system) {
            if (sort != null) { Matcher m = limited(sort); if (m.matches()) { sort = m.group(1); if (limit == null) limit = m.group(2); } }
            if (limit == null) limit = u.getQueryParameter("limit");
        }
        if (o.sdk < 29) {
            if (p != null && p.length > 0 && p[0] != null && p[0].regionMatches(true, 0, "DISTINCT ", 0, 9)) { p = p.clone(); p[0] = p[0].substring(9).trim(); q.setDistinct(true); }
            if (sel != null && group == null) { Matcher m = Pattern.compile("(?is)^(.*?)\\bGROUP\\s+BY\\b(.+?)(?:\\bHAVING\\b(.+))?$").matcher(sel); if (m.matches()) { sel = balance(m.group(1).trim()); group = balance(m.group(2).trim()); if (m.group(3) != null) having = balance(m.group(3).trim()); } }
        }
        if (Table.none(sort)) sort = w.k == MEMBERS ? "play_order" : null;
        ix.sync();
        flush();
        read(w, p == null ? null : String.join(" ", p) + " " + sel + " " + sort + " " + group);
        if (w.k == LISTS || w.k == MEMBERS) lists(w);
        SQLiteDatabase d = ix.open();
        try {
            if (w.inside && w.k == AUDIO) q.setTables(Bells.table(d));
            Cursor c = q.query(d, p, sel, args, Table.none(group) ? null : group, Table.none(having) ? null : having, sort, Table.none(limit) ? null : limit, stop);
            if (o.sdk < 29 && c.getCount() == 0 && (w.k == THUMBS || w.k == FILMTHUMBS) && sel != null) { Matcher m = Pattern.compile("(?:image|video)_id\\s*=\\s*(\\d+|\\?)").matcher(sel); if (m.find()) { long id = Table.num(m.group(1).equals("?") && args != null && args.length > 0 ? args[0] : m.group(1)); Cursor r = id < 0 ? null : drawn(w, id, c.getColumnNames()); if (r != null) { c.close(); return r; } } }
            Bundle b = new Bundle(); b.putStringArray(ContentResolver.EXTRA_HONORED_ARGS, heard.toArray(new String[0])); c.setExtras(b);
            c.setNotificationUri(getContext().getContentResolver(), u.buildUpon().clearQuery().build());
            return Table.Kept.of(c, d);
        } finally { ix.done(); }
    }
    private static Cursor one(String k, Object v) { MatrixCursor c = new MatrixCursor(new String[] { k }); c.addRow(new Object[] { v }); return c; }
    /** Old apps look for a small picture in the table and make one if there is none: it is made here. */
    private Cursor drawn(What w, long id, String[] names) {
        int kind = w.k == THUMBS ? Index.IMAGE : Index.VIDEO;
        File f;
        try { f = small(id, kind, path(id)); } catch (IOException | RuntimeException e) { return null; }
        MatrixCursor c = new MatrixCursor(names); Object[] v = new Object[names.length];
        for (int i = 0; i < v.length; i++) v[i] = names[i].equals("_id") || names[i].endsWith("_id") ? (Object) id : names[i].equals("_data") ? f.getPath() : names[i].equals("kind") ? (Object) 1 : null;
        c.addRow(v);
        return c;
    }
    /** An answer that takes its table along, unless all of it is there already. */
    static final class Rows extends CursorWrapper {
        private final SQLiteDatabase d;
        private Rows(Cursor c, SQLiteDatabase d) { super(c); this.d = d; }
        static Cursor of(Cursor c, SQLiteDatabase d) {
            int n = c.getCount();
            CursorWindow w = ((AbstractWindowedCursor) c).getWindow();
            if (w != null && w.getStartPosition() == 0 && w.getNumRows() == n) d.close();
            return new Rows(c, d);
        }
        @Override public void close() { super.close(); d.close(); }
        // an activity that manages its cursors puts them away while it is hidden, and ends if one does not come back: the rows stay as they are
        @Override public void deactivate() { }
        @Override public boolean requery() { return !isClosed(); }
    }
    @Override public String getType(Uri u) {
        What w = new What(u);
        if (w.small || w.k == COVERS || w.k == THUMBS || w.k == FILMTHUMBS) return "image/jpeg";
        if (w.inside && w.item()) { if (w.k != AUDIO || !Bells.known(w.id)) throw new IllegalArgumentException("No row for " + u); return Bells.MIME; }
        if (w.item()) { ix.sync(); flush(); read(w, SIZES); String s = text("SELECT mime_type FROM files WHERE _id=?", w.id); if (s == null) throw new IllegalArgumentException("No row for " + u); return s; }
        switch (w.k) {
            case IMAGES: return MediaStore.Images.Media.CONTENT_TYPE; case VIDEO: return MediaStore.Video.Media.CONTENT_TYPE; case AUDIO: case GENRE: case MEMBERS: return MediaStore.Audio.Media.CONTENT_TYPE;
            case GENRES: case GENRESOF: return (w.k == GENRES ? w.id : w.sub) < 0 ? MediaStore.Audio.Genres.CONTENT_TYPE : MediaStore.Audio.Genres.ENTRY_CONTENT_TYPE; case LISTS: return MediaStore.Audio.Playlists.CONTENT_TYPE;
            case ARTISTS: return w.id < 0 ? MediaStore.Audio.Artists.CONTENT_TYPE : MediaStore.Audio.Artists.ENTRY_CONTENT_TYPE; case ALBUMS: return w.id < 0 ? MediaStore.Audio.Albums.CONTENT_TYPE : MediaStore.Audio.Albums.ENTRY_CONTENT_TYPE; case ALBUMSOF: return MediaStore.Audio.Albums.CONTENT_TYPE;
            case DOWNLOADS: return MediaStore.Downloads.CONTENT_TYPE; case FILES: return null;
        }
        throw new IllegalStateException("Unknown URL : " + u);
    }
    private String text(String q, Object... a) { String[] s = new String[a.length]; for (int i = 0; i < a.length; i++) s[i] = "" + a[i]; SQLiteDatabase d = ix.open(); try { return Table.one(d, q, s); } finally { ix.done(); } }
    private String path(long id) throws FileNotFoundException { String s = text("SELECT _data FROM files WHERE _id=?", id); if (s == null) throw new FileNotFoundException("No item with number " + id); return s; }

    // ---- news ----
    private final LinkedHashMap<Uri, Integer> news = new LinkedHashMap<>();
    @Override public void news(long id, int media, boolean down, int what) {
        if (Misc.gallery == 0) return;
        synchronized (news) {
            for (String v : new String[] { "external_primary", "external" }) {
                // many are said with one word
                if (news.size() > 400) { news.put(Uri.parse("content://media/" + v), 8); continue; }
                news.put(at(v, media, id), what);
                if (media != Index.NONE && media <= Index.LIST) news.put(at(v, 0, id), what);
                if (down) news.put(Uri.parse("content://media/" + v + "/downloads/" + id), what);
                if (media == Index.AUDIO) for (String s : new String[] { "genres", "playlists", "artists", "albums" }) news.put(Uri.parse("content://media/" + v + "/audio/" + s), what);
            }
        }
    }
    /** Tell it, when all of it is in the table. */
    private void flush() {
        LinkedHashMap<Uri, Integer> l;
        synchronized (news) { if (news.isEmpty() || ix.writes()) return; l = new LinkedHashMap<>(news); news.clear(); }
        for (int what : new int[] { 4, 8, 16 }) { ArrayList<Uri> u = new ArrayList<>(); for (Map.Entry<Uri, Integer> e : l.entrySet()) if (e.getValue() == what) u.add(e.getKey()); if (!u.isEmpty()) getContext().getContentResolver().notifyChange(u, null, what); }
    }
    @Override public ContentProviderResult[] applyBatch(ArrayList<ContentProviderOperation> l) throws OperationApplicationException {
        OperationApplicationException[] bad = { null };
        ix.sync();
        try { return ix.work(d -> { try { return super.applyBatch(l); } catch (OperationApplicationException e) { bad[0] = e; throw new IllegalStateException(e); } }); }
        catch (IllegalStateException e) { if (bad[0] != null) throw bad[0]; throw e; } finally { flush(); }
    }
    @Override public int bulkInsert(Uri u, ContentValues[] v) { What w = new What(u); try { return w.k == MEMBERS ? join(w, v) : ix.work(d -> { int n = 0; for (ContentValues x : v) if (insert(u, x, null) != null) n++; return n; }); } finally { flush(); } }

    // ---- where a file goes ----
    private static final String[][] FOLDERS = { null, { "Pictures", "DCIM", "Pictures" }, { "Music", "Alarms", "Audiobooks", "Music", "Notifications", "Podcasts", "Ringtones" }, { "Movies", "DCIM", "Movies", "Pictures" }, { "Download", "Download", "Documents" }, { "Download", "Download" }, { "Music", "Music", "Movies" } };
    private static final String[] USUAL = { null, "image/jpeg", "audio/mpeg", "video/mp4", "application/octet-stream", "application/octet-stream", "audio/mpegurl" };
    private static String ending(String mime) { String e = Store.ext(mime); return e != null ? e : android.webkit.MimeTypeMap.getSingleton().getExtensionFromMimeType(mime); }
    private static boolean suits(int k, String mime) { int m = Index.kind(mime); return k == IMAGES ? m == Index.IMAGE : k == AUDIO ? m == Index.AUDIO : k == VIDEO ? m == Index.VIDEO : k != LISTS || m == Index.LIST; }
    private static final String[] SAYS = { null, "image/*", "audio/*", "video/*", null, null, "audio/mpegurl" };
    private static String type(What w, Who o, String mime, String name) {
        String real = name == null ? USUAL[w.k] : Store.mime(name);
        if (mime == null) mime = name != null && o.sdk >= 30 ? real : name != null && suits(w.k, real) ? real : USUAL[w.k];
        else if (!mime.equals("application/octet-stream") && ending(mime = mime.toLowerCase(Locale.ROOT)) == null && !(name != null && mime.equals(real))) {
            if (name != null && w.k <= VIDEO && suits(w.k, real)) mime = real; else if (o.sdk >= 30 && mime.indexOf('*') >= 0) throw new IllegalArgumentException("Unsupported MIME type " + mime); else if (mime.indexOf('*') >= 0) mime = USUAL[w.k];
        }
        if (!suits(w.k, mime)) throw new IllegalArgumentException("MIME type " + mime + " cannot be inserted into " + w.uri + "; expected MIME type under " + SAYS[w.k]);
        return mime;
    }
    private static String clean(String n) { n = Store.clean(n); return n.startsWith(".") ? "_" + n.substring(1) : n; }
    private static String first(String rel) { int i = rel.indexOf('/'); return i < 0 ? rel : rel.substring(0, i); }
    private static final Pattern CAMERA = Pattern.compile("([A-Z0-9_]{4})([0-9]{4})"), DATED = Pattern.compile("((?:IMG|MVIMG|VID)_[0-9]{8}_[0-9]{6})(?:~([0-9]+))?");
    /** Where the values say that it is to be, as they are after `type`. {old}: where it is now */
    private String place(What w, Who o, ContentValues v, Bundle x, String old, boolean unique) {
        String rel = v.getAsString("relative_path"), n = v.getAsString("_display_name"), mime = v.getAsString("mime_type");
        int k = w.k <= VIDEO || w.k == LISTS || w.k == DOWNLOADS ? w.k : FILES, kind = Index.kind(mime);
        ArrayList<String> ok = new ArrayList<>(Arrays.asList(FOLDERS[k]).subList(1, FOLDERS[k].length));
        String usual = FOLDERS[k][0];
        if (k == FILES && (kind == Index.LIST || kind == Index.SUBTITLE)) { ok.add("Music"); ok.add("Movies"); usual = kind == Index.LIST ? "Music" : "Movies"; }
        StringBuilder in = new StringBuilder();
        for (String s : (rel == null ? usual : rel).split("/")) if (!s.isEmpty()) in.append(clean(s)).append('/');
        String top = in.length() == 0 ? null : first(in.toString()), was = old == null ? null : old.substring(Index.ROOT.length() + 1);
        boolean fine = o.all || top != null && ok.contains(top) || was != null && (was.indexOf('/') < 0 ? top == null : first(was).equals(top)) || in.toString().startsWith("Android/media/" + o.pkg + "/");
        Uri near = x.getParcelable(MediaStore.QUERY_ARG_RELATED_URI);
        if (near != null && old == null) {
            What a = new What(near);
            String at = a.item() ? text("SELECT relative_path FROM files WHERE _id=?", a.id) : null;
            int m = at == null ? -1 : Integer.parseInt(text("SELECT media_type FROM files WHERE _id=?", a.id));
            if (at == null || m != kind || rel != null && !at.equalsIgnoreCase(in.toString())) throw new IllegalArgumentException("Placement of " + mime + " item not allowed in relation to " + (at == null ? near.toString() : text("SELECT mime_type FROM files WHERE _id=?", a.id)) + " item");
            in.setLength(0); in.append(at.equals("/") ? "" : at); fine = true;
        }
        if (!fine) throw new IllegalArgumentException("Primary directory " + top + " not allowed for " + w.uri + "; allowed directories are " + ok);
        n = clean(n == null ? "" + System.currentTimeMillis() : n);
        // the ending has to fit the type
        int i = n.lastIndexOf('.');
        String e = mime.equals("application/octet-stream") ? null : ending(mime), a = n, z = "";
        if (i > 0 && (e == null || Store.mime(n).equals(mime) || n.substring(i + 1).equalsIgnoreCase(e))) { a = n.substring(0, i); z = n.substring(i); } else if (e != null) z = "." + e;
        boolean pending = one(v, "is_pending"), trashed = !pending && one(v, "is_trashed");
        long now = System.currentTimeMillis() / 1000;
        String pre = Index.ROOT + "/" + in + (pending ? ".pending-" + (now + 7 * 86400) + "-" : trashed ? ".trashed-" + (now + 30 * 86400) + "-" : "");
        if (!unique || !new File(pre + a + z).exists()) return pre + a + z;
        Matcher m;
        if (in.toString().startsWith("DCIM/")) {
            if ((m = CAMERA.matcher(a)).matches()) { for (int c = Integer.parseInt(m.group(2)) + 1; c <= 9999; c++) { String s = pre + m.group(1) + String.format(Locale.ROOT, "%04d", c) + z; if (!new File(s).exists()) return s; } throw new IllegalStateException("Failed to build unique file: " + pre + a + z); }
            if ((m = DATED.matcher(a)).matches()) { for (int c = m.group(2) == null ? 2 : Integer.parseInt(m.group(2)) + 1; c <= 99; c++) { String s = pre + m.group(1) + "~" + c + z; if (!new File(s).exists()) return s; } throw new IllegalStateException("Failed to build unique file: " + pre + a + z); }
        }
        for (int c = 1; c < 32; c++) if (!new File(pre + a + " (" + c + ")" + z).exists()) return pre + a + " (" + c + ")" + z;
        throw new IllegalStateException("Failed to build unique file: " + pre + a + z);
    }
    private static boolean one(ContentValues v, String k) { Integer i = v.getAsInteger(k); return i != null && i != 0; }
    /** A path that an app has given itself, or null if it does not lie in the shared storage */
    private static String given(Who o, String p) {
        String r;
        try { r = real(real(p).getCanonicalPath()).getPath(); } catch (IOException e) { r = p; }
        if (r.startsWith(Index.ROOT + "/") && r.length() > Index.ROOT.length() + 1) return r;
        if (o.sdk >= 29) throw new IllegalArgumentException("Requested path " + p + " doesn't appear under [" + Index.ROOT + "]");
        return null;
    }
    /** What nobody may say who is not the store itself */
    private static ContentValues own(ContentValues in, Who o) {
        ContentValues v = Table.own(in);
        for (String s : new String[] { "_id", "is_download", "date_expires", "latitude", "longitude", "generation_added", "generation_modified", "volume_name", "bucket_id", "bucket_display_name", "date_added", "_count" }) v.remove(s);
        if (!o.system) v.remove("owner_package_name");
        if (!o.all && !o.old) v.remove("_data");
        return v;
    }

    // ---- new ones ----
    private static final String READONLY = "Genres are read-only";
    @Override public Uri insert(Uri u, ContentValues v) { return insert(u, v, null); }
    @Override public Uri insert(Uri u, ContentValues in, Bundle x) {
        What w = new What(u);
        Who o = who();
        Bundle more = x == null ? Bundle.EMPTY : x;
        switch (w.k) {
            case NONE: case FSID: case VERSION: throw new UnsupportedOperationException("Unknown or unsupported URL: " + u);
            case SCANNER: return MediaStore.getMediaScannerUri();
            case GENRES: case GENRE: case GENRESOF: if (o.sdk >= 30) throw new IllegalArgumentException(READONLY); return null;
            case ARTISTS: case ALBUMS: case ALBUMSOF: throw new UnsupportedOperationException("Albums/Artists/Genres cannot be directly modified");
        }
        if (w.inside) throw new UnsupportedOperationException("Writing to internal storage is not supported.");
        ix.sync();
        try {
            if (w.k == MEMBERS) return ix.work(d -> join(w, in) > 0 ? w.with(Table.num(text("SELECT MAX(_id) FROM audio_playlists_map WHERE playlist_id=?", w.id))) : null);
            return ix.work(d -> w.k == THUMBS || w.k == FILMTHUMBS || w.k == COVERS ? thumb(d, w, o, in) : add(d, w, o, in, more));
        } finally { flush(); }
    }
    private Uri thumb(SQLiteDatabase d, What w, Who o, ContentValues in) {
        ContentValues v = Table.own(in);
        for (String k : v.keySet().toArray(new String[0])) if (!map(w.k).containsKey(k) || k.equals("_count")) v.remove(k);
        // apps from before Android 10 say where theirs is
        if (w.k != COVERS && !o.old && !o.all || v.getAsString("_data") == null) {
            File f = new File(folder(w.k == THUMBS ? Index.IMAGE : w.k == COVERS ? Index.AUDIO : Index.VIDEO), System.currentTimeMillis() + "-" + new Random().nextInt(1000) + ".jpg");
            v.put("_data", f.getPath());
        }
        long id = d.replace(TABLE[w.k], null, v);
        return id < 0 ? null : w.with(id);
    }
    private Uri add(SQLiteDatabase d, What w, Who o, ContentValues in, Bundle x) {
        ContentValues v = own(in, o);
        String name = v.getAsString("_display_name"), p = v.getAsString("_data"), called = v.getAsString("name");
        if (w.k == LISTS) { if (name == null && p == null) name = called; if (v.getAsString("mime_type") == null && name != null && Index.kind(Store.mime(name)) != Index.LIST) v.put("mime_type", USUAL[LISTS]); }
        if (p != null) { p = given(o, p); if (p == null) return null; name = p.substring(p.lastIndexOf('/') + 1); String t = v.getAsString("mime_type"); if (t == null || !suits(w.k, t)) t = suits(w.k, Store.mime(name)) ? Store.mime(name) : USUAL[w.k]; v.put("mime_type", t); }
        else { v.put("mime_type", type(w, o, v.getAsString("mime_type"), name)); if (name != null) v.put("_display_name", name); p = place(w, o, v, x, null, true); }
        File f = new File(p);
        f.getParentFile().mkdirs();
        long id = Index.number(d, "SELECT _id FROM files WHERE _data=?", p);
        if (id >= 0) { String by = Table.one(d, "SELECT owner_package_name FROM files WHERE _id=?", "" + id); if (!o.all && by != null && !by.equals(o.pkg)) { if (o.sdk >= 30) throw new SQLiteConstraintException("UNIQUE constraint failed: files._data"); return null; } }
        ContentValues r = ix.path(p, v.getAsString("mime_type"));
        // what an app says about a file holds until it is there
        if (f.exists()) { v.remove("_size"); v.remove("date_modified"); }
        for (Map.Entry<String, Object> e : v.valueSet()) if (map(w.k).containsKey(e.getKey()) && !r.containsKey(e.getKey())) Index.put(r, e.getKey(), e.getValue() == null || e.getValue() instanceof byte[] ? e.getValue() : e.getValue().toString());
        for (String s : new String[] { "title", "artist", "album", "is_music", "is_ringtone", "is_alarm", "is_notification", "is_podcast", "is_audiobook" }) if (v.get(s) != null && map(w.k).containsKey(s)) r.put(s, v.getAsString(s));
        if (w.k == LISTS) r.put("name", called != null ? called : r.getAsString("title"));
        if (r.getAsInteger("media_type") == Index.AUDIO) Inside.keys(p, r);
        if (!r.containsKey("owner_package_name") || o.system) { String by = o.system ? v.getAsString("owner_package_name") : o.pkg; if (by == null && !r.containsKey("owner_package_name") && o.pkg.equals(Index.SHELL)) by = o.pkg; if (by != null) r.put("owner_package_name", by); }
        // on a phone it is the kind that somebody has asked for, until the file is there
        r.put("generation_modified", ix.generation());
        boolean fresh = id < 0;
        if (fresh) { r.put("date_added", System.currentTimeMillis() / 1000); r.put("generation_added", ix.generation()); id = d.insertOrThrow("files", null, r); } else ix.touch(id, r);
        if (w.k == LISTS) try { f.createNewFile(); } catch (IOException e) { android.util.Log.w("tinydroid", "media: " + e); }
        if (f.exists()) ix.again(p);
        if (fresh) news(id, w.k <= VIDEO ? w.k : r.getAsInteger("media_type"), one(r, "is_download"), 4);
        return w.with(id);
    }

    // ---- changes ----
    private static final HashSet<String> PLACE = new HashSet<>(Arrays.asList("_data", "relative_path", "_display_name", "mime_type", "is_pending", "is_trashed")), OPEN = new HashSet<>(Arrays.asList("_data", "relative_path", "_display_name", "is_pending", "is_trashed", "is_favorite", "owner_package_name", "bookmark", "tags", "category", "name", "download_uri", "referer_uri", "mime_type", "media_type"));
    private static String[] first(SQLiteDatabase d, What w, Who o, boolean write) {
        SQLiteQueryBuilder q = rows(w, o, write, Bundle.EMPTY);
        q.setProjectionMap(null); q.setStrictColumns(false); q.setStrictGrammar(false);
        try (Cursor c = q.query(d, new String[] { "_data", "is_pending", "owner_package_name", "media_type" }, null, null, null, null, null)) { return c.moveToFirst() ? new String[] { c.getString(0), c.getString(1), c.getString(2), c.getString(3) } : null; }
    }
    /** One item for somebody who wants to do something with it: {path, pending, owner, kind}. Null: it is not there any more. */
    private String[] item(What w, Who o, boolean write) {
        SQLiteDatabase d = ix.open();
        try {
            String[] r = first(d, w, o, write);
            if (r != null) { if ("1".equals(r[1]) && !o.all && !o.pkg.equals(r[2])) throw new IllegalStateException("Only owner is able to interact with pending item " + w.uri); return r; }
            SecurityException no = new SecurityException(o.pkg + " has no access to " + w.uri);
            // the user can be asked about one that the app can see
            if (write && w.k <= VIDEO && first(d, w, o, false) != null) {
                PendingIntent ask = Allow.request(getContext(), "create_write_request", ClipData.newRawUri(null, w.with(w.id).buildUpon().path("external_primary/" + SEG[w.k] + "/" + w.id).build()), null);
                throw new RecoverableSecurityException(no, no.getMessage(), new RemoteAction(android.graphics.drawable.Icon.createWithResource("android", android.R.drawable.ic_menu_edit), tr("Allow"), tr("Allow"), ask));
            }
            // whoever deletes a file by its path and then its row does nothing wrong
            if (first(d, w, new Who("android", true), false) == null && w.id <= Index.number(d, "SELECT seq FROM sqlite_sequence WHERE name='files'")) return null;
            throw no;
        } finally { ix.done(); }
    }
    private static ArrayList<Long> ids(SQLiteDatabase d, What w, Who o, Bundle x) {
        ArrayList<Long> l = new ArrayList<>();
        String sel = x.getString(ContentResolver.QUERY_ARG_SQL_SELECTION);
        String[] args = x.getStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS);
        try (Cursor c = rows(w, o, true, x).query(d, new String[] { w.k == COVERS ? "album_id" : "_id" }, sel, args, null, null, null)) { while (c.moveToNext()) l.add(c.getLong(0)); }
        return l;
    }
    private static Bundle bundle(String sel, String[] args) { Bundle b = new Bundle(); b.putString(ContentResolver.QUERY_ARG_SQL_SELECTION, sel); b.putStringArray(ContentResolver.QUERY_ARG_SQL_SELECTION_ARGS, args); return b; }
    private static void changeable(What w, Who o) {
        if (w.k == NONE || w.k >= SCANNER) throw new UnsupportedOperationException("Unknown or unsupported URL: " + w.uri);
        if (w.k >= GENRES && w.k <= GENRESOF || w.k >= ARTISTS && w.k <= ALBUMS) throw new UnsupportedOperationException("Albums/Artists/Genres cannot be directly modified");
    }
    @Override public int update(Uri u, ContentValues v, String sel, String[] args) { return update(u, v, bundle(sel, args)); }
    @Override public int update(Uri u, ContentValues in, Bundle x) {
        What w = new What(u);
        Who o = who();
        changeable(w, o);
        if (w.inside) return 0;
        Bundle more = x == null ? Bundle.EMPTY : x;
        ix.sync();
        try { return ix.work(d -> change(d, w, o, Table.own(in), more)); } finally { flush(); }
    }
    private int change(SQLiteDatabase d, What w, Who o, ContentValues in, Bundle x) {
        if (w.k == MEMBERS && w.sub >= 0) return in.getAsInteger("play_order") == null ? 0 : move(d, w, o, in.getAsInteger("play_order"));
        if (w.k == MEMBERS) {
            ContentValues v = new ContentValues(); for (String k : new String[] { "audio_id", "play_order" }) if (in.getAsInteger(k) != null) v.put(k, in.getAsInteger(k));
            if (v.size() == 0) return 0;
            lists(w);
            if (item(list(w), o, true) == null) return 0;
            ArrayList<Long> l = ids(d, w, o, x);
            if (l.isEmpty()) return 0;
            int n = d.update("audio_playlists_map", v, "_id IN (" + join(l) + ")", null);
            write(d, w.id, members(d, w.id));
            return n;
        }
        if (!w.files()) { for (String k : in.keySet().toArray(new String[0])) if (!map(w.k).containsKey(k) || k.startsWith("_id") || k.equals("_count")) in.remove(k); ArrayList<Long> l = ids(d, w, o, x); return in.size() == 0 || l.isEmpty() ? 0 : d.update(TABLE[w.k], in, (w.k == COVERS ? "album_id" : "_id") + " IN (" + join(l) + ")", null); }
        String[] now = w.id >= 0 ? item(w, o, true) : null;
        if (w.id >= 0 && now == null) return 0;
        ContentValues v = own(in, o);
        boolean open = now != null && "1".equals(now[1]) || o.system, again = false;
        for (String k : v.keySet().toArray(new String[0])) if (!OPEN.contains(k) && !(open && map(w.k).containsKey(k))) { v.remove(k); again = true; }
        if (w.k == LISTS && v.getAsString("name") != null && v.get("_display_name") == null) v.put("_display_name", v.getAsString("name"));
        boolean place = false;
        for (String k : v.keySet()) place |= PLACE.contains(k);
        if (place && w.id < 0) throw new IllegalArgumentException("Movement of " + w.uri + " which isn't part of well-defined collection not allowed");
        if (v.size() == 0) { if (again && now != null) ix.again(now[0]); return 0; }
        ArrayList<Long> l = ids(d, w, o, x);
        if (l.isEmpty()) return 0;
        if (!place) { for (long id : l) ix.touch(id, new ContentValues(v)); if (again && now != null) ix.again(now[0]); return l.size(); }
        String to = target(d, w, o, v, x, now[0]);
        if (to == null) return 0;
        String mime = v.getAsString("mime_type");
        for (String k : PLACE) v.remove(k);
        if (!to.equals(now[0])) {
            String[] a = now[0].split("/"), b = to.split("/");
            if (b.length > 7 && b[4].equals("Android") && a.length > 7 && a[4].equals("Android") && !a[6].equals(b[6]) && !o.all) throw new IllegalArgumentException("Changing ownership from " + a[6] + " to " + b[6] + " not allowed");
            String other = Table.one(d, "SELECT _id FROM files WHERE _data=?", to);
            if (other != null) {
                String by = Table.one(d, "SELECT owner_package_name FROM files WHERE _id=?", other);
                if (o.sdk >= 30 || !o.write && by != null && !by.equals(o.pkg)) throw new SQLiteConstraintException("UNIQUE constraint failed: files._data");
                ix.remove(Long.parseLong(other));
            }
            File f = new File(now[0]), g = new File(to);
            g.getParentFile().mkdirs();
            if (f.exists() && !Store.move(f, g)) throw new IllegalStateException("Failed to rename " + f + " to " + g);
        }
        ContentValues r = ix.path(to, mime);
        // what a sound calls itself is written in it
        if (r.getAsInteger("media_type") == Index.AUDIO) for (String k : new String[] { "title", "artist", "album" }) r.remove(k);
        if (w.k == LISTS && v.get("name") == null) r.put("name", r.getAsString("title"));
        r.putAll(v); r.put("_deep", 0);
        ix.touch(w.id, r);
        ix.again(to);
        return 1;
    }
    /** Where an item is after a change. Leaves its type in {v}. */
    private String target(SQLiteDatabase d, What w, Who o, ContentValues v, Bundle x, String old) {
        ContentValues b = new ContentValues();
        String was;
        boolean pending, trashed;
        try (Cursor c = d.rawQuery("SELECT relative_path, _display_name, mime_type, is_pending, is_trashed FROM files WHERE _id=" + w.id, null)) {
            c.moveToFirst();
            b.put("relative_path", c.getString(0)); b.put("_display_name", c.getString(1)); b.put("mime_type", was = c.getString(2)); b.put("is_pending", c.getInt(3)); b.put("is_trashed", c.getInt(4));
            pending = c.getInt(3) != 0; trashed = c.getInt(4) != 0;
        }
        String p = v.getAsString("_data");
        if (p != null) { p = given(o, p); String t = v.getAsString("mime_type"); if (p != null) v.put("mime_type", t != null ? t : p.substring(p.lastIndexOf('.') + 1).equalsIgnoreCase(old.substring(old.lastIndexOf('.') + 1)) ? was : Store.mime(p)); return p; }
        boolean moves = false;
        for (String k : new String[] { "relative_path", "_display_name", "mime_type" }) { String s = v.getAsString(k); if (s != null && !s.equals(b.getAsString(k))) { b.put(k, s); moves = true; } }
        for (String k : new String[] { "is_pending", "is_trashed" }) if (v.getAsInteger(k) != null) b.put(k, one(v, k) ? 1 : 0);
        if (v.getAsString("mime_type") != null) b.put("mime_type", type(w, o, v.getAsString("mime_type"), b.getAsString("_display_name")));
        v.put("mime_type", b.getAsString("mime_type"));
        if (!moves && one(b, "is_pending") == pending && one(b, "is_trashed") == trashed) return old;
        // a folder has no type
        if (was == null) b.put("mime_type", USUAL[FILES]);
        return place(w, o, b, x, old, false).equals(old) ? old : place(w, o, b, x, old, true);
    }
    private static String join(Collection<?> l) { StringBuilder s = new StringBuilder(); for (Object o : l) s.append(s.length() > 0 ? "," : "").append(o); return s.toString(); }

    @Override public int delete(Uri u, String sel, String[] args) { return delete(u, bundle(sel, args)); }
    @Override public int delete(Uri u, Bundle x) {
        What w = new What(u);
        Who o = who();
        if (w.k >= GENRES && w.k <= GENRESOF) { if (o.sdk >= 30) throw new IllegalArgumentException(READONLY); return 0; }
        if (w.k == SCANNER) return 0;
        changeable(w, o);
        if (w.inside) return 0;
        Bundle more = x == null ? Bundle.EMPTY : x;
        ix.sync();
        try {
            return ix.work(d -> {
                if (w.item() && item(w, o, true) == null) return 0;
                if (w.k == MEMBERS) return leave(d, w, o, more);
                ArrayList<Long> l = ids(d, w, o, more);
                if (l.isEmpty()) return 0;
                if (!w.files()) {
                    try (Cursor c = d.rawQuery("SELECT _data FROM " + TABLE[w.k] + " WHERE " + (w.k == COVERS ? "album_id" : "_id") + " IN (" + join(l) + ")", null)) { while (c.moveToNext()) if (c.getString(0) != null && c.getString(0).contains("/.thumbnails/")) new File(c.getString(0)).delete(); }
                    return d.delete(TABLE[w.k], (w.k == COVERS ? "album_id" : "_id") + " IN (" + join(l) + ")", null);
                }
                boolean data = !"false".equals(u.getQueryParameter(MediaStore.PARAM_DELETE_DATA));
                for (long id : l) { String p = Table.one(d, "SELECT _data FROM files WHERE _id=?", "" + id); if (data && p != null) new File(p).delete(); ix.remove(id); }
                return l.size();
            });
        } finally { flush(); }
    }

    // ---- lists of sounds: the rows, and an M3U file that says the same ----
    private What list(What w) { return new What(w.uri.buildUpon().path(w.uri.getPathSegments().get(0) + "/audio/playlists/" + w.id).clearQuery().build()); }
    /** Lists that somebody has written into the folders, or written to */
    private void lists(What w) {
        ArrayList<String[]> l = new ArrayList<>();
        SQLiteDatabase x = ix.open();
        try (Cursor c = x.rawQuery("SELECT _id, _data FROM files WHERE media_type=4 AND _deep=0", null)) { while (c.moveToNext()) l.add(new String[] { c.getString(0), c.getString(1) }); } finally { ix.done(); }
        if (l.isEmpty()) return;
        ix.work(d -> {
            for (String[] s : l) {
                // somebody else was quicker
                if (Index.number(d, "SELECT _deep FROM files WHERE _id=?", s[0]) != 0) continue;
                ArrayList<long[]> m = new ArrayList<>();
                File f = new File(s[1]);
                if (f.length() < 1 << 20) try (BufferedReader r = new BufferedReader(new InputStreamReader(new FileInputStream(f)))) {
                    for (String t; (t = r.readLine()) != null; ) {
                        t = t.trim();
                        // PLS says File1=...
                        if (t.regionMatches(true, 0, "File", 0, 4) && t.indexOf('=') > 0) t = t.substring(t.indexOf('=') + 1); else if (t.endsWith("]") || t.regionMatches(true, 0, "Title", 0, 5) && t.indexOf('=') > 0 || t.regionMatches(true, 0, "Length", 0, 6) && t.indexOf('=') > 0) continue;
                        if (t.isEmpty() || t.startsWith("#") || t.startsWith("<")) continue;
                        t = t.replace('\\', '/');
                        File g = t.startsWith("/") ? real(t) : new File(f.getParentFile(), t);
                        long id = Index.number(d, "SELECT _id FROM files WHERE media_type=2 AND _data=?", android.system.Os.realpath(g.getPath()));
                        if (id >= 0) m.add(new long[] { -1, id });
                    }
                } catch (IOException | android.system.ErrnoException e) { }
                set(d, Long.parseLong(s[0]), m);
                d.execSQL("UPDATE files SET _deep=1, name=IFNULL(name, title) WHERE _id=" + s[0]);
            }
            return null;
        });
    }
    private static ArrayList<long[]> members(SQLiteDatabase d, long list) { ArrayList<long[]> m = new ArrayList<>(); try (Cursor c = d.rawQuery("SELECT _id, audio_id FROM audio_playlists_map WHERE playlist_id=" + list + " ORDER BY play_order", null)) { while (c.moveToNext()) m.add(new long[] { c.getLong(0), c.getLong(1) }); } return m; }
    private static void set(SQLiteDatabase d, long list, ArrayList<long[]> m) {
        d.delete("audio_playlists_map", "playlist_id=" + list, null);
        for (int i = 0; i < m.size(); i++) d.execSQL("INSERT INTO audio_playlists_map VALUES(?,?,?,?)", new Object[] { m.get(i)[0] < 0 ? null : (Object) m.get(i)[0], m.get(i)[1], list, i + 1 });
    }
    private void save(SQLiteDatabase d, long list, ArrayList<long[]> m) { set(d, list, m); write(d, list, m); }
    private void write(SQLiteDatabase d, long list, ArrayList<long[]> m) {
        String p = Table.one(d, "SELECT _data FROM files WHERE _id=?", "" + list), at = p.substring(0, p.lastIndexOf('/') + 1);
        StringBuilder s = new StringBuilder("#EXTM3U\n");
        for (long[] a : m) {
            String f = Table.one(d, "SELECT _data FROM files WHERE _id=?", "" + a[1]);
            if (f == null) continue;
            // as seen from the list, so that both can be moved together
            String up = at, dots = "";
            while (!f.startsWith(up)) { up = up.substring(0, up.lastIndexOf('/', up.length() - 2) + 1); dots += "../"; }
            s.append(dots).append(f.substring(up.length())).append('\n');
        }
        try (FileOutputStream o = new FileOutputStream(p)) { o.write(s.toString().getBytes()); } catch (IOException e) { android.util.Log.w("tinydroid", "media: " + e); }
        ix.again(p);
        d.execSQL("UPDATE files SET _deep=1 WHERE _id=" + list);
    }
    private int join(What w, ContentValues... l) {
        Who o = who();
        ix.sync(); lists(w);
        if (item(list(w), o, true) == null) return 0;
        return ix.work(d -> {
            ArrayList<long[]> m = members(d, w.id);
            int n = 0;
            for (ContentValues v : l) {
                Long id = v.getAsLong("audio_id"); Integer at = v.getAsInteger("play_order");
                if (id == null || Index.number(d, "SELECT 1 FROM files WHERE media_type=2 AND _id=?", "" + id) < 0) throw new IllegalArgumentException("No sound " + id);
                m.add(at == null ? m.size() : Math.max(0, Math.min(m.size(), at - 1)), new long[] { -1, id }); n++;
            }
            save(d, w.id, m);
            return n;
        });
    }
    private int move(SQLiteDatabase d, What w, Who o, int to) {
        if (item(list(w), o, true) == null) return 0;
        ArrayList<long[]> m = members(d, w.id);
        int from = -1;
        if (Table.yes(w.uri, "move")) from = (int) w.sub - 1; else for (int i = 0; i < m.size(); i++) if (m.get(i)[0] == w.sub) from = i;
        if (from < 0 || from >= m.size()) return 0;
        long[] a = m.remove(from);
        m.add(Math.max(0, Math.min(m.size(), to - 1)), a);
        save(d, w.id, m);
        return 1;
    }
    private int leave(SQLiteDatabase d, What w, Who o, Bundle x) {
        if (item(list(w), o, true) == null) return 0;
        ArrayList<Long> l = ids(d, w, o, x);
        ArrayList<long[]> m = members(d, w.id);
        int n = m.size();
        m.removeIf(a -> l.contains(a[0]));
        if (m.size() < n) save(d, w.id, m);
        return n - m.size();
    }

    // ---- the files themselves ----
    @Override public ParcelFileDescriptor openFile(Uri u, String mode) throws FileNotFoundException {
        What w = new What(u);
        Who o = who();
        ix.sync();
        flush();
        if (w.k == COVERS || w.k == ALBUMS || w.small) return picture(w, o);
        if ((w.k == THUMBS || w.k == FILMTHUMBS) && w.id >= 0) {
            String p = text("SELECT _data FROM " + TABLE[w.k] + " WHERE _id=?", w.id);
            if (p == null) throw new FileNotFoundException("No small picture with number " + w.id);
            return ParcelFileDescriptor.open(new File(p), ParcelFileDescriptor.parseMode(mode));
        }
        if (!w.item() || w.inside && w.k != AUDIO) throw new FileNotFoundException("No file at " + u);
        if (w.inside) { if (!mode.equals("r")) throw new FileNotFoundException("The sounds of the system cannot be changed"); return Bells.open(w.id); }
        int bits = ParcelFileDescriptor.parseMode(mode);
        boolean write = (bits & ParcelFileDescriptor.MODE_WRITE_ONLY) != 0;
        String[] it;
        try { it = item(w, o, write); } catch (SecurityException e) { if (first(w) == null) throw new FileNotFoundException("No item at " + u); throw e; }
        if (it == null) throw new FileNotFoundException("No item at " + u);
        boolean where = where(o, it);
        if (MediaStore.getRequireOriginal(u) && !where) throw new UnsupportedOperationException("Caller must hold ACCESS_MEDIA_LOCATION permission to access original");
        File f = near(new File(it[0]));
        if (write) { bits = bits & ~ParcelFileDescriptor.MODE_READ_WRITE | ParcelFileDescriptor.MODE_READ_WRITE | ParcelFileDescriptor.MODE_CREATE; f.getParentFile().mkdirs(); }
        else return read(f, o, it);
        return ParcelFileDescriptor.open(f, bits);
    }
    /** May this app know where a photo was taken? */
    private static boolean where(Who o, String[] it) { return o.system || it[2] != null && it[2].equals(o.pkg) || Pm.get().perm("android.permission.ACCESS_MEDIA_LOCATION", o.pkg) == 0; }
    /** An item to read, without the place if that is not for this app */
    private static ParcelFileDescriptor read(File f, Who o, String[] it) throws FileNotFoundException {
        if (!where(o, it) && o.sdk >= 29 && it[3].equals("1")) { Browse.Exif e = new Browse.Exif(f, true); if (!e.place.isEmpty()) return blind(f, e.place); }
        return ParcelFileDescriptor.open(f, ParcelFileDescriptor.MODE_READ_ONLY);
    }
    private String first(What w) { return text("SELECT _data FROM files WHERE _id=?", w.id); }
    /** On a phone a name in the shared storage is the same in small and in capital letters. */
    private static File near(File f) {
        if (f.exists() || f.getPath().length() <= Index.ROOT.length()) return f;
        File d = near(f.getParentFile());
        String[] l = d.list();
        if (l != null) for (String n : l) if (n.equalsIgnoreCase(f.getName())) return new File(d, n);
        return new File(d, f.getName());
    }
    /** A copy that does not say where a photo was taken */
    private static ParcelFileDescriptor blind(File f, List<int[]> place) throws FileNotFoundException {
        FileDescriptor o = null;
        try (FileInputStream i = new FileInputStream(f)) {
            o = Player.nameless();
            byte[] b = new byte[64 << 10]; long at = 0;
            for (int n; (n = i.read(b)) > 0; at += n) { for (int[] p : place) for (long k = Math.max(p[0], at); k < Math.min(p[0] + (long) p[1], at + n); k++) b[(int) (k - at)] = 0; for (int k = 0; k < n; ) k += android.system.Os.pwrite(o, b, k, n - k, at + k); }
            return ParcelFileDescriptor.dup(o);
        } catch (IOException | android.system.ErrnoException e) { throw new FileNotFoundException(e.toString()); } finally { if (o != null) try { android.system.Os.close(o); } catch (android.system.ErrnoException e) { } }
    }
    private ParcelFileDescriptor picture(What w, Who o) throws FileNotFoundException {
        if (w.id < 0) throw new FileNotFoundException("No file at " + w.uri);
        if (w.small) { String[] it = item(w, o, false); if (it == null) throw new FileNotFoundException("No item at " + w.uri); try { return ParcelFileDescriptor.open(small(w.id, w.k, it[0]), ParcelFileDescriptor.MODE_READ_ONLY); } catch (IOException e) { throw new FileNotFoundException(e.getMessage()); } }
        if (!o.read) throw new SecurityException(o.pkg + " has no access to " + w.uri);
        String own = text("SELECT _data FROM album_art WHERE album_id=?", w.id);
        if (own != null && new File(own).exists()) return ParcelFileDescriptor.open(new File(own), ParcelFileDescriptor.MODE_READ_ONLY);
        ix.deep(1, "2", -1);
        ArrayList<long[]> l = new ArrayList<>(); ArrayList<String> p = new ArrayList<>();
        SQLiteDatabase d = ix.open();
        try (Cursor c = d.rawQuery("SELECT _id, _data FROM files WHERE media_type=2 AND album_id=" + w.id + " ORDER BY track", null)) { while (c.moveToNext()) { l.add(new long[] { c.getLong(0) }); p.add(c.getString(1)); } } finally { ix.done(); }
        for (int i = 0; i < p.size(); i++) try { return ParcelFileDescriptor.open(small(l.get(i)[0], Index.AUDIO, p.get(i)), ParcelFileDescriptor.MODE_READ_ONLY); } catch (IOException e) { }
        throw new FileNotFoundException("No picture for " + w.uri);
    }
    private static File folder(int kind) {
        File d = Index.picture(0, kind).getParentFile();
        if (!d.isDirectory()) { d.mkdirs(); try { new File(d, ".nomedia").createNewFile(); } catch (IOException e) { } }
        return d;
    }
    /** The small picture of an item, half as large as the screen, the right way up. It is made once. */
    private static File small(long id, int kind, String path) throws IOException {
        File f = Index.picture(id, kind);
        if (f.exists() && f.lastModified() >= new File(path).lastModified()) return f;
        int[] s = Sys.display();
        int px = Math.min(s[0], s[1]) / 2;
        Bitmap b = null; int turn = 0;
        if (kind == Index.IMAGE) try (FileInputStream i = new FileInputStream(path)) {
            BitmapFactory.Options o = new BitmapFactory.Options(); o.inJustDecodeBounds = true;
            BitmapFactory.decodeFileDescriptor(i.getFD(), null, o);
            if ("image/jpeg".equals(o.outMimeType)) turn = new Browse.Exif(new File(path)).turn;
            o.inJustDecodeBounds = false; o.inSampleSize = Math.max(1, Integer.highestOneBit(Math.max(1, Math.min(o.outWidth, o.outHeight) / px)));
            i.getChannel().position(0);
            b = BitmapFactory.decodeFileDescriptor(i.getFD(), null, o);
        } else try (android.media.MediaMetadataRetriever r = new android.media.MediaMetadataRetriever()) {
            r.setDataSource(path);
            if (kind == Index.VIDEO) b = r.getScaledFrameAtTime(-1, 2, 2 * px, 2 * px);
            else { byte[] c = r.getEmbeddedPicture(); if (c != null) { BitmapFactory.Options o = new BitmapFactory.Options(); o.inJustDecodeBounds = true; BitmapFactory.decodeByteArray(c, 0, c.length, o); o.inJustDecodeBounds = false; o.inSampleSize = Math.max(1, Integer.highestOneBit(Math.max(1, Math.min(o.outWidth, o.outHeight) / px))); b = BitmapFactory.decodeByteArray(c, 0, c.length, o); } }
        } catch (RuntimeException e) { }
        if (b == null) throw new FileNotFoundException("No small picture for " + path);
        float k = Math.min(1f, (float) px / Math.min(b.getWidth(), b.getHeight()));
        if (k < 1 || turn != 0) { Matrix m = new Matrix(); m.postScale(k, k); m.postRotate(turn); Bitmap c = Bitmap.createBitmap(b, 0, 0, b.getWidth(), b.getHeight(), m, true); if (c != b) b.recycle(); b = c; }
        File t = new File(folder(kind), id + "-" + Thread.currentThread().getId() + ".tmp");
        try (FileOutputStream o = new FileOutputStream(t)) { b.compress(Bitmap.CompressFormat.JPEG, 90, o); } finally { b.recycle(); }
        if (!t.renameTo(f)) { t.delete(); throw new IOException("No room for " + f); }
        return f;
    }
    @Override public AssetFileDescriptor openTypedAssetFile(Uri u, String mime, Bundle o) { try { return typed(u, mime, o, null); } catch (FileNotFoundException e) { throw sneak(e); } }
    @Override public AssetFileDescriptor openTypedAssetFile(Uri u, String mime, Bundle o, CancellationSignal c) throws FileNotFoundException { return typed(u, mime, o, c); }
    @SuppressWarnings("unchecked") private static <T extends Throwable> RuntimeException sneak(Throwable t) throws T { throw (T) t; }
    private AssetFileDescriptor typed(Uri u, String mime, Bundle o, CancellationSignal c) throws FileNotFoundException {
        What w = new What(u);
        boolean small = o != null && o.containsKey(ContentResolver.EXTRA_SIZE) && mime != null && mime.startsWith("image/");
        if (small && w.item() && !w.inside) {
            Who a = who();
            ix.sync(); flush();
            String[] it = item(w, a, false);
            if (it == null) throw new FileNotFoundException("No item at " + u);
            int kind = Integer.parseInt(it[3]);
            if (kind == Index.IMAGE) {
                // one that is small already
                BitmapFactory.Options b = new BitmapFactory.Options(); b.inJustDecodeBounds = true;
                BitmapFactory.decodeFile(it[0], b);
                int[] s = Sys.display();
                if (b.outWidth > 0 && (long) b.outWidth * b.outHeight <= (long) s[0] * s[1] / 2) { Bundle x = new Bundle(); x.putInt("android.provider.extra.ORIENTATION", new Browse.Exif(new File(it[0])).turn); return new AssetFileDescriptor(read(new File(it[0]), a, it), 0, AssetFileDescriptor.UNKNOWN_LENGTH, x); }
            }
            if (kind < Index.IMAGE || kind > Index.VIDEO) throw new FileNotFoundException("No small picture for " + u);
            try { return new AssetFileDescriptor(ParcelFileDescriptor.open(small(w.id, kind, it[0]), ParcelFileDescriptor.MODE_READ_ONLY), 0, AssetFileDescriptor.UNKNOWN_LENGTH); } catch (FileNotFoundException e) { throw e; } catch (IOException e) { throw new FileNotFoundException(e.toString()); }
        }
        return openAssetFile(u, "r");
    }

    // ---- everything else ----
    @Override public Uri canonicalize(Uri u) {
        What w = new What(u);
        if (!w.item() || "1".equals(u.getQueryParameter("canonical"))) return w.item() ? u : null;
        try (Cursor c = query(u, new String[] { w.k == AUDIO ? "title" : "document_id" }, null, null)) { String s = c.moveToFirst() ? c.getString(0) : null; return s == null ? null : u.buildUpon().appendQueryParameter(w.k == AUDIO ? "title" : "document_id", s).appendQueryParameter("canonical", "1").build(); }
    }
    @Override public Uri uncanonicalize(Uri u) {
        if (!"1".equals(u.getQueryParameter("canonical"))) return u;
        What w = new What(u);
        if (!w.item()) return null;
        String k = w.k == AUDIO ? "title" : "document_id", v = u.getQueryParameter(k);
        Uri plain = u.buildUpon().clearQuery().build();
        for (Uri a : new Uri[] { plain, plain.buildUpon().path(u.getPath().substring(0, u.getPath().lastIndexOf('/'))).build() }) try (Cursor c = query(a, new String[] { "_id" }, k + "=?", new String[] { v }, null)) { if (c.getCount() == 1 && c.moveToFirst()) return ContentUris.withAppendedId(plain.buildUpon().path(u.getPath().substring(0, u.getPath().lastIndexOf('/'))).build(), c.getLong(0)); }
        return null;
    }
    @Override public Bundle call(String m, String arg, Bundle x) {
        Bundle b = new Bundle();
        switch (m) {
            case "wait_for_idle": return null;
            case "scan_volume": case "run_idle_maintenance": ix.sync(); flush(); return b;
            case "resolve_playlist_members": { ix.sync(); What w = new What((Uri) x.getParcelable("uri")); SQLiteDatabase d = ix.open(); try { if (item(w, who(), true) != null) ix.work(e -> { e.execSQL("UPDATE files SET _deep=0 WHERE media_type=4 AND _id=" + w.id); return null; }); } finally { ix.done(); } lists(w); flush(); return b; }
            case "scan_file": {
                File f = arg == null ? null : real(arg);
                if (f != null && !Index.outside(f.getPath())) { ix.sync(); if (f.isFile()) ix.again(f.getPath()); flush(); b.putParcelable(Intent.EXTRA_STREAM, f.exists() ? address(f, "external_primary") : null); }
                return b;
            }
            case "get_version": { ix.sync(); b.putString(Intent.EXTRA_TEXT, "1:" + text("SELECT uuid FROM local_metadata")); return b; }
            case "get_generation": { ix.sync(); flush(); b.putLong(Intent.EXTRA_INDEX, Long.parseLong(text("SELECT generation FROM local_metadata"))); return b; }
            case "get_document_uri": { ix.sync(); What w = new What((Uri) x.getParcelable("uri")); String[] it = item(w, who(), false); if (it != null) b.putParcelable("uri", Store.uri(new File(it[0]))); return b; }
            case "get_media_uri": try { b.putParcelable("uri", address(Store.file(android.provider.DocumentsContract.getDocumentId(x.getParcelable("uri"))), "external_primary")); } catch (FileNotFoundException e) { throw new IllegalArgumentException(e.getMessage()); } return b;
            case "create_write_request": case "create_trash_request": case "create_delete_request": case "create_favorite_request": {
                ClipData l = x.getParcelable("clip_data"); ContentValues v = x.getParcelable("content_values");
                for (int i = 0; i < l.getItemCount(); i++) { What w = new What(l.getItemAt(i).getUri()); if (w.k == NONE || w.k > VIDEO || w.id < 0 || w.small) throw new IllegalArgumentException("All requested items must be referenced by specific ID"); }
                if (v != null) for (String k : v.keySet()) if (!(k.equals("is_favorite") && m.equals("create_favorite_request") || k.equals("is_trashed") && m.equals("create_trash_request"))) throw new IllegalArgumentException("Invalid column " + k);
                b.putParcelable("result", Allow.request(getContext(), m, l, v)); return b;
            }
        }
        throw new UnsupportedOperationException("Unsupported call: " + m);
    }
}
