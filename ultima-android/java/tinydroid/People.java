// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.*;
import android.content.res.AssetFileDescriptor;
import android.database.*;
import android.database.sqlite.*;
import android.graphics.*;
import android.net.Uri;
import android.os.*;
import android.telephony.PhoneNumberUtils;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;

/** Contacts: nobody at first, then those that apps write down. Every raw contact is a contact of its own until an app joins some. */
public final class People extends Table {
    static final String AUTH = "com.android.contacts";
    private static final Uri ALL = Uri.parse("content://" + AUTH);
    private static final File FACES = new File("/data/system/faces");
    private static final String CUR = "vnd.android.cursor.item/", NAME = CUR + "name", PHONE = CUR + "phone_v2", MAIL = CUR + "email_v2", POST = CUR + "postal-address_v2", PHOTO = CUR + "photo", GROUP = CUR + "group_membership", ORG = CUR + "organization", NICK = CUR + "nickname", NOTE = CUR + "note", WEB = CUR + "website", DAY = CUR + "contact_event";
    public People() { super("contacts"); }

    /** What somebody has picked for the app: it may read that, and what belongs to it. */
    private static final ArrayList<String> given = new ArrayList<>();
    static void give(Uri u) { synchronized (given) { given.add(u.getPath()); if (u.getPath().startsWith("/contacts/lookup/")) given.add("/contacts/" + u.getLastPathSegment()); } }
    @Override void need(boolean write, Uri u) {
        String p = String.valueOf(u.getPath());
        if (!write) synchronized (given) { for (String g : given) if (p.equals(g) || p.startsWith(g + "/")) return; }
        super.need(write, u);
    }

