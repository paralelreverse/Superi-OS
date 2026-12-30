package tinydroid;

import android.database.Cursor;
import android.database.sqlite.SQLiteDatabase;
import android.os.ParcelFileDescriptor;
import java.io.*;

import static tinydroid.Sys.tr;

/** The sounds that the device brings along: apps look for them in the volume "internal" of the media store, and many rely on it that there is one of each kind. They are counted out (Player.bell) when somebody asks. */
final class Bells {
    private static final String[] KIND = { "ringtone", "notification", "alarm" };
    private static String title(int k) { return k == 0 ? tr("Ringtone") : k == 1 ? tr("Notification sound") : tr("Alarm sound"); }
    static final String MIME = "audio/x-wav";
    static boolean known(long id) { return id >= 1 && id <= KIND.length; }
    /** What the settings say that rings */
    static String uri(int k) { return "content://media/internal/audio/media/" + (k + 1); }
    private static File file(int k) throws IOException {
        File f = new File("/data/cache/bells/" + KIND[k] + "s", KIND[k] + ".wav");
        if (f.exists()) return f;
        f.getParentFile().mkdirs();
        // two may ask at the same time
        File t = File.createTempFile("bell", null, f.getParentFile());
        try (FileOutputStream o = new FileOutputStream(t)) { o.write(Player.bell(k != 1)); }
        if (!t.renameTo(f)) { t.delete(); throw new IOException("No room for " + f); }
        return f;
    }
    static ParcelFileDescriptor open(long id) throws FileNotFoundException {
        if (!known(id)) throw new FileNotFoundException("No item with number " + id);
        try { return ParcelFileDescriptor.open(file((int) id - 1), ParcelFileDescriptor.MODE_READ_ONLY); } catch (FileNotFoundException e) { throw e; } catch (IOException e) { throw new FileNotFoundException("" + e); }
    }
    /** Rows with the columns of the table of files */
    static String table(SQLiteDatabase d) {
        String[] cols;
        try (Cursor c = d.rawQuery("SELECT * FROM files LIMIT 0", null)) { cols = c.getColumnNames(); }
        StringBuilder s = new StringBuilder("(");
        for (int k = 0; k < KIND.length; k++) {
            File f;
            try { f = file(k); } catch (IOException e) { android.util.Log.w("tinydroid", "bells: " + e); return "files"; }
            s.append(k > 0 ? " UNION ALL SELECT " : "SELECT ");
            for (int i = 0; i < cols.length; i++) s.append(i > 0 ? ", " : "").append(value(cols[i], k, f)).append(" AS ").append(cols[i]);
        }
        return s.append(")").toString();
    }
    private static String value(String c, int k, File f) {
        switch (c) {
            case "_id": return "" + (k + 1);
            case "_data": return Table.str(f.getPath());
            case "_display_name": return Table.str(f.getName());
            case "title": return Table.str(title(k));
            case "title_key": return Table.str(android.provider.MediaStore.Audio.keyFor(title(k)));
            case "artist": case "album": return Table.str(android.provider.MediaStore.UNKNOWN_STRING);
            case "mime_type": return Table.str(MIME);
            case "media_type": return "" + Index.AUDIO;
            case "volume_name": return "'internal'";
            case "_size": return "" + f.length();
            case "duration": return "" + (f.length() - 44) / 2 * 1000 / Player.BELL;
            case "date_added": case "date_modified": return "" + f.lastModified() / 1000;
            case "is_pending": case "is_trashed": case "is_favorite": case "is_drm": case "is_music": case "is_podcast": case "is_audiobook": case "is_download": case "is_ringtone": case "is_notification": case "is_alarm": return c.equals("is_" + KIND[k]) ? "1" : "0";
            default: return "NULL";
        }
    }
}
