// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.*;
import android.database.*;
import android.database.sqlite.*;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import java.io.*;
import java.util.*;

/** Messages: nothing arrives, and what the app for messages writes stays. One for sms, mms and mms-sms, which share their conversations. */
public final class Texts extends Table {
    static final String SMS = "sms", MMS = "mms", BOTH = "mms-sms";
    private static final Uri ALL = Uri.parse("content://mms-sms/");
    private static final File PARTS = new File("/data/system/parts");
    public Texts() { super("messages"); }
    static final String[] BOX = { "", "inbox", "sent", "draft", "outbox", "failed", "queued" }, BOX2 = { "", "inbox", "sent", "drafts", "outbox" };

    @Override void make(SQLiteDatabase d) {
        d.execSQL("CREATE TABLE sms(_id INTEGER PRIMARY KEY AUTOINCREMENT, thread_id INTEGER, address TEXT, person INTEGER, date INTEGER, date_sent INTEGER DEFAULT 0, protocol INTEGER, read INTEGER DEFAULT 0, status INTEGER DEFAULT -1, type INTEGER, reply_path_present INTEGER, subject TEXT, body TEXT, service_center TEXT, locked INTEGER DEFAULT 0, sub_id INTEGER DEFAULT -1, error_code INTEGER DEFAULT -1, creator TEXT, seen INTEGER DEFAULT 0)");
        d.execSQL("CREATE TABLE pdu(_id INTEGER PRIMARY KEY AUTOINCREMENT, thread_id INTEGER, date INTEGER, date_sent INTEGER DEFAULT 0, msg_box INTEGER, read INTEGER DEFAULT 0, m_id TEXT, sub TEXT, sub_cs INTEGER, ct_t TEXT, ct_l TEXT, exp INTEGER, m_cls TEXT, m_type INTEGER, v INTEGER, m_size INTEGER, pri INTEGER, rr INTEGER, rpt_a INTEGER, resp_st INTEGER, st INTEGER, tr_id TEXT, retr_st INTEGER, retr_txt TEXT, retr_txt_cs INTEGER, read_status INTEGER, ct_cls INTEGER, resp_txt TEXT, d_tm INTEGER, d_rpt INTEGER, locked INTEGER DEFAULT 0, sub_id INTEGER DEFAULT -1, seen INTEGER DEFAULT 0, creator TEXT, text_only INTEGER DEFAULT 0)");
        d.execSQL("CREATE TABLE addr(_id INTEGER PRIMARY KEY AUTOINCREMENT, msg_id INTEGER, contact_id INTEGER, address TEXT, type INTEGER, charset INTEGER)");
        d.execSQL("CREATE TABLE part(_id INTEGER PRIMARY KEY AUTOINCREMENT, mid INTEGER, seq INTEGER DEFAULT 0, ct TEXT, name TEXT, chset INTEGER, cd TEXT, fn TEXT, cid TEXT, cl TEXT, ctt_s INTEGER, ctt_t TEXT, _data TEXT, text TEXT)");
        d.execSQL("CREATE TABLE addresses(_id INTEGER PRIMARY KEY AUTOINCREMENT, address TEXT)");
        d.execSQL("CREATE TABLE threads(_id INTEGER PRIMARY KEY AUTOINCREMENT, date INTEGER DEFAULT 0, message_count INTEGER DEFAULT 0, recipient_ids TEXT, snippet TEXT, snippet_cs INTEGER DEFAULT 0, read INTEGER DEFAULT 1, archived INTEGER DEFAULT 0, type INTEGER DEFAULT 0, error INTEGER DEFAULT 0, has_attachment INTEGER DEFAULT 0)");
        d.execSQL("CREATE INDEX sms_thread ON sms(thread_id)"); d.execSQL("CREATE INDEX pdu_thread ON pdu(thread_id)"); d.execSQL("CREATE INDEX part_of ON part(mid)");
        d.execSQL("CREATE VIEW everything AS SELECT 'sms' AS transport_type, _id, thread_id, address, person, body, date, date AS normalized_date, date_sent, read, type, status, locked, sub_id, error_code, creator, seen, subject, NULL AS sub, NULL AS sub_cs, NULL AS msg_box, NULL AS m_type, NULL AS ct_t, NULL AS d_rpt, NULL AS rr, NULL AS st, NULL AS resp_st, NULL AS retr_st, NULL AS m_id, NULL AS tr_id, NULL AS text_only FROM sms"
            + " UNION ALL SELECT 'mms', _id, thread_id, NULL, NULL, NULL, date, date*1000, date_sent, read, NULL, NULL, locked, sub_id, NULL, creator, seen, NULL, sub, sub_cs, msg_box, m_type, ct_t, d_rpt, rr, st, resp_st, retr_st, m_id, tr_id, text_only FROM pdu");
        d.execSQL("CREATE VIEW latest AS SELECT * FROM everything e WHERE NOT EXISTS(SELECT 1 FROM everything x WHERE x.thread_id=e.thread_id AND (x.normalized_date>e.normalized_date OR x.normalized_date=e.normalized_date AND (x._id>e._id OR x._id=e._id AND x.transport_type>e.transport_type)))");
        d.execSQL("CREATE VIEW talks AS SELECT t._id AS thread_id, t.message_count AS msg_count, t.snippet AS snippet, t.date AS date FROM threads t WHERE EXISTS(SELECT 1 FROM sms WHERE thread_id=t._id)");
    }