    // ---- tables ----
    private static final String ACC = "account_name TEXT, account_type TEXT, data_set TEXT, sourceid TEXT, version INTEGER NOT NULL DEFAULT 1, dirty INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0, sync1 TEXT, sync2 TEXT, sync3 TEXT, sync4 TEXT";
    /** What a contact takes over from one of its raw contacts, and then what it has of its own */
    private static final String NAMES = "display_name,display_name_alt,display_name_source,phonetic_name,phonetic_name_style,sort_key,sort_key_alt,phonebook_label,phonebook_label_alt,phonebook_bucket,phonebook_bucket_alt";
    private static final String FACE = "CASE WHEN c.photo_file_id IS NOT NULL THEN 'content://com.android.contacts/display_photo/'||c.photo_file_id WHEN c.photo_id IS NOT NULL THEN 'content://com.android.contacts/contacts/'||c._id||'/photo' END AS photo_uri, CASE WHEN c.photo_id IS NOT NULL THEN 'content://com.android.contacts/contacts/'||c._id||'/photo' END AS photo_thumb_uri";
    private static final String KNOWN = "c.lookup AS lookup, c.photo_id AS photo_id, c.photo_file_id AS photo_file_id, " + FACE + ", c.has_phone_number AS has_phone_number, c.name_raw_contact_id AS name_raw_contact_id, c.contact_last_updated_timestamp AS contact_last_updated_timestamp, c.starred AS starred, c.pinned AS pinned, c.custom_ringtone AS custom_ringtone, c.send_to_voicemail AS send_to_voicemail, c.times_contacted AS times_contacted, c.last_time_contacted AS last_time_contacted, CAST(1 AS INTEGER) AS in_visible_group, CAST(1 AS INTEGER) AS in_default_directory, CAST(0 AS INTEGER) AS is_user_profile";
    private static String pre(String t, String list) { return t + "." + list.replace(",", "," + t + "."); }
    private static String data() { StringBuilder s = new StringBuilder(); for (int i = 1; i <= 15; i++) s.append(",d.data").append(i).append(" AS data").append(i); for (int i = 1; i <= 4; i++) s.append(",d.data_sync").append(i).append(" AS data_sync").append(i); return s.toString(); }
    @Override void make(SQLiteDatabase d) {
        d.execSQL("CREATE TABLE raw_contacts(_id INTEGER PRIMARY KEY AUTOINCREMENT, contact_id INTEGER, " + ACC + ", backup_id TEXT, raw_contact_is_read_only INTEGER NOT NULL DEFAULT 0, raw_contact_is_user_profile INTEGER NOT NULL DEFAULT 0, aggregation_mode INTEGER NOT NULL DEFAULT 0, starred INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0, custom_ringtone TEXT, send_to_voicemail INTEGER DEFAULT 0, times_contacted INTEGER DEFAULT 0, last_time_contacted INTEGER DEFAULT 0,"
            + "display_name TEXT, display_name_alt TEXT, display_name_source INTEGER NOT NULL DEFAULT 0, phonetic_name TEXT, phonetic_name_style TEXT DEFAULT '0', sort_key TEXT COLLATE PHONEBOOK, sort_key_alt TEXT COLLATE PHONEBOOK, phonebook_label TEXT, phonebook_label_alt TEXT, phonebook_bucket INTEGER, phonebook_bucket_alt INTEGER)");
        d.execSQL("CREATE TABLE contacts(_id INTEGER PRIMARY KEY AUTOINCREMENT, lookup TEXT, name_raw_contact_id INTEGER, photo_id INTEGER, photo_file_id INTEGER, has_phone_number INTEGER NOT NULL DEFAULT 0, contact_last_updated_timestamp INTEGER, starred INTEGER NOT NULL DEFAULT 0, pinned INTEGER NOT NULL DEFAULT 0, custom_ringtone TEXT, send_to_voicemail INTEGER NOT NULL DEFAULT 0, times_contacted INTEGER NOT NULL DEFAULT 0, last_time_contacted INTEGER NOT NULL DEFAULT 0)");
        StringBuilder q = new StringBuilder("CREATE TABLE data(_id INTEGER PRIMARY KEY AUTOINCREMENT, raw_contact_id INTEGER NOT NULL, mimetype TEXT NOT NULL, res_package TEXT, is_read_only INTEGER NOT NULL DEFAULT 0, is_primary INTEGER NOT NULL DEFAULT 0, is_super_primary INTEGER NOT NULL DEFAULT 0, data_version INTEGER NOT NULL DEFAULT 0, carrier_presence INTEGER NOT NULL DEFAULT 0, preferred_phone_account_component_name TEXT, preferred_phone_account_id TEXT");
        for (int i = 1; i <= 15; i++) q.append(", data").append(i).append(i == 15 ? " BLOB" : " TEXT");
        for (int i = 1; i <= 4; i++) q.append(", data_sync").append(i).append(" TEXT");
        d.execSQL(q.append(')').toString());
        d.execSQL("CREATE INDEX data_raw ON data(raw_contact_id)"); d.execSQL("CREATE INDEX raw_contact ON raw_contacts(contact_id)");
        d.execSQL("CREATE TABLE groups(_id INTEGER PRIMARY KEY AUTOINCREMENT, " + ACC + ", title TEXT, title_res INTEGER, res_package TEXT, notes TEXT, system_id TEXT, group_visible INTEGER NOT NULL DEFAULT 0, should_sync INTEGER NOT NULL DEFAULT 1, auto_add INTEGER NOT NULL DEFAULT 0, favorites INTEGER NOT NULL DEFAULT 0, group_is_read_only INTEGER NOT NULL DEFAULT 0)");
        d.execSQL("CREATE TABLE settings(account_name TEXT, account_type TEXT, data_set TEXT, ungrouped_visible INTEGER NOT NULL DEFAULT 0, should_sync INTEGER NOT NULL DEFAULT 1, any_unsynced INTEGER DEFAULT 0, UNIQUE(account_name, account_type, data_set) ON CONFLICT REPLACE)");
        d.execSQL("CREATE TABLE syncstate(_id INTEGER PRIMARY KEY, account_name TEXT NOT NULL, account_type TEXT NOT NULL, data TEXT, UNIQUE(account_name, account_type) ON CONFLICT REPLACE)");
        d.execSQL("CREATE TABLE exceptions(_id INTEGER PRIMARY KEY AUTOINCREMENT, type INTEGER, raw_contact_id1 INTEGER, raw_contact_id2 INTEGER, UNIQUE(raw_contact_id1, raw_contact_id2) ON CONFLICT REPLACE)");
        d.execSQL("CREATE TABLE gone(contact_id INTEGER PRIMARY KEY, contact_deleted_timestamp INTEGER)");
        String raw = "r.account_name AS account_name, r.account_type AS account_type, r.data_set AS data_set, r.account_type||CASE WHEN r.data_set IS NULL THEN '' ELSE '/'||r.data_set END AS account_type_and_data_set, r.sourceid AS sourceid, r.backup_id AS backup_id, r.version AS version, r.dirty AS dirty, r.sync1 AS sync1, r.sync2 AS sync2, r.sync3 AS sync3, r.sync4 AS sync4, r.raw_contact_is_read_only AS raw_contact_is_read_only, r.raw_contact_is_user_profile AS raw_contact_is_user_profile";
        String row = "d.mimetype AS mimetype, d.res_package AS res_package, d.is_read_only AS is_read_only, d.is_primary AS is_primary, d.is_super_primary AS is_super_primary, d.data_version AS data_version, d.carrier_presence AS carrier_presence, d.preferred_phone_account_component_name AS preferred_phone_account_component_name, d.preferred_phone_account_id AS preferred_phone_account_id" + data() + ", g.sourceid AS group_sourceid";
        String group = " LEFT JOIN groups g ON d.mimetype='" + GROUP + "' AND g._id=d.data1";
        String names = pre("n", NAMES);
        d.execSQL("CREATE VIEW view_contacts AS SELECT c._id AS _id, " + names + ", " + KNOWN + " FROM contacts c JOIN raw_contacts n ON n._id=c.name_raw_contact_id");
        d.execSQL("CREATE VIEW view_raw_contacts AS SELECT r._id AS _id, r.contact_id AS contact_id, r.deleted AS deleted, r.aggregation_mode AS aggregation_mode, r.starred AS starred, r.pinned AS pinned, r.custom_ringtone AS custom_ringtone, r.send_to_voicemail AS send_to_voicemail, r.times_contacted AS times_contacted, r.last_time_contacted AS last_time_contacted, " + raw + ", " + pre("r", NAMES) + " FROM raw_contacts r");
        d.execSQL("CREATE VIEW view_data AS SELECT d._id AS _id, d._id AS data_id, d.raw_contact_id AS raw_contact_id, r.contact_id AS contact_id, " + raw + ", " + row + ", CAST(0 AS INTEGER) AS times_used, CAST(0 AS INTEGER) AS last_time_used, " + names + ", " + KNOWN + " FROM data d JOIN raw_contacts r ON r._id=d.raw_contact_id JOIN contacts c ON c._id=r.contact_id JOIN raw_contacts n ON n._id=c.name_raw_contact_id" + group);
        d.execSQL("CREATE VIEW view_entities AS SELECT c._id AS _id, c._id AS contact_id, r._id AS raw_contact_id, d._id AS data_id, r.deleted AS deleted, " + raw + ", " + row + ", " + names + ", " + KNOWN + " FROM contacts c JOIN raw_contacts r ON r.contact_id=c._id JOIN raw_contacts n ON n._id=c.name_raw_contact_id LEFT JOIN data d ON d.raw_contact_id=r._id" + group);
        d.execSQL("CREATE VIEW view_raw_entities AS SELECT r._id AS _id, r._id AS raw_contact_id, r.contact_id AS contact_id, d._id AS data_id, r.deleted AS deleted, r.starred AS starred, " + raw + ", " + row + ", " + pre("r", NAMES) + " FROM raw_contacts r LEFT JOIN data d ON d.raw_contact_id=r._id" + group);
        d.execSQL("CREATE VIEW view_numbers AS SELECT c._id AS _id, c._id AS contact_id, d._id AS data_id, d.data1 AS number, d.data2 AS type, d.data3 AS label, d.data4 AS normalized_number, d.is_super_primary AS is_super_primary, " + names + ", " + KNOWN + " FROM data d JOIN raw_contacts r ON r._id=d.raw_contact_id JOIN contacts c ON c._id=r.contact_id JOIN raw_contacts n ON n._id=c.name_raw_contact_id WHERE d.mimetype='" + PHONE + "'");
        d.execSQL("CREATE VIEW view_groups AS SELECT g.*, g.account_type||CASE WHEN g.data_set IS NULL THEN '' ELSE '/'||g.data_set END AS account_type_and_data_set, (SELECT COUNT(DISTINCT r.contact_id) FROM data d JOIN raw_contacts r ON r._id=d.raw_contact_id WHERE d.mimetype='" + GROUP + "' AND d.data1=g._id) AS summ_count, (SELECT COUNT(DISTINCT c._id) FROM data d JOIN raw_contacts r ON r._id=d.raw_contact_id JOIN contacts c ON c._id=r.contact_id WHERE d.mimetype='" + GROUP + "' AND d.data1=g._id AND c.has_phone_number=1) AS summ_phones, CAST(0 AS INTEGER) AS group_count_newly_added FROM groups g");
        d.execSQL("CREATE VIEW view_exceptions AS SELECT * FROM exceptions");
        d.execSQL("CREATE VIEW view_gone AS SELECT * FROM gone");
    }

