// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.*;
import android.database.*;
import android.database.sqlite.*;
import android.net.Uri;
import java.util.*;

/** Calendars: none at first, then those that apps make. When an event happens is worked out for each question. */
public final class Dates extends Table {
    static final String AUTH = "com.android.calendar";
    private static final Uri ALL = Uri.parse("content://" + AUTH);
    private static final long EVER = 253402300799000L;
    public Dates() { super("calendar"); }

    private static String some(String n, int k) { StringBuilder s = new StringBuilder(); for (int i = 1; i <= k; i++) s.append(',').append(n).append(i).append(" TEXT"); return s.toString(); }
    /** Columns of {t}, except for some */
    private String from(SQLiteDatabase d, String t, String as, String... not) { StringBuilder s = new StringBuilder(); try (Cursor c = d.rawQuery("SELECT * FROM " + t + " LIMIT 0", null)) { for (String n : c.getColumnNames()) if (!Arrays.asList(not).contains(n)) s.append(s.length() > 0 ? "," : "").append(as).append('.').append(n).append(" AS ").append(n); } return s.toString(); }
    @Override void make(SQLiteDatabase d) {
        d.execSQL("CREATE TABLE calendars(_id INTEGER PRIMARY KEY AUTOINCREMENT, account_name TEXT, account_type TEXT, _sync_id TEXT, dirty INTEGER DEFAULT 0, mutators TEXT, name TEXT, calendar_displayName TEXT, calendar_color INTEGER, calendar_color_index TEXT, calendar_access_level INTEGER, visible INTEGER NOT NULL DEFAULT 1, sync_events INTEGER NOT NULL DEFAULT 0, calendar_location TEXT, calendar_timezone TEXT, ownerAccount TEXT, isPrimary INTEGER, canOrganizerRespond INTEGER NOT NULL DEFAULT 1, canModifyTimeZone INTEGER DEFAULT 1, canPartiallyUpdate INTEGER DEFAULT 0, maxReminders INTEGER DEFAULT 5, allowedReminders TEXT DEFAULT '0,1', allowedAvailability TEXT DEFAULT '0,1', allowedAttendeeTypes TEXT DEFAULT '0,1,2', deleted INTEGER NOT NULL DEFAULT 0" + some("cal_sync", 10) + ")");
        d.execSQL("CREATE TABLE events(_id INTEGER PRIMARY KEY AUTOINCREMENT, _sync_id TEXT, dirty INTEGER DEFAULT 0, mutators TEXT, lastSynced INTEGER DEFAULT 0, calendar_id INTEGER NOT NULL, title TEXT, eventLocation TEXT, description TEXT, eventColor INTEGER, eventColor_index TEXT, eventStatus INTEGER, selfAttendeeStatus INTEGER NOT NULL DEFAULT 0, dtstart INTEGER, dtend INTEGER, eventTimezone TEXT, duration TEXT, allDay INTEGER NOT NULL DEFAULT 0, accessLevel INTEGER NOT NULL DEFAULT 0, availability INTEGER NOT NULL DEFAULT 0, hasAlarm INTEGER NOT NULL DEFAULT 0, hasExtendedProperties INTEGER NOT NULL DEFAULT 0, rrule TEXT, rdate TEXT, exrule TEXT, exdate TEXT, original_id INTEGER, original_sync_id TEXT, originalInstanceTime INTEGER, originalAllDay INTEGER, lastDate INTEGER, hasAttendeeData INTEGER NOT NULL DEFAULT 0, guestsCanModify INTEGER NOT NULL DEFAULT 0, guestsCanInviteOthers INTEGER NOT NULL DEFAULT 1, guestsCanSeeGuests INTEGER NOT NULL DEFAULT 1, organizer TEXT, isOrganizer INTEGER, deleted INTEGER NOT NULL DEFAULT 0, eventEndTimezone TEXT, customAppPackage TEXT, customAppUri TEXT, uid2445 TEXT" + some("sync_data", 10) + ")");
        d.execSQL("CREATE TABLE attendees(_id INTEGER PRIMARY KEY AUTOINCREMENT, event_id INTEGER, attendeeName TEXT, attendeeEmail TEXT, attendeeStatus INTEGER, attendeeRelationship INTEGER, attendeeType INTEGER, attendeeIdentity TEXT, attendeeIdNamespace TEXT)");
        d.execSQL("CREATE TABLE reminders(_id INTEGER PRIMARY KEY AUTOINCREMENT, event_id INTEGER, minutes INTEGER, method INTEGER NOT NULL DEFAULT 0)");
        d.execSQL("CREATE TABLE extendedproperties(_id INTEGER PRIMARY KEY AUTOINCREMENT, event_id INTEGER, name TEXT, value TEXT)");
        d.execSQL("CREATE TABLE calendar_alerts(_id INTEGER PRIMARY KEY AUTOINCREMENT, event_id INTEGER, begin INTEGER NOT NULL, \"end\" INTEGER NOT NULL, alarmTime INTEGER NOT NULL, creationTime INTEGER NOT NULL DEFAULT 0, receivedTime INTEGER NOT NULL DEFAULT 0, notifyTime INTEGER NOT NULL DEFAULT 0, state INTEGER NOT NULL, minutes INTEGER, UNIQUE(alarmTime, begin, event_id))");
        d.execSQL("CREATE TABLE colors(_id INTEGER PRIMARY KEY AUTOINCREMENT, account_name TEXT NOT NULL, account_type TEXT NOT NULL, data TEXT, color_type INTEGER NOT NULL, color_index TEXT NOT NULL, color INTEGER NOT NULL)");
        d.execSQL("CREATE TABLE syncstate(_id INTEGER PRIMARY KEY, account_name TEXT NOT NULL, account_type TEXT NOT NULL, data TEXT, UNIQUE(account_name, account_type) ON CONFLICT REPLACE)");
        d.execSQL("CREATE TABLE properties(_id INTEGER PRIMARY KEY, key TEXT UNIQUE ON CONFLICT REPLACE, value TEXT)");
        for (String t : new String[] { "attendees", "reminders", "extendedproperties", "calendar_alerts" }) d.execSQL("CREATE INDEX of_" + t + " ON " + t + "(event_id)");
        d.execSQL("CREATE INDEX of_events ON events(calendar_id)");
        d.execSQL("CREATE VIEW view_events AS SELECT " + from(d, "events", "e") + ", ifnull(e.eventColor, c.calendar_color) AS displayColor, " + from(d, "calendars", "c", "_id", "_sync_id", "dirty", "mutators", "deleted", "name") + ", c.name AS name FROM events e JOIN calendars c ON c._id=e.calendar_id");
        for (String t : new String[] { "attendees", "reminders", "calendar_alerts" }) d.execSQL("CREATE VIEW view_" + t + " AS SELECT " + from(d, t, "a").replace("a.end AS end", "a.\"end\" AS \"end\"") + ", " + from(d, "view_events", "e", "_id") + " FROM " + t + " a JOIN view_events e ON e._id=a.event_id");
        d.execSQL("CREATE VIEW view_instances AS SELECT CAST(0 AS INTEGER) AS _id, CAST(0 AS INTEGER) AS event_id, CAST(0 AS INTEGER) AS begin, CAST(0 AS INTEGER) AS \"end\", CAST(0 AS INTEGER) AS startDay, CAST(0 AS INTEGER) AS endDay, CAST(0 AS INTEGER) AS startMinute, CAST(0 AS INTEGER) AS endMinute, " + from(d, "view_events", "e", "_id") + " FROM view_events e");
    }