    // ---- conversations ----
    private static String same(String n) { if (n.indexOf('@') >= 0) return n.trim().toLowerCase(Locale.ROOT); String x = android.telephony.PhoneNumberUtils.normalizeNumber(n); return x.length() < 3 ? n.trim() : x; }
    private long person(SQLiteDatabase d, String n) {
        try (Cursor c = d.rawQuery("SELECT _id, address FROM addresses", null)) { while (c.moveToNext()) { String a = c.getString(1); if (same(a).equals(same(n)) || n.indexOf('@') < 0 && same(n).length() > 6 && android.telephony.PhoneNumberUtils.compare(a, n)) return c.getLong(0); } }
        ContentValues v = new ContentValues(); v.put("address", n); return d.insertOrThrow("addresses", null, v);
    }
    private long thread(SQLiteDatabase d, Collection<String> to) {
        TreeSet<Long> l = new TreeSet<>();
        for (String n : to) if (!none(n)) l.add(person(d, n));
        if (l.isEmpty()) l.add(person(d, "Unknown sender"));
        StringBuilder s = new StringBuilder(); for (long i : l) s.append(s.length() > 0 ? " " : "").append(i);
        String id = one(d, "SELECT _id FROM threads WHERE recipient_ids=?", s.toString());
        if (id != null) return Long.parseLong(id);
        ContentValues v = new ContentValues(); v.put("recipient_ids", s.toString()); v.put("type", l.size() > 1 ? 1 : 0); v.put("date", System.currentTimeMillis());
        return d.insertOrThrow("threads", null, v);
    }
    /** What the list of conversations says about these */
    private void sum(SQLiteDatabase d, long[] threads, boolean gone) {
        for (long t : threads) {
            String of = " WHERE thread_id=" + t;
            long n = num(one(d, "SELECT count(*) FROM everything" + of));
            if (n == 0 && gone) { d.delete("threads", "_id=" + t, null); continue; }
            d.execSQL("UPDATE threads SET message_count=" + n + ", read=NOT EXISTS(SELECT 1 FROM everything" + of + " AND read=0), error=(SELECT count(*) FROM sms" + of + " AND type=5), has_attachment=EXISTS(SELECT 1 FROM part p JOIN pdu m ON m._id=p.mid" + of + " AND p.ct NOT IN('text/plain','application/smil'))" + (n == 0 ? "" : ", date=(SELECT max(normalized_date) FROM everything" + of + "), snippet=(SELECT ifnull(body,sub) FROM latest" + of + ")") + " WHERE _id=" + t);
        }
        changed(ALL, Uri.parse("content://sms"), Uri.parse("content://mms"));
    }