    // ---- what a URI means ----
    /** Contacts whose words begin like this, or that have such a number or address */
    private static String like(String f) {
        String q = f.trim();
        if (q.isEmpty()) return "0";
        String n = PhoneNumberUtils.normalizeNumber(q), w = "'%'||" + str(q) + "||'%'";
        StringBuilder a = new StringBuilder();
        for (String t : q.split("\\s+")) a.append(a.length() > 0 ? " AND " : "").append("(' '||display_name) LIKE '% '||").append(str(t)).append("||'%'");
        return "((" + a + ") OR contact_id IN (SELECT contact_id FROM view_data WHERE mimetype IN('" + MAIL + "','" + NICK + "','" + ORG + "') AND data1 LIKE " + w + (n.length() > 0 && n.length() * 2 >= q.length() ? " OR mimetype='" + PHONE + "' AND (replace(replace(replace(replace(data1,' ',''),'-',''),'(',''),')','') LIKE '%" + n + "%' OR data4 LIKE '%" + n + "%')" : "") + "))";
    }
    private static final class What { String of, where, group; String one; What(String of, String where) { this.of = of; this.where = where; } }
    /** contacts/7 or contacts/lookup/KEY(/7): the contact, and in at[0] what comes after it */
    private static String contact(List<String> s, int[] at) {
        if (!seg(s, 1).equals("lookup")) { at[0] = 2; return "" + num(seg(s, 1)); }
        long id = num(seg(s, 3));
        at[0] = id >= 0 ? 4 : 3;
        String k = "(SELECT _id FROM contacts WHERE lookup=" + str(seg(s, 2)) + ")";
        return id >= 0 ? "ifnull(" + k + "," + id + ")" : k;
    }
    private static What what(Uri u) {
        List<String> s = u.getPathSegments();
        String a = seg(s, 0), b = seg(s, 1), c = seg(s, 2);
        long id = num(b);
        switch (a) {
            case "contacts": case "contacts_corp": {
                if (b.isEmpty()) return new What("view_contacts", null);
                if (b.equals("filter") || b.equals("strequent") && c.equals("filter")) return new What("view_contacts", (b.equals("filter") ? "" : "starred=1 AND ") + like(b.equals("filter") ? c : seg(s, 3)).replace("contact_id IN (", "_id IN ("));
                if (b.equals("strequent")) return new What("view_contacts", "starred=1");
                if (b.equals("frequent")) return new What("view_contacts", "0");
                if (b.equals("group")) return new What("view_contacts", "_id IN (SELECT contact_id FROM view_data WHERE mimetype='" + GROUP + "' AND data1 IN (SELECT _id FROM groups WHERE title=" + str(c) + "))");
                int[] at = new int[1];
                String k = contact(s, at), z = seg(s, at[0]);
                if (z.equals("data")) return new What("view_data", "contact_id=" + k);
                if (z.equals("entities")) return new What("view_entities", "contact_id=" + k);
                if (z.equals("photo")) return new What("view_data", "_id=(SELECT photo_id FROM contacts WHERE _id=" + k + ")");
                What w = new What("view_contacts", "_id=" + k); w.one = k; return w;
            }
            case "raw_contacts":
                if (c.equals("data")) return new What("view_data", "raw_contact_id=" + id);
                if (c.equals("entity")) return new What("view_raw_entities", "_id=" + id);
                return new What("view_raw_contacts", b.isEmpty() ? null : "_id=" + id);
            case "raw_contact_entities": return new What("view_raw_entities", null);
            case "data": {
                if (b.isEmpty()) return new What("view_data", null);
                String m = b.startsWith("phones") ? "mimetype='" + PHONE + "'" : b.startsWith("emails") ? "mimetype='" + MAIL + "'" : b.equals("postals") ? "mimetype='" + POST + "'" : b.startsWith("callables") ? "mimetype IN('" + PHONE + "','" + CUR + "sip_address')" : b.startsWith("contactables") ? "mimetype IN('" + PHONE + "','" + MAIL + "')" : null;
                if (m == null) return new What("view_data", "_id=" + id);
                if (c.equals("filter")) return new What("view_data", m + " AND " + like(seg(s, 3)));
                if (c.equals("lookup")) return new What("view_data", m + " AND data1=" + str(seg(s, 3)) + " COLLATE NOCASE");
                return new What("view_data", num(c) >= 0 ? m + " AND _id=" + num(c) : m);
            }
            case "phone_lookup": case "phone_lookup_enterprise": return new What("view_numbers", null);
            case "groups": return new What("view_groups", b.isEmpty() ? null : "_id=" + id);
            case "groups_summary": return new What("view_groups", "deleted=0");
            case "settings": return new What("settings", null);
            case "syncstate": return new What("syncstate", b.isEmpty() ? null : "_id=" + id);
            case "aggregation_exceptions": return new What("view_exceptions", null);
            case "deleted_contacts": return new What("view_gone", b.isEmpty() ? null : "contact_id=" + id);
        }
        return null;
    }
    /** The account can be a part of the address. */
    private static String account(Uri u) {
        String n = u.getQueryParameter("account_name"), t = u.getQueryParameter("account_type"), s = u.getQueryParameter("data_set");
        return none(n) || none(t) ? null : "account_name=" + str(n) + " AND account_type=" + str(t) + (s == null ? "" : " AND data_set=" + str(s));
    }
    private static MatrixCursor rows(String[] p, String[] cols, Object... v) {
        MatrixCursor c = new MatrixCursor(p == null ? cols : p);
        for (int i = 0; i < v.length; i += cols.length) { MatrixCursor.RowBuilder r = c.newRow(); for (int k = 0; k < cols.length; k++) r.add(cols[k], v[i + k]); }
        return c;
    }
    @Override public Cursor query(Uri u, String[] p, String sel, String[] args, String sort) {
        need(false, u);
        List<String> s = u.getPathSegments();
        switch (seg(s, 0)) {
            case "directories": case "directories_enterprise": {
                String[] cols = { "_id", "packageName", "typeResourceId", "displayName", "authority", "accountType", "accountName", "exportSupport", "shortcutSupport", "photoSupport" };
                Object[] all = { 0L, "com.android.providers.contacts", 0, null, AUTH, null, null, 0, 2, 3, 1L, "com.android.providers.contacts", 0, null, AUTH, null, null, 0, 2, 3 };
                long i = num(seg(s, 1));
                return rows(p, cols, i < 0 ? all : i < 2 ? Arrays.copyOfRange(all, (int) i * 10, (int) i * 10 + 10) : new Object[0]);
            }
            case "provider_status": return rows(p, new String[] { "status", "data1" }, read(d -> num(one(d, "SELECT count(*) FROM contacts"))) == 0 ? 2 : 0, null);
            case "photo_dimensions": return rows(p, new String[] { "display_max_dim", "thumbnail_max_dim" }, BIG, SMALL);
            // the owner of the device has not said who that is
            case "profile": return ask(u, "view_contacts", "0", p, null, null, null, null);
        }
        What w = what(u);
        if (w == null) { android.util.Log.i("tinydroid", "contacts: " + u); return rows(p, new String[] { "_id" }); }
        String dir = u.getQueryParameter("directory"), where = w.where;
        if (dir != null && num(dir) > 1) return rows(p, new String[] { "_id" });
        if (seg(s, 0).startsWith("phone_lookup")) where = "data_id IN " + in(same(seg(s, 1)));
        if (!w.of.equals("view_contacts") && !w.of.equals("view_numbers") && account(u) != null) where = and(where, account(u));
        if (w.of.equals("view_data") && yes(u, "for_export_only")) where = and(where, "is_read_only=0");
        return ask(u, w.of, where, p, sel, args, w.of.equals("view_data") && yes(u, "remove_duplicate_entries") ? "contact_id, mimetype, data1" : null, none(sort) && seg(s, 1).equals("strequent") ? "display_name COLLATE LOCALIZED" : sort);
    }
    /** Rows with a number that could be the same one, the best ones first */
    private long[] same(String n) {
        if (none(n)) return new long[0];
        return read(d -> {
            ArrayList<Long> l = new ArrayList<>(), exact = new ArrayList<>();
            try (Cursor c = d.rawQuery("SELECT _id, data1, data4 FROM data WHERE mimetype='" + PHONE + "'", null)) { while (c.moveToNext()) if (n.equals(c.getString(1)) || n.equals(c.getString(2))) exact.add(c.getLong(0)); else if (c.getString(1) != null && PhoneNumberUtils.compare(n, c.getString(1))) l.add(c.getLong(0)); }
            if (!exact.isEmpty()) l = exact;
            long[] r = new long[l.size()]; for (int i = 0; i < r.length; i++) r[i] = l.get(i); return r;
        });
    }
    @Override public String getType(Uri u) {
        List<String> s = u.getPathSegments();
        String a = seg(s, 0), b = seg(s, 1), dir = "vnd.android.cursor.dir/";
        switch (a) {
            case "contacts": if (b.equals("as_vcard") || b.equals("as_multi_vcard")) return "text/x-vcard"; int[] at = new int[1]; if (b.isEmpty() || b.equals("filter") || b.equals("strequent") || b.equals("group")) return dir + "contact"; contact(s, at); return seg(s, at[0]).endsWith("photo") ? "image/jpeg" : seg(s, at[0]).isEmpty() ? CUR + "contact" : dir + "contact_entity";
            case "raw_contacts": return (b.isEmpty() ? dir : CUR) + "raw_contact";
            case "data": if (num(b) >= 0) return read(d -> one(d, "SELECT mimetype FROM data WHERE _id=" + num(b))); return dir + (b.equals("phones") ? "phone_v2" : b.equals("emails") ? "email_v2" : b.equals("postals") ? "postal-address_v2" : "data");
            case "phone_lookup": return dir + "phone_lookup";
            case "groups": return (b.isEmpty() ? dir : CUR) + "group";
            case "display_photo": return "image/jpeg";
            case "directories": return (b.isEmpty() ? dir : CUR) + "contact_directory";
        }
        return null;
    }

