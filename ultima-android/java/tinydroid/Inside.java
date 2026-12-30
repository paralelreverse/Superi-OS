package tinydroid;

import android.content.ContentValues;
import android.graphics.BitmapFactory;
import android.media.MediaMetadataRetriever;
import android.provider.MediaStore;
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;

/** What pictures, sounds and films say about themselves, as the media store has it. */
final class Inside {
    static void read(String path, int kind, long ms, String mime, int level, ContentValues v) {
        if (kind == Index.IMAGE) image(path, ms, mime, level, v); else if (kind == Index.AUDIO) audio(path, v); else if (kind == Index.VIDEO) video(path, mime, v);
    }
    /** The contents know the type better than the name, but not whether it is a picture. */
    private static void type(ContentValues v, String mime, String real) { if (real != null && mime != null && !real.equals(mime) && real.indexOf('/') == mime.indexOf('/') && real.regionMatches(0, mime, 0, real.indexOf('/') + 1)) v.put("mime_type", real); }
    private static void size(ContentValues v, long w, long h) { v.put("width", w); v.put("height", h); v.put("resolution", w + "×" + h); }
    private static void image(String path, long ms, String mime, int level, ContentValues v) {
        File f = new File(path);
        BitmapFactory.Options o = new BitmapFactory.Options(); o.inJustDecodeBounds = true;
        try (FileInputStream in = new FileInputStream(f)) { BitmapFactory.decodeFileDescriptor(in.getFD(), null, o); } catch (IOException e) { return; }
        if (o.outWidth <= 0) return;
        size(v, o.outWidth, o.outHeight);
        type(v, mime, o.outMimeType);
        if (!"image/jpeg".equals(o.outMimeType)) { v.put("orientation", 0); return; }
        Browse.Exif e = new Browse.Exif(f, true);
        v.put("orientation", e.turn);
        Long t = taken(e, ms); if (t != null) v.put("datetaken", t);
        if (level < 2) return;
        if (e.says != null) v.put("description", e.says);
        if (e.open > 0) v.put("exposure_time", Double.toString(e.open)); if (e.stop > 0) v.put("f_number", Double.toString(e.stop));
        if (e.iso > 0) v.put("iso", e.iso); if (e.scene >= 0) v.put("scene_capture_type", e.scene);
        if (e.xmp != null) { v.put("xmp", e.xmp); String x = new String(e.xmp, StandardCharsets.UTF_8); String[] k = { "document_id", "DocumentID", "instance_id", "InstanceID", "original_document_id", "OriginalDocumentID" }; for (int i = 0; i < k.length; i += 2) { String s = said(x, "xmpMM:" + k[i + 1]); if (s != null) v.put(k[i], s); } }
    }
    /** xmpMM:DocumentID="..." or <xmpMM:DocumentID>...</ */
    private static String said(String x, String name) {
        for (int i = -1; (i = x.indexOf(name, i + 1)) >= 0; ) {
            int a = i + name.length(); while (a < x.length() && x.charAt(a) <= ' ') a++;
            if (a >= x.length()) return null;
            char q = x.charAt(a);
            if (q == '=') { a++; while (a < x.length() && x.charAt(a) <= ' ') a++; if (a >= x.length()) return null; q = x.charAt(a); if (q != '"' && q != '\'') continue; } else if (q == '>') q = '<'; else continue;
            int e = x.indexOf(q, a + 1);
            return e < 0 ? null : x.substring(a + 1, e).trim();
        }
        return null;
    }
    private static final long QUARTER = 15 * 60000L, DAY = 86400000L;
    /** When a photo was taken. The clock of a camera has no zone: a satellite, or the time of the file, tells which one it was. */
    private static Long taken(Browse.Exif e, long ms) {
        long t = time(e.taken);
        if (t < 0) return null;
        if (e.sub != null) { int k = 0, n = 0; while (n < 3 && n < e.sub.length() && Character.isDigit(e.sub.charAt(n))) k = k * 10 + e.sub.charAt(n++) - '0'; for (; n > 0 && n < 3; n++) k *= 10; t += k; }
        String z = e.zone;
        if (z != null && z.length() >= 6 && (z.charAt(0) == '+' || z.charAt(0) == '-')) try { int m = Integer.parseInt(z.substring(1, 3)) * 60 + Integer.parseInt(z.substring(4, 6)); return t - (z.charAt(0) == '-' ? -m : m) * 60000L; } catch (NumberFormatException x) { }
        for (long real : new long[] { e.gps, ms }) if (real > 0 && Math.abs(real - t) < DAY) return t + Math.round((double) (real - t) / QUARTER) * QUARTER;
        return null;
    }
    /** 2020:02:03 04:05:06 as if it were in Greenwich, or -1 */
    static long time(String s) {
        if (s == null || s.length() < 19) return -1;
        try {
            int[] n = new int[6]; for (int i = 0; i < 6; i++) n[i] = i == 0 ? Integer.parseInt(s.substring(0, 4)) : Integer.parseInt(s.substring(2 + 3 * i, 4 + 3 * i));
            return n[0] < 1900 || n[1] < 1 || n[1] > 12 || n[2] < 1 || n[2] > 31 ? -1 : java.time.LocalDate.of(n[0], n[1], n[2]).toEpochDay() * DAY + (n[3] * 3600 + n[4] * 60 + n[5]) * 1000L;
        } catch (NumberFormatException | java.time.DateTimeException e) { return -1; }
    }

