package tinydroid;

import android.content.*;
import android.database.*;
import android.net.Uri;

/** The dictionary of the user. Since Android 6 only keyboards and spelling checkers see it; everybody else finds it empty and writes nothing. */
public final class Words extends ContentProvider {
    @Override public boolean onCreate() { return true; }
    @Override public Cursor query(Uri u, String[] p, String sel, String[] args, String sort) { return new MatrixCursor(p != null ? p : new String[] { "_id", "word", "frequency", "locale", "appid", "shortcut" }); }
    @Override public String getType(Uri u) { return (u.getPathSegments().size() > 1 ? "vnd.android.cursor.item/" : "vnd.android.cursor.dir/") + "vnd.google.userword"; }
    @Override public Uri insert(Uri u, ContentValues v) { return null; }
    @Override public int update(Uri u, ContentValues v, String sel, String[] args) { return 0; }
    @Override public int delete(Uri u, String sel, String[] args) { return 0; }
}
