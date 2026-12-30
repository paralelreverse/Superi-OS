// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.*;
import android.database.*;
import android.database.sqlite.*;
import android.net.Uri;
import android.os.Bundle;
import android.telephony.PhoneNumberUtils;
import java.util.List;

/** The list of calls (nobody calls here, but apps write into it) and the numbers that somebody wants to hear nothing from. */
public final class Calls extends Table {
    static final String AUTH = "call_log", BLOCKED = "com.android.blockednumber";
    private final boolean blocked;
    public Calls(boolean blocked) { super(blocked ? "blocked" : "calls"); this.blocked = blocked; }
    @Override void make(SQLiteDatabase d) {
        d.execSQL(blocked ? "CREATE TABLE blocked(_id INTEGER PRIMARY KEY AUTOINCREMENT, original_number TEXT NOT NULL UNIQUE ON CONFLICT REPLACE, e164_number TEXT)" : "CREATE TABLE calls(_id INTEGER PRIMARY KEY AUTOINCREMENT, number TEXT, presentation INTEGER NOT NULL DEFAULT 1, post_dial_digits TEXT NOT NULL DEFAULT '', via_number TEXT NOT NULL DEFAULT '', date INTEGER, duration INTEGER, data_usage INTEGER, type INTEGER, features INTEGER NOT NULL DEFAULT 0, subscription_component_name TEXT, subscription_id TEXT, phone_account_address TEXT, phone_account_hidden INTEGER NOT NULL DEFAULT 0, sub_id INTEGER DEFAULT -1, new INTEGER, name TEXT, numbertype INTEGER, numberlabel TEXT, countryiso TEXT, voicemail_uri TEXT, is_read INTEGER, source_package TEXT, transcription TEXT, transcription_state INTEGER NOT NULL DEFAULT 0, geocoded_location TEXT, lookup_uri TEXT, matched_number TEXT, normalized_number TEXT, photo_id INTEGER NOT NULL DEFAULT 0, photo_uri TEXT, formatted_number TEXT, add_for_all_users INTEGER NOT NULL DEFAULT 1, last_modified INTEGER DEFAULT 0, call_screening_component_name TEXT, call_screening_app_name TEXT, block_reason INTEGER NOT NULL DEFAULT 0)");
    }
    private String where(Uri u) {
        List<String> s = u.getPathSegments();
        String b = seg(s, 1);
        return b.isEmpty() ? null : b.equals("filter") ? "number LIKE '%'||" + str(seg(s, 2)) + "||'%'" : "_id=" + num(b);
    }
    private String table() { return blocked ? "blocked" : "calls"; }
    @Override void need(boolean write, Uri u) {
        if (!blocked) { super.need(write, u); return; }
        if (!may()) throw new SecurityException("Caller must be system, default dialer or default SMS app");
    }
    private static boolean may() { return android.os.Binder.getCallingUid() < 10000 || Roles.held(Roles.SMS) || Roles.held(Roles.DIALER); }
    @Override public Cursor query(Uri u, String[] p, String sel, String[] args, String sort) { need(false, u); return ask(u, table(), where(u), p, sel, args, null, none(sort) && !blocked ? "date DESC" : sort); }
    @Override public String getType(Uri u) { boolean one = where(u) != null; return (one ? "vnd.android.cursor.item/" : "vnd.android.cursor.dir/") + (blocked ? "blocked_number" : "calls"); }
    @Override public Uri insert(Uri u, ContentValues v) {
        need(true, u);
        ContentValues x = own(v);
        if (blocked) { String n = x.getAsString("original_number"); if (none(n)) throw new IllegalArgumentException("Missing a required column original_number"); if (none(x.getAsString("e164_number"))) x.put("e164_number", PhoneNumberUtils.formatNumberToE164(n, java.util.Locale.getDefault().getCountry())); }
        else x.put("last_modified", System.currentTimeMillis());
        return write(d -> { long id = d.insertOrThrow(table(), null, fit(d, table(), x)); changed(u); return ContentUris.withAppendedId(u, id); });
    }
    @Override public int update(Uri u, ContentValues v, String sel, String[] args) {
        if (blocked) throw new UnsupportedOperationException("Update is not supported. Use delete + insert instead");
        need(true, u);
        return write(d -> { ContentValues x = fit(d, "calls", v); if (x.size() == 0) return 0; x.put("last_modified", System.currentTimeMillis()); int n = d.update("calls", x, and(where(u), sel), args); if (n > 0) changed(u); return n; });
    }
    @Override public int delete(Uri u, String sel, String[] args) { need(true, u); return write(d -> { int n = d.delete(table(), and(where(u), sel), args); if (n > 0) changed(u); return n; }); }
    @Override public Bundle call(String m, String arg, Bundle x) {
        Bundle b = new Bundle();
        if (blocked) switch (m) {
            case "can_current_user_block_numbers": b.putBoolean("can_block", may()); break;
            case "unblock": {
                Uri u = Uri.parse("content://" + BLOCKED + "/blocked");
                need(true, u);
                b.putInt("num_deleted", none(arg) ? 0 : write(d -> { String e = PhoneNumberUtils.formatNumberToE164(arg, java.util.Locale.getDefault().getCountry()); int n = d.delete("blocked", "original_number=? OR e164_number=? OR e164_number=?", new String[] { arg, arg, String.valueOf(e) }); if (n > 0) changed(u); return n; }));
                break;
            }
            case "is_blocked": {
                need(false, Uri.parse("content://" + BLOCKED));
                boolean is = arg != null && read(d -> { try (Cursor c = d.rawQuery("SELECT original_number, e164_number FROM blocked", null)) { while (c.moveToNext()) if (arg.equals(c.getString(0)) || arg.equals(c.getString(1)) || PhoneNumberUtils.compare(arg, c.getString(0))) return true; return false; } });
                b.putBoolean("blocked", is); b.putInt("block_status", is ? 3 : 0);
            }
        }
        return b;
    }
}