    // ---- when events happen ----
    private static int day(long ms, TimeZone z) { return android.text.format.Time.getJulianDay(ms, z.getOffset(ms) / 1000); }
    private static int minute(long ms, TimeZone z) { return (int) Math.floorMod((ms + z.getOffset(ms)) / 60000, 1440L); }
    /** Every time that an event happens between the two, as a table */
    private String instances(SQLiteDatabase d, long from, long to, boolean days) {
        TimeZone here = TimeZone.getDefault(), utc = TimeZone.getTimeZone("UTC");
        StringBuilder s = new StringBuilder("(WITH i(_id,event_id,begin,\"end\",startDay,endDay,startMinute,endMinute) AS (");
        int n = 0;
        // days begin and end elsewhere for events that take all of one
        long a = days ? from - 172800000L : from, b = days ? to + 172800000L : to;
        // {the event}, {when}: something else happens instead
        HashSet<String> not = new HashSet<>();
        try (Cursor c = d.rawQuery("SELECT ifnull(x.original_id, o._id), x.originalInstanceTime FROM events x LEFT JOIN events o ON x.original_id IS NULL AND o._sync_id=x.original_sync_id AND o.calendar_id=x.calendar_id WHERE x.originalInstanceTime IS NOT NULL AND x.deleted=0", null)) { while (c.moveToNext()) not.add(c.getLong(0) + " " + c.getLong(1)); }
        try (Cursor c = d.rawQuery("SELECT _id, dtstart, dtend, duration, allDay, eventTimezone, rrule, rdate, exrule, exdate FROM events WHERE deleted=0 AND ifnull(eventStatus,0)<>2 AND dtstart<=" + b + " AND (lastDate IS NULL OR lastDate>=" + a + ")", null)) {
            while (c.moveToNext() && n < 15000) {
                long id = c.getLong(0), st = c.getLong(1), len = !c.isNull(2) ? c.getLong(2) - st : c.isNull(3) ? c.getInt(4) != 0 ? 86400000L : 0 : Repeat.span(c.getString(3));
                boolean all = c.getInt(4) != 0;
                if (len < 0) len = 0;
                Collection<Long> l = none(c.getString(6)) && none(c.getString(7)) ? Collections.singleton(st) : Repeat.times(st, c.getString(5), all, c.getString(6), c.getString(7), c.getString(8), c.getString(9), a - len, b);
                TimeZone z = all ? utc : here;
                for (long t : l) {
                    if (t > b || t + len < a || not.contains(id + " " + t)) continue;
                    int d0 = day(t, z), d1 = len == 0 ? d0 : day(t + len - 1, z), m1 = minute(t + len, z);
                    if (days && (d0 > day(to, here) || d1 < day(from, here))) continue;
                    if (len > 0 && m1 == 0) m1 = 1440;
                    s.append(n++ == 0 ? "VALUES(" : ",(").append(n).append(',').append(id).append(',').append(t).append(',').append(t + len).append(',').append(d0).append(',').append(d1).append(',').append(minute(t, z)).append(',').append(m1).append(')');
                }
            }
        }
        if (n == 0) s.append("SELECT 0,0,0,0,0,0,0,0 WHERE 0");
        return s.append(") SELECT i.*, ").append(from(d, "view_events", "e", "_id")).append(" FROM i JOIN view_events e ON e._id=i.event_id)").toString();
    }
    /** The last moment of an event: null if it goes on for ever */
    private void last(SQLiteDatabase d, long id) {
        try (Cursor c = d.rawQuery("SELECT dtstart, dtend, duration, allDay, eventTimezone, rrule, rdate, exrule, exdate FROM events WHERE _id=" + id, null)) {
            if (!c.moveToFirst() || c.isNull(0)) return;
            long st = c.getLong(0), len = !c.isNull(1) ? c.getLong(1) - st : c.isNull(2) ? c.getInt(3) != 0 ? 86400000L : 0 : Repeat.span(c.getString(2));
            String r = c.getString(5);
            String e = "" + (st + len);
            if (!none(r) || !none(c.getString(6))) {
                boolean end = true;
                if (!none(r)) for (String x : r.trim().split("\n")) end &= x.contains("COUNT=") || x.contains("UNTIL=");
                TreeSet<Long> t = end ? Repeat.times(st, c.getString(4), c.getInt(3) != 0, r, c.getString(6), null, null, st, EVER) : null;
                e = t == null || t.isEmpty() ? null : "" + (t.last() + len);
            }
            d.execSQL("UPDATE events SET lastDate=" + e + " WHERE _id=" + id);
        }
    }

