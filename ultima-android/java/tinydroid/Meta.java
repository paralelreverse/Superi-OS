// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Matrix;
import android.graphics.Paint;
import android.media.MediaDataSource;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.media.MediaMetadataRetriever;
import android.os.IBinder;
import android.system.ErrnoException;
import android.system.Os;
import java.io.FileDescriptor;
import java.io.FileInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.charset.Charset;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/** MediaMetadataRetriever: what a file with pictures or sound says about itself. Its native methods end up here, in static methods of the same name. */
final class Meta {
    private static final Peers<Meta> all = new Peers<>(MediaMetadataRetriever.class);
    /** The tags of ID3 that Android has numbers for, the short names are those of version 2.2 */
    private static final Map<String, Integer> TAGS = new HashMap<>();
    static {
        Object[] t = { "TIT2", 7, "TT2", 7, "TPE1", 2, "TP1", 2, "TALB", 1, "TAL", 1, "TPE2", 13, "TP2", 13, "TCOM", 4, "TCM", 4, "TCON", 6, "TCO", 6, "TYER", 8, "TDRC", 8, "TYE", 8, "TRCK", 0, "TRK", 0, "TPOS", 14, "TPA", 14 };
        for (int i = 0; i < t.length; i += 2) TAGS.put((String) t[i], (Integer) t[i + 1]);
    }
    private final Map<Integer, String> v = new HashMap<>();
    private byte[] picture;
    private static Meta of(MediaMetadataRetriever r) { return all.get(r, "the retriever is released"); }

    static void native_setup(MediaMetadataRetriever r) { all.put(r, new Meta()); }
    static void native_finalize(MediaMetadataRetriever r) { release(r); }
    static void release(MediaMetadataRetriever r) { Meta m = all.remove(r); if (m != null) synchronized (m) { m.gone = true; m.shut(); } }
    /** As in Extract */
    private boolean gone;
    static String nativeExtractMetadata(MediaMetadataRetriever r, int key) { return of(r).v.get(key); }
    static byte[] getEmbeddedPicture(MediaMetadataRetriever r, int type) { return of(r).picture; }
    static void setDataSource(MediaMetadataRetriever r, FileDescriptor fd, long off, long len) {
        try { long size = Os.fstat(fd).st_size; of(r).open(new Player.Fd(fd, off, Math.min(len, Math.max(0, size - off)))); } catch (ErrnoException | IOException e) { throw failed(e); }
    }
    static void _setDataSource(MediaMetadataRetriever r, MediaDataSource s) { try { of(r).open(new Player.App(s)); } catch (IOException e) { throw failed(e); } }
    static void _setDataSource(MediaMetadataRetriever r, IBinder http, String path, String[] keys, String[] values) {
        try {
            if (path.startsWith("http://") || path.startsWith("https://")) { of(r).open(Extract.web(path, keys, values)); return; }
            try (FileInputStream f = new FileInputStream(path.startsWith("file://") ? android.net.Uri.parse(path).getPath() : path)) { of(r).open(new Player.Fd(f.getFD(), 0, f.getChannel().size())); }
        } catch (IOException e) { throw failed(e); }
    }
    private static RuntimeException failed(Exception e) { return new RuntimeException("setDataSource failed: status = 0x80000000", e); }