    // ---- names ----
    private static final String[] PARTS = { "data4", "data2", "data5", "data3", "data6" };
    /** A whole name and its parts: whichever is missing comes from the other. */
    private static void name(ContentValues v, ContentValues old) {
        boolean parts = false;
        for (String k : PARTS) parts |= v.containsKey(k);
        if (!parts && v.containsKey("data1")) {
            for (String k : PARTS) v.putNull(k);
            String n = v.getAsString("data1");
            if (none(n)) return;
            String[] w = n.trim().split("\\s+");
            v.put("data2", w[0]);
            if (w.length > 1) v.put("data3", w[w.length - 1]);
            if (w.length > 2) v.put("data5", String.join(" ", Arrays.copyOfRange(w, 1, w.length - 1)));
        } else if (parts && none(v.getAsString("data1"))) {
            StringBuilder s = new StringBuilder();
            for (String k : PARTS) { String x = v.containsKey(k) ? v.getAsString(k) : old == null ? null : old.getAsString(k); if (!none(x)) s.append(s.length() == 0 ? "" : k.equals("data6") ? ", " : " ").append(x.trim()); }
            v.put("data1", s.length() == 0 ? null : s.toString());
        }
    }
    private static String label(String n) { if (none(n)) return ""; int c = Character.toUpperCase(n.trim().codePointAt(0)); return Character.isLetter(c) ? new String(Character.toChars(c)) : "#"; }
    /** What a raw contact is called: by its name, or else by the first other thing that is known */
    private void call(SQLiteDatabase d, long raw) {
        String n = null, alt = null, sound = null; int by = 0;
        try (Cursor c = d.rawQuery("SELECT mimetype, data1, data2, data3, data4, data7, data8, data9 FROM data WHERE raw_contact_id=" + raw + " ORDER BY is_super_primary DESC, is_primary DESC, _id", null)) {
            while (c.moveToNext()) {
                String m = c.getString(0), x = c.getString(1);
                int k = m.equals(NAME) ? 40 : m.equals(NICK) ? 35 : m.equals(ORG) ? 30 : m.equals(PHONE) ? 20 : m.equals(MAIL) ? 10 : 0;
                if (m.equals(ORG) && none(x)) x = c.getString(4);
                if (m.equals(NAME)) { StringBuilder s = new StringBuilder(); for (int i : new int[] { 7, 6, 5 }) if (!none(c.getString(i))) s.append(s.length() > 0 ? " " : "").append(c.getString(i).trim()); if (s.length() > 0) sound = s.toString(); if (none(x)) { x = sound; k = 37; } }
                if (k <= by || none(x)) continue;
                n = x; by = k; alt = x;
                if (k == 40 && !none(c.getString(3)) && x.endsWith(c.getString(3)) && x.length() > c.getString(3).length()) alt = c.getString(3) + ", " + x.substring(0, x.length() - c.getString(3).length()).trim();
            }
        }
        ContentValues v = new ContentValues();
        v.put("display_name", n); v.put("display_name_alt", alt); v.put("display_name_source", by); v.put("phonetic_name", sound);
        v.put("sort_key", sound != null ? sound : n); v.put("sort_key_alt", sound != null ? sound : alt);
        v.put("phonebook_label", label(sound != null ? sound : n)); v.put("phonebook_label_alt", label(sound != null ? sound : alt));
        for (String k : new String[] { "phonebook_label", "phonebook_label_alt" }) { String l = v.getAsString(k); v.put(k.replace("label", "bucket"), l.isEmpty() || l.equals("#") ? 0 : l.codePointAt(0)); }
        d.update("raw_contacts", v, "_id=" + raw, null);
    }
    /** A contact is what its raw contacts say. Without any it is gone. */
    private void sum(SQLiteDatabase d, long id) {
        String mine = "contact_id=" + id + " AND deleted=0", raw = one(d, "SELECT _id FROM raw_contacts WHERE " + mine + " ORDER BY display_name_source DESC, _id LIMIT 1");
        if (raw == null) {
            if (d.delete("contacts", "_id=" + id, null) > 0) { ContentValues g = new ContentValues(); g.put("contact_id", id); g.put("contact_deleted_timestamp", System.currentTimeMillis()); d.insertWithOnConflict("gone", null, g, SQLiteDatabase.CONFLICT_REPLACE); }
            return;
        }
        String rows = "FROM data WHERE raw_contact_id IN (SELECT _id FROM raw_contacts WHERE " + mine + ") AND mimetype=";
        String photo = "SELECT %s " + rows + "'" + PHOTO + "' AND (data15 IS NOT NULL OR data14 IS NOT NULL) ORDER BY is_super_primary DESC, is_primary DESC, _id LIMIT 1";
        StringBuilder q = new StringBuilder("UPDATE contacts SET name_raw_contact_id=" + raw + ", photo_id=(" + String.format(photo, "_id") + "), photo_file_id=(" + String.format(photo, "data14") + "), has_phone_number=EXISTS(SELECT 1 " + rows + "'" + PHONE + "'), contact_last_updated_timestamp=" + System.currentTimeMillis());
        for (String k : new String[] { "starred", "pinned", "times_contacted", "last_time_contacted", "custom_ringtone" }) q.append(", ").append(k).append("=(SELECT max(").append(k).append(") FROM raw_contacts WHERE ").append(mine).append(')');
        d.execSQL(q.append(", send_to_voicemail=ifnull((SELECT min(send_to_voicemail) FROM raw_contacts WHERE ").append(mine).append("),0) WHERE _id=").append(id).toString());
    }
    /** Many rows at once: what they change is worked out after the last one. */
    private HashSet<Long> later;
    @Override public int bulkInsert(Uri u, ContentValues[] v) {
        return write(d -> {
            HashSet<Long> was = later;
            later = new HashSet<>();
            try { super.bulkInsert(u, v); } finally { HashSet<Long> l = later; later = was; long[] r = new long[l.size()]; int i = 0; for (long x : l) r[i++] = x; touch(d, u, r, true); }
            return v.length;
        });
    }
    /** Something about these raw contacts is new. */
    private void touch(SQLiteDatabase d, Uri u, long[] raws, boolean names) {
        if (raws.length == 0) return;
        // a transaction belongs to one thread at a time
        if (later != null) { for (long r : raws) later.add(r); return; }
        for (long r : raws) if (names) call(d, r);
        d.execSQL("UPDATE raw_contacts SET version=version+1" + (yes(u, "caller_is_syncadapter") ? "" : ", dirty=1") + " WHERE _id IN " + in(raws));
        for (long c : ids(d, "raw_contacts", "contact_id", "contact_id IS NOT NULL AND _id IN " + in(raws), null)) sum(d, c);
        changed(ALL);
    }