    // ---- questions ----
    /** {view, table, rows}; null: unknown */
    private static String[] what(Uri u) {
        List<String> s = u.getPathSegments();
        String a = seg(s, 0), b = seg(s, 1), id = b.isEmpty() ? null : "_id=" + num(b);
        switch (a) {
            case "calendars": case "calendar_entities": return new String[] { "calendars", "calendars", id };
            case "events": case "event_entities": return new String[] { "view_events", "events", id };
            case "attendees": case "reminders": return new String[] { "view_" + a, a, id };
            case "calendar_alerts": return new String[] { "view_calendar_alerts", a, num(b) >= 0 ? id : null };
            case "extendedproperties": case "colors": case "syncstate": case "properties": return new String[] { a, a, id };
        }
        return null;
    }
    private static String account(Uri u) { String n = u.getQueryParameter("account_name"), t = u.getQueryParameter("account_type"); return none(n) || none(t) ? null : "account_name=" + str(n) + " AND account_type=" + str(t); }
    @Override public Cursor query(Uri u, String[] p, String sel, String[] args, String sort) {
        need(false, u);
        List<String> s = u.getPathSegments();
        if (seg(s, 0).equals("instances")) {
            String k = seg(s, 1); long a = num(seg(s, 2)), b = num(seg(s, 3));
            boolean days = k.endsWith("byday");
            if (days) { android.text.format.Time t = new android.text.format.Time(); a = t.setJulianDay((int) a); b = t.setJulianDay((int) b + 1) - 1; }
            long x = a, y = b;
            String w = null;
            if (k.startsWith("search")) for (String q : seg(s, 4).trim().split("\\s+")) if (!q.isEmpty()) { String l = " LIKE '%'||" + str(q) + "||'%'"; w = and(w, "title" + l + " OR description" + l + " OR eventLocation" + l + " OR EXISTS(SELECT 1 FROM attendees t WHERE t.event_id=x.event_id AND (t.attendeeName" + l + " OR t.attendeeEmail" + l + "))"); }
            return ask(u, read(d -> instances(d, x, y, days)) + " x", "view_instances", w == null ? null : "(" + w + ")", p, sel, args, k.equals("groupbyday") ? "startDay" : null, none(sort) ? "begin ASC" : sort);
        }
        String[] w = what(u);
        if (w == null) { android.util.Log.i("tinydroid", "calendar: " + u); return new MatrixCursor(p == null ? new String[] { "_id" } : p); }
        return ask(u, w[0], !w[0].equals(w[1]) || w[1].equals("calendars") || w[1].equals("colors") ? and(w[2], account(u)) : w[2], p, sel, args, null, sort);
    }
    @Override public String getType(Uri u) {
        String a = seg(u.getPathSegments(), 0), k = seg(u.getPathSegments(), 1).isEmpty() ? "vnd.android.cursor.dir/" : "vnd.android.cursor.item/";
        return a.equals("events") ? k + "event" : a.equals("reminders") ? k + "reminder" : a.equals("calendar_alerts") ? k + "calendar-alert" : a.equals("instances") ? "vnd.android.cursor.dir/event-instance" : a.equals("calendars") ? k + "calendar" : a.equals("time") ? "time/epoch" : null;
    }