    // ---- pictures of a video ----
    /** Stays open for them. A file with nothing but sound is done with after its tags. */
    private Extract film;
    private synchronized void shut() { if (film != null) film.close(); film = null; }
    static Bitmap _getFrameAtTime(MediaMetadataRetriever r, long us, int option, int w, int h, MediaMetadataRetriever.BitmapParams p) {
        List<Bitmap> l = of(r).pictures(us, option, 1, w, h, p);
        return l.isEmpty() ? null : l.get(0);
    }
    static List<Bitmap> _getFrameAtIndex(MediaMetadataRetriever r, int i, int n, MediaMetadataRetriever.BitmapParams p) {
        Meta m = of(r);
        synchronized (m) {
            Extract.Track t = m.video();
            if (t == null || !m.v.containsKey(MediaMetadataRetriever.METADATA_KEY_VIDEO_FRAME_COUNT)) return null;
            // they are counted as they are seen, and lie in the file as they are decoded
            long[] at = new long[Integer.parseInt(m.v.get(MediaMetadataRetriever.METADATA_KEY_VIDEO_FRAME_COUNT))];
            t.seek(0, MediaExtractor.SEEK_TO_PREVIOUS_SYNC);
            for (int k = 0; k < at.length; k++, t.next()) at[k] = t.time();
            Arrays.sort(at);
            return m.pictures(at[i], MediaMetadataRetriever.OPTION_CLOSEST, n, 0, 0, p);
        }
    }
    static Bitmap _getImageAtIndex(MediaMetadataRetriever r, int i, MediaMetadataRetriever.BitmapParams p) { return null; }
    static Bitmap getThumbnailImageAtIndex(MediaMetadataRetriever r, int i, MediaMetadataRetriever.BitmapParams p, int size, int most) { return null; }
    private Extract.Track video() { if (film != null) for (Extract.Track t : film.tracks) if (((String) t.format.get(MediaFormat.KEY_MIME)).startsWith("video/")) return t; return null; }
    /** The picture that says most about it, as Android guesses: the one among the first that takes the most room */
    private static long telling(Extract.Track t) {
        t.seek(0, MediaExtractor.SEEK_TO_PREVIOUS_SYNC);
        long at = 0; int most = -1;
        for (int k = 0, keys = 0; k < 5000 && keys < 20 && t.time() >= 0; k++, t.next()) if (t.flags() != 0) { keys++; if (t.size() > most) { most = t.size(); at = t.time(); } }
        return at;
    }
    private synchronized List<Bitmap> pictures(long us, int option, int n, int w, int h, MediaMetadataRetriever.BitmapParams p) {
        List<Bitmap> l = new ArrayList<>();
        Extract.Track t = video();
        // only of what somebody here can decode
        if (t == null || !MediaFormat.MIMETYPE_VIDEO_AVC.equals(t.format.get(MediaFormat.KEY_MIME)) && !MediaFormat.MIMETYPE_VIDEO_HEVC.equals(t.format.get(MediaFormat.KEY_MIME))) return l;
        if (us < 0) { us = telling(t); option = MediaMetadataRetriever.OPTION_PREVIOUS_SYNC; }
        boolean near = option == MediaMetadataRetriever.OPTION_CLOSEST;
        t.seek(us, near ? MediaExtractor.SEEK_TO_PREVIOUS_SYNC : option);
        long d = Codec.open(MediaFormat.MIMETYPE_VIDEO_HEVC.equals(t.format.get(MediaFormat.KEY_MIME)) ? 1 : 0), before = 0;
        ByteBuffer b = ByteBuffer.allocateDirect((Integer) t.format.get(MediaFormat.KEY_MAX_INPUT_SIZE));
        long at = ((sun.nio.ch.DirectBuffer) b).address();
        try {
            for (int k = 0; k < 2; k++) { ByteBuffer set = (ByteBuffer) t.format.get("csd-" + k); if (set == null) continue; byte[] c = set.array(); ByteBuffer o = ByteBuffer.allocateDirect(c.length); o.put(c); Codec.push(d, ((sun.nio.ch.DirectBuffer) o).address(), c.length, 0); while (!Codec.work(d, 300)) Thread.yield(); }
            for (boolean last = false; !last && l.size() < n; ) {
                if (t.time() >= 0) { if (t.size() > b.capacity()) throw new IOException("a sample that is too large"); t.read(b, 0); Codec.push(d, at, t.size(), t.time()); t.next(); }
                // the one at a sync sample needs no other one
                if (t.time() < 0 || !near) { last = true; Codec.drain(d); }
                while (!Codec.work(d, 300)) Thread.yield();
                for (long f; (f = Codec.next(d)) != 0; ) {
                    long a = Codec.time(f);
                    if (l.size() == n || near && a < us) { if (before != 0) Codec.free(before); before = f; continue; }
                    if (l.isEmpty() && before != 0 && us - Codec.time(before) < a - us) { l.add(bitmap(before, w, h, p)); if (n == 1) { Codec.free(f); continue; } }
                    l.add(bitmap(f, w, h, p));
                    Codec.free(f);
                }
            }
            if (l.isEmpty() && before != 0) l.add(bitmap(before, w, h, p));
        } catch (IOException e) { /* it ends early: what there is of it */ } finally { if (before != 0) Codec.free(before); Codec.close(d); }
        return l;
    }
    /** As it is seen: turned the way the file says, and no larger than somebody wants it */
    private Bitmap bitmap(long f, int w, int h, MediaMetadataRetriever.BitmapParams p) {
        int[] s = Codec.size(f);
        int turn = Integer.parseInt(v.get(24)), a = turn % 180 == 0 ? s[4] : s[5], b = turn % 180 == 0 ? s[5] : s[4];
        if (w <= 0 || h <= 0) { w = a; h = b; } else { float k = Math.min((float) w / a, (float) h / b); w = Math.max(1, Math.round(a * k)); h = Math.max(1, Math.round(b * k)); }
        Bitmap.Config c = p != null && p.getPreferredConfig() == Bitmap.Config.RGB_565 ? Bitmap.Config.RGB_565 : Bitmap.Config.ARGB_8888;
        Bitmap o = Bitmap.createBitmap(w, h, c), i = Codec.picture(f);
        Matrix m = new Matrix();
        m.setTranslate(-s[4] / 2f, -s[5] / 2f); m.postRotate(turn); m.postScale((float) w / a, (float) h / b); m.postTranslate(w / 2f, h / 2f);
        new Canvas(o).drawBitmap(i, m, new Paint(Paint.FILTER_BITMAP_FLAG));
        i.recycle();
        if (p != null) try { java.lang.reflect.Field k = p.getClass().getDeclaredField("outActualConfig"); k.setAccessible(true); k.set(p, c); } catch (ReflectiveOperationException e) { }
        return o;
    }