    // ---- what a URI means: {view, table, rows} ----
    private static int box(String[] l, String n) { for (int i = 1; i < l.length; i++) if (l[i].equals(n)) return i; return 0; }
    private static String[] what(Uri u) {
        List<String> s = u.getPathSegments();
        String a = seg(s, 0), b = seg(s, 1);
        if (SMS.equals(u.getAuthority())) {
            if (a.isEmpty()) return new String[] { "sms", "sms", null };
            int k = box(BOX, a);
            if (k > 0) return new String[] { "sms", "sms", and("type=" + k, b.isEmpty() ? null : "_id=" + num(b)) };
            if (a.equals("undelivered")) return new String[] { "sms", "sms", "type IN(4,5,6)" };
            if (a.equals("conversations")) return b.isEmpty() ? new String[] { "talks", "sms", null } : new String[] { "sms", "sms", "thread_id=" + num(b) };
            return num(a) >= 0 ? new String[] { "sms", "sms", "_id=" + num(a) } : null;
        }
        if (MMS.equals(u.getAuthority())) {
            if (a.isEmpty()) return new String[] { "pdu", "pdu", null };
            int k = box(BOX2, a);
            if (k > 0) return new String[] { "pdu", "pdu", and("msg_box=" + k, b.isEmpty() ? null : "_id=" + num(b)) };
            if (a.equals("part")) return new String[] { "part", "part", b.isEmpty() ? null : "_id=" + num(b) };
            if (num(a) < 0) return null;
            if (b.equals("part") || b.equals("addr")) return new String[] { b, b, (b.equals("part") ? "mid=" : "msg_id=") + num(a) };
            return new String[] { "pdu", "pdu", "_id=" + num(a) };
        }
        switch (a) {
            case "conversations": return yes(u, "simple") ? new String[] { "threads", "threads", b.isEmpty() ? null : "_id=" + num(b) } : b.isEmpty() ? new String[] { "latest", null, null } : seg(s, 2).equals("recipients") ? new String[] { "threads", "threads", "_id=" + num(b) } : new String[] { "everything", null, "thread_id=" + num(b) };
            case "canonical-address": return new String[] { "addresses", "addresses", "_id=" + num(b) };
            case "canonical-addresses": return new String[] { "addresses", "addresses", null };
            case "undelivered": return new String[] { "everything", null, "type IN(4,5,6) OR msg_box=4" };
            case "draft": return new String[] { "everything", null, "type=3 OR msg_box=3" };
            case "locked": return new String[] { "everything", null, "locked=1" };
            case "complete-conversations": return new String[] { "everything", null, null };
            case "search": return new String[] { "everything", null, "body LIKE '%'||" + str(String.valueOf(u.getQueryParameter("pattern"))) + "||'%'" };
        }
        return null;
    }
    @Override public Cursor query(Uri u, String[] p, String sel, String[] args, String sort) {
        need(false, u);
        if (BOTH.equals(u.getAuthority()) && seg(u.getPathSegments(), 0).equals("threadID")) { MatrixCursor c = new MatrixCursor(new String[] { "_id" }); c.addRow(new Object[] { write(d -> thread(d, u.getQueryParameters("recipient"))) }); return c; }
        String[] w = what(u);
        if (w == null) { if (!seg(u.getPathSegments(), 0).equals("pending")) android.util.Log.i("tinydroid", "messages: " + u); return new MatrixCursor(p == null ? new String[] { "_id" } : p); }
        return ask(u, w[0], w[2] == null ? null : "(" + w[2] + ")", p, sel, args, null, !none(sort) ? sort : w[0].equals("sms") || w[0].equals("pdu") || w[0].equals("talks") ? "date DESC" : w[0].equals("everything") || w[0].equals("latest") ? "normalized_date ASC" : null);
    }
    @Override public String getType(Uri u) { String[] w = what(u); boolean one = w != null && w[2] != null && w[2].contains("_id=") && !w[2].contains("thread_id="); if (w != null && w[0].equals("part") && one) return read(d -> one(d, "SELECT ct FROM part WHERE " + w[2])); return (one ? "vnd.android.cursor.item/" : "vnd.android.cursor.dir/") + (BOTH.equals(u.getAuthority()) ? "vnd.android-dir/mms-sms" : u.getAuthority()); }