    // ---- changes ----
    private static boolean sync(Uri u) { return yes(u, "caller_is_syncadapter"); }
    /** An event for all of a day is one in UTC. */
    private static void tidy(ContentValues v) { if (Integer.valueOf(1).equals(v.getAsInteger("allDay"))) { if (v.containsKey("dtstart")) v.put("eventTimezone", "UTC"); for (String k : new String[] { "dtstart", "dtend" }) if (v.getAsLong(k) != null) v.put(k, Math.floorDiv(v.getAsLong(k), 86400000L) * 86400000L); } }
    private static void part(SQLiteDatabase d, String t, long event, boolean mine) {
        String c = t.equals("reminders") ? "hasAlarm" : t.equals("attendees") ? "hasAttendeeData" : t.equals("extendedproperties") ? "hasExtendedProperties" : null;
        if (c != null) d.execSQL("UPDATE events SET " + c + "=EXISTS(SELECT 1 FROM " + t + " WHERE event_id=" + event + ")" + (mine ? ", dirty=1" : "") + " WHERE _id=" + event);
    }
    @Override public Uri insert(Uri u, ContentValues given) {
        need(true, u);
        ContentValues v = own(given);
        List<String> s = u.getPathSegments();
        return write(d -> {
            v.remove("_id");
            if (seg(s, 0).equals("exception")) {
                // one time of an event that repeats becomes an event of its own
                long of = num(seg(s, 1));
                Long at = v.getAsLong("originalInstanceTime");
                if (at == null) throw new IllegalArgumentException("Exceptions must specify originalInstanceTime");
                ContentValues e = new ContentValues();
                try (Cursor c = d.rawQuery("SELECT * FROM events WHERE _id=" + of, null)) { if (!c.moveToFirst()) return null; DatabaseUtils.cursorRowToContentValues(c, e); }
                long len = e.getAsLong("dtend") != null ? e.getAsLong("dtend") - e.getAsLong("dtstart") : Repeat.span(e.getAsString("duration"));
                for (String k : new String[] { "_id", "_sync_id", "rrule", "rdate", "exrule", "exdate", "duration", "lastDate", "uid2445" }) e.remove(k);
                e.put("original_id", of); e.put("original_sync_id", one(d, "SELECT _sync_id FROM events WHERE _id=" + of)); e.put("originalAllDay", e.getAsInteger("allDay")); e.put("dtstart", at);
                e.putAll(v);
                if (!v.containsKey("dtend")) e.put("dtend", e.getAsLong("dtstart") + (v.getAsString("duration") != null ? Repeat.span(v.getAsString("duration")) : len));
                e.remove("duration"); e.put("dirty", 1);
                d.delete("events", "original_id=" + of + " AND originalInstanceTime=" + at, null);
                long id = d.insertOrThrow("events", null, fit(d, "events", e));
                for (String t : new String[] { "reminders(event_id,minutes,method) SELECT %d,minutes,method FROM reminders", "attendees(event_id,attendeeName,attendeeEmail,attendeeStatus,attendeeRelationship,attendeeType) SELECT %d,attendeeName,attendeeEmail,attendeeStatus,attendeeRelationship,attendeeType FROM attendees" }) d.execSQL("INSERT INTO " + String.format(Locale.ROOT, t, id) + " WHERE event_id=" + of);
                last(d, id);
                changed(ALL);
                return ContentUris.withAppendedId(Uri.withAppendedPath(ALL, "events"), id);
            }
            String[] w = what(u);
            if (w == null) throw new IllegalArgumentException("Unknown URL " + u);
            String t = w[1];
            if (t.equals("events")) {
                if (v.getAsLong("calendar_id") == null) throw new IllegalArgumentException("New events must specify a calendar id");
                if (v.getAsLong("dtstart") == null) throw new IllegalArgumentException("DTSTART cannot be empty.");
                if (one(d, "SELECT 1 FROM calendars WHERE _id=" + v.getAsLong("calendar_id")) == null) throw new IllegalArgumentException("Invalid calendar id " + v.getAsLong("calendar_id"));
                tidy(v);
                if (none(v.getAsString("eventTimezone"))) throw new IllegalArgumentException("Events must have a time zone");
                if (!sync(u)) v.put("dirty", 1);
                if (none(v.getAsString("organizer"))) { v.put("organizer", one(d, "SELECT ownerAccount FROM calendars WHERE _id=" + v.getAsLong("calendar_id"))); v.put("isOrganizer", 1); }
            } else if (t.equals("calendars") || t.equals("colors") || t.equals("syncstate")) { for (String k : new String[] { "account_name", "account_type" }) if (!v.containsKey(k) && u.getQueryParameter(k) != null) v.put(k, u.getQueryParameter(k)); }
            else if (!t.equals("properties") && v.getAsLong("event_id") == null) throw new IllegalArgumentException("New " + t + " must specify an event id");
            long id = d.insertOrThrow(t, null, fit(d, t, v));
            if (t.equals("events")) last(d, id); else if (v.getAsLong("event_id") != null) part(d, t, v.getAsLong("event_id"), !sync(u));
            changed(ALL);
            return ContentUris.withAppendedId(u.buildUpon().clearQuery().build(), id);
        });
    }
    @Override public int update(Uri u, ContentValues given, String sel, String[] args) {
        need(true, u);
        ContentValues v = own(given);
        String[] w = what(u);
        // schedule_alarms and the like: nobody has to wait for them here
        if (w == null) return 0;
        return write(d -> {
            if (w[1].equals("properties")) { ContentValues x = new ContentValues(); x.put("key", args != null && args.length > 0 ? args[0] : v.getAsString("key")); x.put("value", v.getAsString("value")); d.insertWithOnConflict("properties", null, x, SQLiteDatabase.CONFLICT_REPLACE); return 1; }
            long[] l = ids(d, w[0], "_id", and(w[2], sel), args);
            v.remove("_id");
            if (l.length == 0) return 0;
            if (w[1].equals("events")) { tidy(v); if (!sync(u) && !v.containsKey("dirty")) v.put("dirty", 1); }
            if (w[1].equals("calendars") && !sync(u) && !v.containsKey("dirty")) v.put("dirty", 1);
            ContentValues r = fit(d, w[1], v);
            if (r.size() == 0) return 0;
            d.update(w[1], r, "_id IN " + in(l), null);
            if (w[1].equals("events")) for (long i : l) last(d, i);
            changed(ALL);
            return l.length;
        });
    }
    private static void drop(SQLiteDatabase d, String events) {
        for (String t : new String[] { "attendees", "reminders", "extendedproperties", "calendar_alerts" }) d.delete(t, "event_id IN (SELECT _id FROM events WHERE " + events + ")", null);
        d.delete("events", events, null);
    }
    @Override public int delete(Uri u, String sel, String[] args) {
        need(true, u);
        String[] w = what(u);
        if (w == null) return 0;
        return write(d -> {
            long[] l = ids(d, w[0], "_id", and(!w[0].equals(w[1]) || w[1].equals("calendars") ? and(w[2], account(u)) : w[2], sel), args);
            if (l.length == 0) return 0;
            String in = in(l);
            if (w[1].equals("events")) {
                // what a server knows about has to be deleted there as well; its app looks for that
                String now = "(_id IN " + in + " OR original_id IN " + in + ")" + (sync(u) ? "" : " AND ifnull(_sync_id,'')=''");
                d.execSQL("UPDATE events SET deleted=1, dirty=1 WHERE _id IN " + in);
                drop(d, now);
            } else if (w[1].equals("calendars")) { drop(d, "calendar_id IN " + in); d.delete("calendars", "_id IN " + in, null); }
            else { long[] e = columns(d, w[1]).contains("event_id") ? ids(d, w[1], "event_id", "_id IN " + in, null) : new long[0]; d.delete(w[1], "_id IN " + in, null); for (long i : e) part(d, w[1], i, !sync(u)); }
            changed(ALL);
            return l.length;
        });
    }
}