    private synchronized void open(Player.Source s) throws IOException {
        shut();
        if (gone) { s.close(); throw new IOException("the retriever is released"); }
        v.clear();
        picture = null;
        Extract x = new Extract();
        try {
            x.open(s);
            long us = 0;
            String mime = null;
            for (Extract.Track t : x.tracks) {
                boolean video = ((String) t.format.get(MediaFormat.KEY_MIME)).startsWith("video/");
                us = Math.max(us, ((Number) t.format.get(MediaFormat.KEY_DURATION)).longValue());
                v.put(video ? 17 : 16, "yes");
                if (video) { mime = "video/mp4"; Object turn = t.format.get(MediaFormat.KEY_ROTATION); v.put(18, "" + t.format.get(MediaFormat.KEY_WIDTH)); v.put(19, "" + t.format.get(MediaFormat.KEY_HEIGHT)); v.put(24, turn == null ? "0" : "" + turn); v.put(MediaMetadataRetriever.METADATA_KEY_VIDEO_FRAME_COUNT, "" + x.samples()); }
                else { v.put(38, "" + t.format.get(MediaFormat.KEY_SAMPLE_RATE)); if (mime == null) mime = "audio/mp4"; if (!x.film()) { mime = (String) t.format.get(MediaFormat.KEY_MIME); mime = mime.equals("audio/vorbis") || mime.equals("audio/opus") ? "application/ogg" : mime.equals("audio/raw") ? "audio/x-wav" : mime; } }
            }
            if (x.mkv != null) { mime = x.mkv.web ? "video/webm" : "video/x-matroska"; v.remove(MediaMetadataRetriever.METADATA_KEY_VIDEO_FRAME_COUNT); }
            v.put(9, "" + (us + 500) / 1000); v.put(10, "" + x.tracks.length); v.put(12, mime);
            if (us > 0) v.put(20, "" + (long) (s.size() * 8e6 / us));
            tags(s);
            if (v.containsKey(17)) { film = x; x = null; }
        } finally { if (x != null) x.close(); }
    }
    /** Names of what is in Vorbis comments, and of the boxes of iTunes */
    private static final Map<String, Integer> NAMES = new HashMap<>();
    static {
        Object[] t = { "TITLE", 7, "ARTIST", 2, "ALBUM", 1, "ALBUMARTIST", 13, "ALBUM ARTIST", 13, "COMPOSER", 4, "GENRE", 6, "DATE", 8, "YEAR", 8, "TRACKNUMBER", 0, "DISCNUMBER", 14, "\u00a9nam", 7, "\u00a9ART", 2, "\u00a9alb", 1, "aART", 13, "\u00a9wrt", 4, "\u00a9gen", 6, "\u00a9day", 8, "trkn", 0, "disk", 14 };
        for (int i = 0; i < t.length; i += 2) NAMES.put((String) t[i], (Integer) t[i + 1]);
    }
    private static int be(byte[] b, int o) { return (b[o] & 255) << 24 | (b[o + 1] & 255) << 16 | (b[o + 2] & 255) << 8 | b[o + 3] & 255; }
    private static final int MOST = 16 << 20;
    /** Whatever the file says about itself, each kind in its own way. What is wrong in it is left out. */
    private void tags(Player.Source s) throws IOException {
        byte[] h = new byte[12];
        if (!s.read(0, h, 12)) return;
        try {
            if (h[0] == 'I' && h[1] == 'D' && h[2] == '3') id3(s);
            else if (be(h, 0) == 0x4f676753) ogg(s);
            else if (be(h, 0) == 0x664c6143) flac(s, 4);
            else if (be(h, 4) == 0x66747970) mp4(s);
        } catch (IndexOutOfBoundsException | IllegalArgumentException | java.nio.BufferUnderflowException e) { }
    }
    private void flac(Player.Source s, long at) throws IOException {
        byte[] h = new byte[4];
        for (boolean last = false; !last && s.read(at, h, 4); ) {
            int n = be(h, 0) & 0xffffff, kind = h[0] & 127;
            last = h[0] < 0; at += 4;
            if ((kind == 4 || kind == 6) && n < MOST) { byte[] d = new byte[n]; if (!s.read(at, d, n)) return; if (kind == 4) comments(d, 0); else block(d); }
            at += n;
        }
    }
    /** A picture as FLAC has it: its kind, what it is, a description, four numbers, and then itself */
    private void block(byte[] d) {
        ByteBuffer b = ByteBuffer.wrap(d);
        b.getInt(); b.position(b.getInt() + b.position()); b.position(b.getInt() + b.position() + 16);
        int n = b.getInt();
        if (picture == null && n >= 0) picture = Arrays.copyOfRange(d, b.position(), b.position() + Math.min(n, b.remaining()));
    }
    /** The second packet of the first stream: Vorbis and Opus have their comments there */
    private void ogg(Player.Source s) throws IOException {
        java.io.ByteArrayOutputStream o = new java.io.ByteArrayOutputStream();
        byte[] h = new byte[27], l = new byte[255];
        int packet = 0, serial = 0;
        for (long at = 0; o.size() < MOST && s.read(at, h, 27) && be(h, 0) == 0x4f676753; ) {
            int n = h[26] & 255;
            if (!s.read(at + 27, l, n)) return;
            if (at == 0) serial = be(h, 14);
            int all = 0;
            for (int i = 0; i < n; i++) all += l[i] & 255;
            if (be(h, 14) == serial) {
                byte[] d = new byte[all];
                if (!s.read(at + 27 + n, d, all)) return;
                for (int i = 0, p = 0; i < n; i++) {
                    int k = l[i] & 255;
                    if (packet == 1) o.write(d, p, k);
                    p += k;
                    if (k < 255 && packet++ == 1) { byte[] c = o.toByteArray(); comments(c, c[0] == 3 ? 7 : 8); return; }
                }
            }
            at += 27 + n + all;
        }
    }
    private void comments(byte[] d, int at) {
        ByteBuffer b = ByteBuffer.wrap(d).order(java.nio.ByteOrder.LITTLE_ENDIAN);
        b.position(at); b.position(b.getInt() + b.position());
        for (int n = b.getInt(); n > 0; n--) {
            int l = b.getInt(), p = b.position();
            b.position(p + l);
            String c = new String(d, p, l, StandardCharsets.UTF_8);
            int e = c.indexOf('=');
            if (e < 0) continue;
            String k = c.substring(0, e).toUpperCase(java.util.Locale.ROOT);
            if (k.equals("METADATA_BLOCK_PICTURE")) { block(android.util.Base64.decode(c.substring(e + 1), 0)); continue; }
            Integer i = NAMES.get(k);
            if (i != null && !v.containsKey(i)) v.put(i, c.substring(e + 1).trim());
        }
    }
    /** Where the inside of a box begins and ends: {from, to}. Null: there is none. */
    private static long[] box(Player.Source s, long at, long end, int name) throws IOException {
        byte[] h = new byte[16];
        while (at + 8 <= end && s.read(at, h, 8)) {
            long n = be(h, 0) & 0xffffffffL, head = 8;
            if (n == 1) { if (!s.read(at, h, 16)) return null; n = (long) be(h, 8) << 32 | be(h, 12) & 0xffffffffL; head = 16; } else if (n == 0) n = end - at;
            if (n < head || n > end - at) return null;
            if (be(h, 4) == name) return new long[] { at + head, at + n };
            at += n;
        }
        return null;
    }
    private void mp4(Player.Source s) throws IOException {
        long[] b = { 0, s.size() };
        for (int n : new int[] { 0x6d6f6f76 /* moov */, 0x75647461 /* udta */, 0x6d657461 /* meta */, 0x696c7374 /* ilst */ }) {
            b = box(s, b[0], b[1], n);
            if (b == null) return;
            if (n == 0x6d657461) b[0] += 4;
        }
        int n = (int) Math.min(MOST, b[1] - b[0]);
        byte[] d = new byte[n];
        if (!s.read(b[0], d, n)) return;
        // each has a box "data" inside: its size and name, what it is, a language, and then itself
        for (int at = 0, l; at + 24 <= n && (l = be(d, at)) >= 8 && l <= n - at; at += l) {
            if (l < 24 || be(d, at + 12) != 0x64617461) continue;
            int p = at + 24, e = Math.min(at + l, at + 8 + be(d, at + 8));
            String k = new String(d, at + 4, 4, StandardCharsets.ISO_8859_1);
            if (e <= p) continue;
            if (k.equals("covr")) { if (picture == null) picture = Arrays.copyOfRange(d, p, e); continue; }
            Integer i = NAMES.get(k);
            if (i == null) continue;
            if (k.equals("trkn") || k.equals("disk")) { int a = (d[p + 2] & 255) << 8 | d[p + 3] & 255, of = e - p < 6 ? 0 : (d[p + 4] & 255) << 8 | d[p + 5] & 255; if (a > 0) v.put(i, of > 0 ? a + "/" + of : "" + a); }
            else v.put(i, new String(d, p, e - p, StandardCharsets.UTF_8).trim());
        }
    }
    /** What stands in front of an MP3 file: ID3, versions 2.2 to 2.4 */
    private void id3(Player.Source s) throws IOException {
        byte[] h = new byte[10];
        if (!s.read(0, h, 10)) return;
        int n = seven(h, 6), name = h[3] == 2 ? 3 : 4, head = h[3] == 2 ? 6 : 10;
        if (n > 16 << 20) return;
        byte[] d = new byte[n];
        if (!s.read(10, d, n)) return;
        for (int at = 0; at + head < n && d[at] != 0; ) {
            String id = new String(d, at, name, StandardCharsets.ISO_8859_1);
            int l = h[3] == 2 ? (d[at + 3] & 255) << 16 | (d[at + 4] & 255) << 8 | d[at + 5] & 255 : h[3] == 4 ? seven(d, at + 4) : (d[at + 4] & 255) << 24 | (d[at + 5] & 255) << 16 | (d[at + 6] & 255) << 8 | d[at + 7] & 255;
            at += head;
            if (l <= 0 || l > n - at) break;
            Integer k = TAGS.get(id);
            if (k != null) v.put(k, text(d, at + 1, at + l, d[at]));
            else if (picture == null && (id.equals("APIC") || id.equals("PIC"))) {
                // its kind, a number, a description, and then the picture
                int p = at + 1;
                if (name == 3) p += 3; else { while (p < at + l && d[p] != 0) p++; p++; }
                p++;
                boolean wide = d[at] == 1 || d[at] == 2;
                while (p < at + l && (d[p] != 0 || wide && (p + 1 >= at + l || d[p + 1] != 0))) p += wide ? 2 : 1;
                p += wide ? 2 : 1;
                if (p < at + l) picture = Arrays.copyOfRange(d, p, at + l);
            }
            at += l;
        }
    }
    private static int seven(byte[] b, int o) { return (b[o] & 127) << 21 | (b[o + 1] & 127) << 14 | (b[o + 2] & 127) << 7 | b[o + 3] & 127; }
    private static String text(byte[] d, int a, int e, int kind) {
        Charset c = kind == 1 ? StandardCharsets.UTF_16 : kind == 2 ? StandardCharsets.UTF_16BE : kind == 3 ? StandardCharsets.UTF_8 : StandardCharsets.ISO_8859_1;
        String s = new String(d, a, e - a, c);
        int z = s.indexOf(0);
        return (z < 0 ? s : s.substring(0, z)).trim();
    }
}