    // ---- changes ----
    /** Only the app that somebody has chosen for messages writes them. The others do not hear that nothing happened, as on a phone. */
    private static boolean may() { return android.os.Binder.getCallingUid() < 10000 || Roles.held(Roles.SMS); }
    @Override public Uri insert(Uri u, ContentValues given) {
        // who may not write gets a number that leads nowhere
        if (!may()) return u.buildUpon().appendPath("0").build();
        ContentValues v = own(given);
        List<String> s = u.getPathSegments();
        String a = seg(s, 0), me = Pm.get().app.packageName;
        return write(d -> {
            v.remove("_id");
            if (SMS.equals(u.getAuthority())) {
                int k = box(BOX, a);
                if (k > 0) v.put("type", k); else if (v.getAsInteger("type") == null) v.put("type", 1);
                if (v.getAsLong("date") == null) v.put("date", System.currentTimeMillis());
                if (v.getAsLong("thread_id") == null || v.getAsLong("thread_id") == 0) v.put("thread_id", thread(d, Collections.singleton(v.getAsString("address"))));
                if (v.getAsInteger("type") != 1 && v.getAsInteger("read") == null) v.put("read", 1);
                v.put("creator", me);
                long id = d.insertOrThrow("sms", null, fit(d, "sms", v));
                sum(d, new long[] { v.getAsLong("thread_id") }, false);
                return Uri.parse("content://sms/" + id);
            }
            if (MMS.equals(u.getAuthority())) {
                String[] w = what(u);
                String t = w == null ? "pdu" : w[1];
                if (t.equals("part")) {
                    if (num(a) >= 0) v.put("mid", num(a));
                    long id = d.insertOrThrow("part", null, fit(d, "part", v));
                    String ct = v.getAsString("ct");
                    if (!"text/plain".equals(ct) && !"application/smil".equals(ct)) d.execSQL("UPDATE part SET _data='" + new File(PARTS, "" + id) + "' WHERE _id=" + id);
                    if (v.getAsLong("mid") != null) sum(d, ids(d, "pdu", "thread_id", "_id=" + v.getAsLong("mid"), null), false);
                    return Uri.parse("content://mms/part/" + id);
                }
                if (t.equals("addr")) { v.put("msg_id", num(a)); return Uri.parse("content://mms/addr/" + d.insertOrThrow("addr", null, fit(d, "addr", v))); }
                int k = box(BOX2, a);
                if (k > 0) v.put("msg_box", k); else if (v.getAsInteger("msg_box") == null) v.put("msg_box", 1);
                if (v.getAsLong("date") == null) v.put("date", System.currentTimeMillis() / 1000);
                if (v.getAsLong("thread_id") == null) v.put("thread_id", thread(d, Collections.singleton(null)));
                v.put("creator", me);
                long id = d.insertOrThrow("pdu", null, fit(d, "pdu", v));
                sum(d, new long[] { v.getAsLong("thread_id") }, false);
                return Uri.parse("content://mms/" + (k > 0 ? a + "/" : "") + id);
            }
            throw new UnsupportedOperationException("MmsSmsProvider does not support deletes, inserts, or updates for this URI." + u);
        });
    }
    @Override public int update(Uri u, ContentValues given, String sel, String[] args) {
        String[] w = may() ? what(u) : null;
        if (w == null || given == null) return 0;
        return write(d -> {
            // of all conversations at once only this can change
            if (w[0].equals("latest")) { if (!given.containsKey("archived")) return 0; ContentValues x = new ContentValues(); x.put("archived", own(given).getAsInteger("archived")); int n = d.update("threads", x, sel, args); if (n > 0) changed(ALL); return n; }
            if (w[1] == null) { int n = 0; for (String t : new String[] { "sms", "pdu" }) { ContentValues x = fit(d, t, given); x.remove("_id"); if (x.size() > 0) n += d.update(t, x, and(w[2], sel), args); } sum(d, ids(d, "threads", "_id", w[2] != null && w[2].startsWith("thread_id=") ? w[2].substring(6) : null, null), false); return n; }
            long[] l = ids(d, w[0].equals("talks") ? "sms" : w[0], "_id", and(w[2], sel), args);
            ContentValues x = fit(d, w[1], given); x.remove("_id");
            if (l.length == 0 || x.size() == 0) return 0;
            boolean m = w[1].equals("sms") || w[1].equals("pdu");
            long[] was = m ? ids(d, w[1], "thread_id", "_id IN " + in(l), null) : null;
            d.update(w[1], x, "_id IN " + in(l), null);
            if (m) { if (x.containsKey("thread_id")) sum(d, was, true); sum(d, ids(d, w[1], "thread_id", "_id IN " + in(l), null), false); } else changed(ALL);
            return l.length;
        });
    }
    private static void parts(SQLiteDatabase d, String where) {
        try (Cursor c = d.rawQuery("SELECT _id FROM part WHERE _data IS NOT NULL AND " + where, null)) { while (c.moveToNext()) new File(PARTS, c.getString(0)).delete(); }
        d.delete("part", where, null);
    }
    private static void wipe(SQLiteDatabase d, String table, long[] l) { if (table.equals("pdu")) { parts(d, "mid IN " + in(l)); d.delete("addr", "msg_id IN " + in(l), null); } if (table.equals("part")) parts(d, "_id IN " + in(l)); else d.delete(table, "_id IN " + in(l), null); }
    @Override public int delete(Uri u, String sel, String[] args) {
        if (!may()) return 0;
        String a = seg(u.getPathSegments(), 0), b = seg(u.getPathSegments(), 1);
        if (BOTH.equals(u.getAuthority()) && a.equals("conversations")) return write(d -> {
            if (b.equals("obsolete")) return d.delete("threads", "NOT EXISTS(SELECT 1 FROM everything WHERE thread_id=threads._id)", null);
            String of = b.isEmpty() ? null : "thread_id=" + num(b); int n = 0;
            long[] t = ids(d, "everything", "thread_id", of, null);
            for (String x : new String[] { "sms", "pdu" }) { ContentValues v = new ContentValues(); long[] l = ids(d, "everything", "_id", and("transport_type='" + (x.equals("sms") ? "sms" : "mms") + "'", and(of, sel)), args); wipe(d, x, l); n += l.length; }
            sum(d, b.isEmpty() ? t : new long[] { num(b) }, true);
            return n;
        });
        String[] w = what(u);
        if (w == null || w[1] == null || w[1].equals("addresses")) return 0;
        return write(d -> {
            long[] l = ids(d, w[0].equals("talks") ? "sms" : w[0], "_id", and(w[2], sel), args);
            if (l.length == 0) return 0;
            long[] t = w[1].equals("sms") || w[1].equals("pdu") ? ids(d, w[1], "thread_id", "_id IN " + in(l), null) : new long[0];
            wipe(d, w[1], l);
            sum(d, t, true);
            return l.length;
        });
    }
    @Override public ParcelFileDescriptor openFile(Uri u, String mode) throws FileNotFoundException {
        need(false, u);
        if (!mode.equals("r") && !may()) throw new SecurityException("Only the default SMS app can write to " + u);
        String[] w = what(u);
        // its number says which file it is: what stands in _data an app may have written
        String f = w == null || !w[0].equals("part") ? null : read(d -> one(d, "SELECT _id FROM part WHERE _data IS NOT NULL AND " + w[2]));
        if (f == null) throw new FileNotFoundException("No file at " + u);
        PARTS.mkdirs();
        return ParcelFileDescriptor.open(new File(PARTS, f), ParcelFileDescriptor.parseMode(mode));
    }
}