    private static final Object[] TAGS = { "duration", 9, "title", 7, "artist", 2, "album", 1, "album_artist", 13, "composer", 4, "genre", 6, "author", 3, "writer", 11, "compilation", 15, "cd_track_number", 0, "disc_number", 14, "num_tracks", 10, "bitrate", 20 };
    private static HashMap<String, String> tags(MediaMetadataRetriever r) { HashMap<String, String> m = new HashMap<>(); for (int i = 0; i < TAGS.length; i += 2) { String s = r.extractMetadata((Integer) TAGS[i + 1]); if (s != null && !s.trim().isEmpty()) m.put((String) TAGS[i], s); } return m; }
    private static long first(String s) { int i = 0; while (s != null && i < s.length() && i < 9 && s.charAt(i) >= '0' && s.charAt(i) <= '9') i++; return i == 0 ? 0 : Long.parseLong(s.substring(0, i)); }
    /** A number for a name that is always the same */
    private static long hash(String s) { long h = 0xcbf29ce484222325L; for (int i = 0; i < s.length(); i++) h = (h ^ s.charAt(i)) * 0x100000001b3L; h ^= h >>> 29; return h & Long.MAX_VALUE; }
    private static void audio(String path, ContentValues v) {
        HashMap<String, String> m = new HashMap<>();
        String year = null;
        try (MediaMetadataRetriever r = new MediaMetadataRetriever()) { r.setDataSource(path); m = tags(r); year = r.extractMetadata(8); if (year == null) year = r.extractMetadata(5); } catch (RuntimeException e) { }
        for (Map.Entry<String, String> e : m.entrySet()) v.put(e.getKey(), e.getValue());
        String dir = path.substring(0, path.lastIndexOf('/')), n = path.substring(path.lastIndexOf('/') + 1), artist = m.get("artist"), album = m.get("album"), title = m.get("title");
        String[] k = Index.marked(n); if (k != null) n = k[2];
        if (title == null) v.put("title", title = n.lastIndexOf('.') > 0 ? n.substring(0, n.lastIndexOf('.')) : n);
        if (artist == null) v.put("artist", artist = MediaStore.UNKNOWN_STRING);
        if (album == null) v.put("album", album = dir.equals(Index.ROOT) ? MediaStore.UNKNOWN_STRING : dir.substring(dir.lastIndexOf('/') + 1));
        long y = first(year), t = first(m.get("cd_track_number")), disc = first(m.get("disc_number"));
        if (y > 0) v.put("year", y); if (t > 0) v.put("track", disc * 1000 + t);
        keys(path, v);
    }
    private static String or(String s) { return s != null ? s : MediaStore.UNKNOWN_STRING; }
    /** What sounds are sorted and gathered by, from what {v} says about one */
    static void keys(String path, ContentValues v) {
        String dir = path.substring(0, path.lastIndexOf('/')), by = v.getAsString("album_artist"), genre = v.getAsString("genre"), ak = MediaStore.Audio.keyFor(or(v.getAsString("artist"))), bk = MediaStore.Audio.keyFor(or(v.getAsString("album")));
        v.put("title_key", MediaStore.Audio.keyFor(or(v.getAsString("title"))));
        v.put("artist_key", ak); v.put("artist_id", hash(ak + 0));
        // two albums of one name are one if the same person made them, or they lie in one folder
        v.put("album_key", bk); v.put("album_id", hash(bk + hash(by != null ? by : dir)));
        if (genre != null) { String g = MediaStore.Audio.keyFor(genre); v.put("genre_key", g); v.put("genre_id", hash(g + 0)); }
    }
    private static void video(String path, String mime, ContentValues v) {
        try (MediaMetadataRetriever r = new MediaMetadataRetriever()) {
            r.setDataSource(path);
            for (Map.Entry<String, String> e : tags(r).entrySet()) v.put(e.getKey(), e.getValue());
            String w = r.extractMetadata(18), h = r.extractMetadata(19), turn = r.extractMetadata(24), date = r.extractMetadata(5);
            if (w != null && h != null) size(v, first(w), first(h));
            if (turn != null) v.put("orientation", first(turn));
            type(v, mime, r.extractMetadata(12));
            // 20261226T170109.000Z; files that do not know say 1904
            if (date != null && date.length() >= 15) { long t = time(date.substring(0, 4) + ":" + date.substring(4, 6) + ":" + date.substring(6, 8) + " " + date.substring(9, 11) + ":" + date.substring(11, 13) + ":" + date.substring(13, 15)); if (t > 0) v.put("datetaken", t); }
            Object[] k = { "capture_framerate", 25, "color_standard", 35, "color_transfer", 36, "color_range", 37 };
            for (int i = 0; i < k.length; i += 2) { String s = r.extractMetadata((Integer) k[i + 1]); if (s != null) v.put((String) k[i], s); }
        } catch (RuntimeException e) { }
    }
}