    // ---- changes ----
    /** Numbers, names and pictures are kept the way they are looked for later. */
    private void tidy(SQLiteDatabase d, String mime, long raw, ContentValues v, ContentValues old) {
        if (NAME.equals(mime)) name(v, old);
        if (PHONE.equals(mime) && v.containsKey("data1") && !v.containsKey("data4")) v.put("data4", none(v.getAsString("data1")) ? null : PhoneNumberUtils.formatNumberToE164(v.getAsString("data1"), Locale.getDefault().getCountry()));
        if (GROUP.equals(mime) && v.containsKey("group_sourceid") && !v.containsKey("data1")) v.put("data1", one(d, "SELECT g._id FROM groups g JOIN raw_contacts r ON r._id=" + raw + " AND r.account_name IS g.account_name AND r.account_type IS g.account_type WHERE g.sourceid=?", v.getAsString("group_sourceid")));
        if (PHOTO.equals(mime) && v.get("data15") instanceof byte[]) { byte[] b = v.getAsByteArray("data15"); if (b.length > 40000) face(v, b); else if (!v.containsKey("data14")) v.putNull("data14"); }
    }
    private static final int BIG = 720, SMALL = 96;
    private static byte[] small(Bitmap b, int side) { float k = Math.min(1, (float) side / Math.max(b.getWidth(), b.getHeight())); Bitmap s = k == 1 ? b : Bitmap.createScaledBitmap(b, Math.max(1, Math.round(b.getWidth() * k)), Math.max(1, Math.round(b.getHeight() * k)), true); ByteArrayOutputStream o = new ByteArrayOutputStream(); s.compress(Bitmap.CompressFormat.JPEG, 90, o); return o.toByteArray(); }
    /** A big picture is a file, and only a small one is in the table. */
    private static void face(ContentValues v, byte[] b) {
        BitmapFactory.Options o = new BitmapFactory.Options(); o.inJustDecodeBounds = true;
        BitmapFactory.decodeByteArray(b, 0, b.length, o);
        o.inJustDecodeBounds = false; o.inSampleSize = 1;
        while (Math.max(o.outWidth, o.outHeight) / (o.inSampleSize * 2) >= BIG) o.inSampleSize *= 2;
        Bitmap p = o.outWidth <= 0 ? null : BitmapFactory.decodeByteArray(b, 0, b.length, o);
        if (p == null) { v.putNull("data15"); v.putNull("data14"); return; }
        FACES.mkdirs();
        long id = System.currentTimeMillis();
        while (new File(FACES, "" + id).exists()) id++;
        Apps.write(new File(FACES, "" + id), small(p, BIG));
        v.put("data15", small(p, SMALL)); v.put("data14", "" + id);
    }
    /** Pictures that no row knows any more */
    private void sweep(SQLiteDatabase d) {
        String[] l = FACES.list();
        if (l != null) for (String n : l) if (one(d, "SELECT 1 FROM data WHERE data14=? AND mimetype='" + PHOTO + "'", n) == null) new File(FACES, n).delete();
    }
    private void only(SQLiteDatabase d, long id, ContentValues v) {
        Integer s = v.getAsInteger("is_super_primary"), p = v.getAsInteger("is_primary");
        String same = "_id<>" + id + " AND mimetype=(SELECT mimetype FROM data WHERE _id=" + id + ") AND raw_contact_id ", raw = "(SELECT raw_contact_id FROM data WHERE _id=" + id + ")";
        if (p != null && p != 0 || s != null && s != 0) d.execSQL("UPDATE data SET is_primary=0 WHERE " + same + "=" + raw);
        if (s != null && s != 0) { d.execSQL("UPDATE data SET is_super_primary=0 WHERE " + same + "IN (SELECT _id FROM raw_contacts WHERE contact_id=(SELECT contact_id FROM raw_contacts WHERE _id=" + raw + "))"); d.execSQL("UPDATE data SET is_primary=1 WHERE _id=" + id); }
    }
    private static void owner(Uri u, ContentValues v) { for (String k : new String[] { "account_name", "account_type", "data_set" }) if (u.getQueryParameter(k) != null && !v.containsKey(k)) v.put(k, u.getQueryParameter(k)); if (none(v.getAsString("account_name")) != none(v.getAsString("account_type"))) throw new IllegalArgumentException("Must specify both or neither of ACCOUNT_NAME and ACCOUNT_TYPE"); }
    @Override public Uri insert(Uri u, ContentValues given) {
        need(true, u);
        ContentValues v = own(given);
        List<String> s = u.getPathSegments();
        String a = seg(s, 0);
        long under = a.equals("raw_contacts") && seg(s, 2).equals("data") ? num(seg(s, 1)) : -1;
        return write(d -> {
            if (a.equals("data") || under >= 0) {
                if (under >= 0) v.put("raw_contact_id", under);
                Long raw = v.getAsLong("raw_contact_id"); String m = v.getAsString("mimetype");
                if (raw == null) throw new IllegalArgumentException("raw_contact_id is required");
                if (none(m)) throw new IllegalArgumentException("mimetype is required");
                if (one(d, "SELECT 1 FROM raw_contacts WHERE _id=" + raw) == null) throw new IllegalArgumentException("No raw contact " + raw);
                tidy(d, m, raw, v, null);
                long id = d.insertOrThrow("data", null, fit(d, "data", v));
                only(d, id, v);
                touch(d, u, new long[] { raw }, true);
                return ContentUris.withAppendedId(u, id);
            }
            switch (a) {
                case "raw_contacts": {
                    owner(u, v);
                    v.remove("contact_id"); v.remove("_id");
                    ContentValues r = fit(d, "raw_contacts", v);
                    if (!yes(u, "caller_is_syncadapter")) r.put("dirty", 1);
                    long id = d.insertOrThrow("raw_contacts", null, r);
                    if (!Integer.valueOf(1).equals(r.getAsInteger("deleted"))) {
                        ContentValues c = new ContentValues();
                        c.put("name_raw_contact_id", id); c.put("lookup", "0r" + id + "-" + Long.toHexString(System.currentTimeMillis()).toUpperCase(Locale.ROOT));
                        d.execSQL("UPDATE raw_contacts SET contact_id=" + d.insertOrThrow("contacts", null, c) + " WHERE _id=" + id);
                    }
                    touch(d, u, new long[] { id }, true);
                    return ContentUris.withAppendedId(ALL.buildUpon().appendPath(a).build(), id);
                }
                case "groups": owner(u, v); v.remove("_id"); changed(ALL); { ContentValues g = fit(d, "groups", v); if (!yes(u, "caller_is_syncadapter")) g.put("dirty", 1); return ContentUris.withAppendedId(u.buildUpon().clearQuery().build(), d.insertOrThrow("groups", null, g)); }
                case "settings": owner(u, v); d.insertOrThrow(a, "account_name", fit(d, a, v)); changed(ALL); return u;
                case "syncstate": return ContentUris.withAppendedId(u, d.insertOrThrow(a, null, fit(d, a, v)));
            }
            throw new UnsupportedOperationException("Unknown uri: " + u);
        });
    }
    @Override public int update(Uri u, ContentValues given, String sel, String[] args) {
        need(true, u);
        ContentValues v = own(given);
        String a = seg(u.getPathSegments(), 0);
        return write(d -> {
            if (a.equals("aggregation_exceptions")) {
                Integer t = v.getAsInteger("type"); Long x = v.getAsLong("raw_contact_id1"), y = v.getAsLong("raw_contact_id2");
                if (t == null || x == null || y == null) throw new IllegalArgumentException("type, raw_contact_id1 and raw_contact_id2 are needed");
                d.delete("exceptions", "raw_contact_id1=" + Math.min(x, y) + " AND raw_contact_id2=" + Math.max(x, y), null);
                if (t != 0) d.execSQL("INSERT INTO exceptions(type, raw_contact_id1, raw_contact_id2) VALUES(" + t + "," + Math.min(x, y) + "," + Math.max(x, y) + ")");
                long p = num(one(d, "SELECT contact_id FROM raw_contacts WHERE _id=" + x)), q = num(one(d, "SELECT contact_id FROM raw_contacts WHERE _id=" + y));
                if (p < 0 || q < 0) return 0;
                if (t == 1 && p != q) { d.execSQL("UPDATE raw_contacts SET contact_id=" + p + " WHERE contact_id=" + q); sum(d, p); sum(d, q); }
                if (t == 2 && p == q) { ContentValues c = new ContentValues(); c.put("name_raw_contact_id", y); c.put("lookup", "0r" + y + "-" + Long.toHexString(System.currentTimeMillis()).toUpperCase(Locale.ROOT)); long n = d.insertOrThrow("contacts", null, c); d.execSQL("UPDATE raw_contacts SET contact_id=" + n + " WHERE _id=" + y); sum(d, p); sum(d, n); }
                changed(ALL);
                return 1;
            }
            What w = what(u);
            if (w == null) return 0;
            if (w.of.equals("view_contacts")) {
                long[] raws = ids(d, "raw_contacts", "_id", "contact_id IN (SELECT _id FROM view_contacts WHERE " + and(w.where, sel) + ")", args);
                ContentValues r = new ContentValues();
                for (String k : new String[] { "starred", "pinned", "custom_ringtone", "send_to_voicemail", "times_contacted", "last_time_contacted" }) if (v.containsKey(k)) r.put(k, v.getAsString(k));
                if (r.size() == 0 || raws.length == 0) return 0;
                int n = ids(d, "raw_contacts", "contact_id", "_id IN " + in(raws), null).length;
                d.update("raw_contacts", r, "_id IN " + in(raws), null);
                touch(d, u, raws, false);
                return n;
            }
            if (w.of.equals("view_raw_contacts")) {
                long[] raws = ids(d, "view_raw_contacts", "_id", and(and(w.where, account(u)), sel), args);
                ContentValues r = fit(d, "raw_contacts", v);
                r.remove("_id"); r.remove("contact_id");
                if (raws.length == 0) return 0;
                if (r.size() > 0) d.update("raw_contacts", r, "_id IN " + in(raws), null);
                touch(d, u, raws, false);
                // who says that nothing is new means it
                if (v.containsKey("dirty")) d.execSQL("UPDATE raw_contacts SET dirty=" + (Integer.valueOf(1).equals(r.getAsInteger("dirty")) ? 1 : 0) + " WHERE _id IN " + in(raws));
                return raws.length;
            }
            if (w.of.equals("view_data")) {
                long[] l = ids(d, "view_data", "_id", and(and(w.where, account(u)), sel), args);
                v.remove("_id"); v.remove("raw_contact_id"); v.remove("mimetype");
                for (long id : l) {
                    ContentValues old = new ContentValues(), x = new ContentValues(v); String m = null; long raw = -1;
                    try (Cursor c = d.rawQuery("SELECT mimetype, raw_contact_id, data2, data3, data4, data5, data6 FROM data WHERE _id=" + id, null)) { if (c.moveToFirst()) { m = c.getString(0); raw = c.getLong(1); for (int i = 2; i < 7; i++) old.put("data" + i, c.getString(i)); } }
                    tidy(d, m, raw, x, old);
                    ContentValues r = fit(d, "data", x);
                    if (r.size() == 0) continue;
                    d.update("data", r, "_id=" + id, null);
                    d.execSQL("UPDATE data SET data_version=data_version+1 WHERE _id=" + id);
                    only(d, id, x);
                    if (PHOTO.equals(m)) sweep(d);
                }
                if (l.length > 0) touch(d, u, ids(d, "data", "raw_contact_id", "_id IN " + in(l), null), true);
                return l.length;
            }
            String t = w.of.equals("view_groups") ? "groups" : w.of;
            if (!t.equals("groups") && !t.equals("settings") && !t.equals("syncstate")) return 0;
            ContentValues r = fit(d, t, v);
            r.remove("_id");
            if (r.size() == 0) return 0;
            if (t.equals("groups") && !yes(u, "caller_is_syncadapter") && !r.containsKey("dirty")) r.put("dirty", 1);
            int n = d.update(t, r, and(and(w.where, account(u)), sel), args);
            if (n > 0 && !t.equals("syncstate")) changed(ALL);
            return n;
        });
    }
    /** Raw contacts of an account wait for it to hear about it; the others are gone at once. */
    private int drop(SQLiteDatabase d, Uri u, long[] raws) {
        if (raws.length == 0) return 0;
        long[] cs = ids(d, "raw_contacts", "contact_id", "contact_id IS NOT NULL AND _id IN " + in(raws), null);
        String now = "_id IN " + in(raws) + (yes(u, "caller_is_syncadapter") ? "" : " AND account_name IS NULL");
        d.delete("data", "raw_contact_id IN (SELECT _id FROM raw_contacts WHERE " + now + ")", null);
        d.delete("raw_contacts", now, null);
        d.execSQL("UPDATE raw_contacts SET deleted=1, dirty=1, contact_id=NULL, version=version+1 WHERE _id IN " + in(raws));
        for (long c : cs) sum(d, c);
        sweep(d);
        changed(ALL);
        return raws.length;
    }
    @Override public int delete(Uri u, String sel, String[] args) {
        need(true, u);
        return write(d -> {
            What w = what(u);
            if (w == null) return 0;
            if (w.of.equals("view_contacts")) {
                long[] c = ids(d, "view_contacts", "_id", and(w.where, sel), args);
                drop(d, u, ids(d, "raw_contacts", "_id", "contact_id IN " + in(c), null));
                return c.length;
            }
            if (w.of.equals("view_raw_contacts")) return drop(d, u, ids(d, "view_raw_contacts", "_id", and(and(w.where, account(u)), sel), args));
            if (w.of.equals("view_data")) {
                long[] l = ids(d, "view_data", "_id", and(and(w.where, account(u)), sel), args), raws = ids(d, "data", "raw_contact_id", "_id IN " + in(l), null);
                d.delete("data", "_id IN " + in(l), null);
                sweep(d);
                touch(d, u, raws, true);
                return l.length;
            }
            if (w.of.equals("view_groups")) {
                long[] g = ids(d, "view_groups", "_id", and(and(w.where, account(u)), sel), args);
                d.delete("data", "mimetype='" + GROUP + "' AND data1 IN (SELECT CAST(_id AS TEXT) FROM groups WHERE _id IN " + in(g) + ")", null);
                if (yes(u, "caller_is_syncadapter")) d.delete("groups", "_id IN " + in(g), null); else d.execSQL("UPDATE groups SET deleted=1, dirty=1, version=version+1 WHERE _id IN " + in(g));
                if (g.length > 0) changed(ALL);
                return g.length;
            }
            return w.of.equals("settings") || w.of.equals("syncstate") ? d.delete(w.of, and(and(w.where, account(u)), sel), args) : 0;
        });
    }

    // ---- pictures and cards ----
    private static ParcelFileDescriptor pipe(byte[] b) throws FileNotFoundException {
        try {
            ParcelFileDescriptor[] p = ParcelFileDescriptor.createPipe();
            new Thread(() -> { try (OutputStream o = new ParcelFileDescriptor.AutoCloseOutputStream(p[1])) { o.write(b); } catch (IOException e) { } }, "contacts").start();
            return p[0];
        } catch (IOException e) { throw new FileNotFoundException(e.toString()); }
    }
    private static AssetFileDescriptor give(byte[] b, Uri u) throws FileNotFoundException { if (b == null) throw new FileNotFoundException("No photo at " + u); return new AssetFileDescriptor(pipe(b), 0, b.length); }
    private byte[] thumb(String where) { return read(d -> { try (Cursor c = d.rawQuery("SELECT data15 FROM view_data WHERE " + where, null)) { return c.moveToFirst() ? c.getBlob(0) : null; } }); }
    @Override public AssetFileDescriptor openAssetFile(Uri u, String mode) throws FileNotFoundException {
        need(!mode.equals("r"), u);
        List<String> s = u.getPathSegments();
        String a = seg(s, 0);
        if (a.equals("display_photo")) return new AssetFileDescriptor(ParcelFileDescriptor.open(new File(FACES, "" + num(seg(s, 1))), ParcelFileDescriptor.MODE_READ_ONLY), 0, AssetFileDescriptor.UNKNOWN_LENGTH);
        if (a.equals("contacts") && (seg(s, 1).equals("as_vcard") || seg(s, 1).equals("as_multi_vcard"))) {
            StringBuilder o = new StringBuilder(), k = new StringBuilder();
            for (String x : seg(s, 2).split(":")) k.append(k.length() > 0 ? "," : "").append(str(x));
            for (long id : read(d -> ids(d, "contacts", "_id", "lookup IN (" + k + ")", null))) card(id, o);
            return new AssetFileDescriptor(pipe(o.toString().getBytes(StandardCharsets.UTF_8)), 0, AssetFileDescriptor.UNKNOWN_LENGTH);
        }
        if (a.equals("contacts")) {
            int[] at = new int[1];
            String k = contact(s, at), file = read(d -> one(d, "SELECT photo_file_id FROM contacts WHERE _id=" + k));
            if (seg(s, at[0]).equals("display_photo") && file != null) return new AssetFileDescriptor(ParcelFileDescriptor.open(new File(FACES, file), ParcelFileDescriptor.MODE_READ_ONLY), 0, AssetFileDescriptor.UNKNOWN_LENGTH);
            return give(thumb("_id=(SELECT photo_id FROM contacts WHERE _id=" + k + ")"), u);
        }
        if (a.equals("data")) return give(thumb("_id=" + num(seg(s, 1))), u);
        if (a.equals("raw_contacts") && seg(s, 2).equals("display_photo")) {
            long raw = num(seg(s, 1));
            if (mode.equals("r")) { String f = read(d -> one(d, "SELECT data14 FROM data WHERE mimetype='" + PHOTO + "' AND raw_contact_id=" + raw + " ORDER BY is_primary DESC LIMIT 1")); if (f != null) return new AssetFileDescriptor(ParcelFileDescriptor.open(new File(FACES, f), ParcelFileDescriptor.MODE_READ_ONLY), 0, AssetFileDescriptor.UNKNOWN_LENGTH); return give(thumb("mimetype='" + PHOTO + "' AND raw_contact_id=" + raw), u); }
            if (read(d -> one(d, "SELECT 1 FROM raw_contacts WHERE deleted=0 AND _id=" + raw)) == null) throw new FileNotFoundException("No raw contact " + raw);
            try {
                ParcelFileDescriptor[] p = ParcelFileDescriptor.createPipe();
                new Thread(() -> { try (InputStream i = new ParcelFileDescriptor.AutoCloseInputStream(p[0])) { ByteArrayOutputStream o = new ByteArrayOutputStream(); Store.copy(i, o); if (o.size() > 0) picture(u, raw, o.toByteArray()); } catch (IOException | RuntimeException e) { android.util.Log.w("tinydroid", "photo of a contact", e); } }, "contacts").start();
                return new AssetFileDescriptor(p[1], 0, AssetFileDescriptor.UNKNOWN_LENGTH);
            } catch (IOException e) { throw new FileNotFoundException(e.toString()); }
        }
        throw new FileNotFoundException("No file at " + u);
    }
    private void picture(Uri u, long raw, byte[] b) {
        write(d -> {
            // in here: whoever cleans up behind another change must not find a picture that no row knows yet
            ContentValues v = new ContentValues();
            face(v, b);
            if (v.getAsString("data14") == null) return null;
            String id = one(d, "SELECT _id FROM data WHERE mimetype='" + PHOTO + "' AND raw_contact_id=" + raw + " ORDER BY is_primary DESC LIMIT 1");
            if (id != null) d.update("data", v, "_id=" + id, null); else { v.put("raw_contact_id", raw); v.put("mimetype", PHOTO); d.insertOrThrow("data", null, v); }
            sweep(d); touch(d, u, new long[] { raw }, false);
            return null;
        });
    }
    private static String esc(String s) { return s == null ? "" : s.replace("\\", "\\\\").replace("\n", "\\n").replace(",", "\\,").replace(";", "\\;"); }
    private void card(long id, StringBuilder o) {
        o.append("BEGIN:VCARD\r\nVERSION:3.0\r\n");
        read(d -> {
            o.append("FN:").append(esc(one(d, "SELECT display_name FROM view_contacts WHERE _id=" + id))).append("\r\n");
            try (Cursor c = d.rawQuery("SELECT mimetype, data1, data2, data3, data4, data5, data6, data7, data8, data9, data10 FROM view_data WHERE contact_id=" + id + " ORDER BY raw_contact_id, _id", null)) {
                while (c.moveToNext()) {
                    String x = esc(c.getString(1)); int t = c.getInt(2);
                    switch (c.getString(0)) {
                        case NAME: o.append("N:").append(esc(c.getString(3))).append(';').append(esc(c.getString(2))).append(';').append(esc(c.getString(5))).append(';').append(esc(c.getString(4))).append(';').append(esc(c.getString(6))).append("\r\n"); break;
                        case PHONE: o.append("TEL;TYPE=").append(t == 1 ? "HOME" : t == 2 ? "CELL" : t == 3 ? "WORK" : "VOICE").append(':').append(x).append("\r\n"); break;
                        case MAIL: o.append("EMAIL;TYPE=").append(t == 1 ? "HOME" : t == 2 ? "WORK" : "INTERNET").append(':').append(x).append("\r\n"); break;
                        case POST: o.append("ADR;TYPE=").append(t == 2 ? "WORK" : "HOME").append(':').append(esc(c.getString(5))).append(";;").append(none(c.getString(4)) ? x : esc(c.getString(4))).append(';').append(esc(c.getString(7))).append(';').append(esc(c.getString(8))).append(';').append(esc(c.getString(9))).append(';').append(esc(c.getString(10))).append("\r\n"); break;
                        case ORG: o.append("ORG:").append(x).append("\r\n"); if (!none(c.getString(4))) o.append("TITLE:").append(esc(c.getString(4))).append("\r\n"); break;
                        case NICK: o.append("NICKNAME:").append(x).append("\r\n"); break;
                        case NOTE: o.append("NOTE:").append(x).append("\r\n"); break;
                        case WEB: o.append("URL:").append(x).append("\r\n"); break;
                        case DAY: if (t == 3) o.append("BDAY:").append(x).append("\r\n"); break;
                    }
                }
            }
            return null;
        });
        o.append("END:VCARD\r\n");
    }
}
