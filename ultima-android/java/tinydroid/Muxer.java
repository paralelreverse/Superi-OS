// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.media.MediaCodec;
import android.media.MediaFormat;
import android.os.ParcelFileDescriptor;
import java.io.ByteArrayOutputStream;
import java.io.FileDescriptor;
import java.io.FileOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.channels.FileChannel;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.HashMap;

/**
 * MediaMuxer: puts samples that are compressed already into an MP4 or WebM file. Its native methods end up here, in static methods of the same name. Samples go to the file as they
 * come; of each only its size and its time stay in memory until the end, when the tables are written.
 */
final class Muxer {
    private static final int MP4 = 0, WEBM = 1, GP3 = 2;
    /** Bytes in the order of these files */
    private static final class Out extends ByteArrayOutputStream {
        Out n(long v, int bytes) { for (int i = bytes - 1; i >= 0; i--) write((int) (v >> 8 * i)); return this; }
        Out i(int... v) { for (int x : v) n(x, 4); return this; }
        Out s(int... v) { for (int x : v) n(x, 2); return this; }
        Out t(String s) { for (int i = 0; i < s.length(); i++) write(s.charAt(i)); return this; }
        Out b(byte[] b) { write(b, 0, b.length); return this; }
    }
    private static byte[] box(String name, Object... in) { Out o = new Out(); o.i(0).t(name); for (Object x : in) o.b(x instanceof Out ? ((Out) x).toByteArray() : (byte[]) x); byte[] b = o.toByteArray(); for (int i = 0; i < 4; i++) b[i] = (byte) (b.length >> 24 - 8 * i); return b; }
    private static byte[] cat(ArrayList<byte[]> l) { Out o = new Out(); for (byte[] b : l) o.b(b); return o.toByteArray(); }
    /** An element of WebM: its number, how long it is, what is in it */
    private static byte[] el(int id, byte[] in) { Out o = new Out(); o.n(id, id < 0 || id > 0xffffff ? 4 : id > 0xffff ? 3 : id > 0xff ? 2 : 1).n(1L << 56 | in.length, 8).b(in); return o.toByteArray(); }
    private static byte[] el(int id, long v) { return el(id, new Out().n(v, 8).toByteArray()); }
    private static byte[] el(int id, String s) { return el(id, new Out().t(s).toByteArray()); }

    private final class Track {
        final HashMap<String, Object> f; final String mime; final boolean video, nal; final int scale;
        byte[] csd0, csd1, csd2;
        int n; int[] size = new int[64]; long[] time = new long[64]; final ArrayList<Integer> key = new ArrayList<>();
        /** Where samples that follow each other begin, and the first of them */
        final ArrayList<long[]> chunks = new ArrayList<>(); long next = -1, end = -1;
        Track(HashMap<String, Object> f) {
            this.f = f; mime = (String) f.get(MediaFormat.KEY_MIME); video = mime.startsWith("video/"); nal = mime.equals(MediaFormat.MIMETYPE_VIDEO_AVC) || mime.equals(MediaFormat.MIMETYPE_VIDEO_HEVC);
            scale = video ? 90000 : num(MediaFormat.KEY_SAMPLE_RATE, 44100); csd0 = bytes("csd-0"); csd1 = bytes("csd-1"); csd2 = bytes("csd-2");
        }
        int num(String k, int other) { Object o = f.get(k); return o instanceof Number ? ((Number) o).intValue() : other; }
        private byte[] bytes(String k) { Object o = f.get(k); if (!(o instanceof ByteBuffer)) return null; ByteBuffer b = ((ByteBuffer) o).duplicate(); b.rewind(); byte[] r = new byte[b.remaining()]; b.get(r); return r; }
        void add(int len, long us, boolean sync, long at) {
            if (n == size.length) { size = Arrays.copyOf(size, n * 2); time = Arrays.copyOf(time, n * 2); }
            size[n] = len; time[n] = us; if (sync) key.add(n + 1);
            if (at != next) chunks.add(new long[] { at, n });
            next = at + len; n++;
        }
        long ticks(long us) { return Math.floorDiv((us - first) * scale + 500000, 1000000L); }

        // ---- MP4 ----
        private byte[] entry() {
            Out o = new Out(); o.i(0).s(0, 1);
            if (video) {
                int w = num(MediaFormat.KEY_WIDTH, 0), h = num(MediaFormat.KEY_HEIGHT, 0);
                o.i(0, 0, 0, 0).s(w, h).i(0x480000, 0x480000, 0).s(1).b(new byte[32]).s(24, -1);
                switch (mime) {
                    case MediaFormat.MIMETYPE_VIDEO_AVC: return box("avc1", o, box("avcC", avc()));
                    case MediaFormat.MIMETYPE_VIDEO_HEVC: return box("hvc1", o, box("hvcC", hevc()));
                    case MediaFormat.MIMETYPE_VIDEO_H263: return box("s263", o, box("d263", new Out().t("tiny").n(10, 3)));
                    default: return box("mp4v", o, esds(0x20, 0x11));
                }
            }
            boolean amr = mime.startsWith("audio/3gpp") || mime.equals(MediaFormat.MIMETYPE_AUDIO_AMR_WB);
            o.i(0, 0).s(amr ? 1 : num(MediaFormat.KEY_CHANNEL_COUNT, 2), 16, 0, 0).i(scale > 65535 ? 0 : scale << 16);
            if (amr) return box(mime.equals(MediaFormat.MIMETYPE_AUDIO_AMR_WB) ? "sawb" : "samr", o, box("damr", new Out().t("tiny").n(0, 1).s(0x83ff).s(1)));
            return box("mp4a", o, esds(0x40, 0x15));
        }
        private byte[] esds(int object, int stream) {
            byte[] c = csd0 == null ? new byte[0] : csd0; int rate = num(MediaFormat.KEY_BIT_RATE, 128000);
            return box("esds", new Out().i(0).n(3, 1).n(23 + c.length, 1).s(0).n(0, 1).n(4, 1).n(15 + c.length, 1).n(object, 1).n(stream, 1).n(0, 3).i(rate, rate).n(5, 1).n(c.length, 1).b(c).n(0x060102, 3));
        }
        private byte[] avc() {
            ArrayList<byte[]> s = new ArrayList<>(), p = new ArrayList<>();
            for (byte[] c : new byte[][] { csd0, csd1 }) if (c != null) for (byte[] u : units(c)) if ((u[0] & 31) == 7) s.add(u); else if ((u[0] & 31) == 8) p.add(u);
            if (s.isEmpty() || p.isEmpty()) throw new IllegalStateException("no csd-0 and csd-1");
            byte[] a = s.get(0); Out o = new Out(); o.n(1, 1).n(a[1], 1).n(a[2], 1).n(a[3], 1).n(0xff, 1).n(0xe0 | s.size(), 1);
            for (byte[] u : s) o.s(u.length).b(u);
            o.n(p.size(), 1); for (byte[] u : p) o.s(u.length).b(u);
            return o.toByteArray();
        }
        private byte[] hevc() {
            if (csd0 == null) throw new IllegalStateException("no csd-0");
            ArrayList<byte[]> l = units(csd0); byte[] sps = null; for (byte[] u : l) if ((u[0] >> 1 & 63) == 33) sps = u;
            if (sps == null) throw new IllegalStateException("no parameters in csd-0");
            // without the bytes that only keep start codes out
            Out c = new Out(); for (int i = 0; i < sps.length; i++) if (i < 2 || sps[i] != 3 || sps[i - 1] != 0 || sps[i - 2] != 0) c.write(sps[i]);
            Out o = new Out(); o.n(1, 1).b(Arrays.copyOfRange(c.toByteArray(), 3, 15)).s(0xf000).n(0xfc, 1).n(0xfd, 1).n(0xf8, 1).n(0xf8, 1).s(0).n(0x0f, 1);
            int[] kinds = { 32, 33, 34 }; o.n(3, 1);
            for (int k : kinds) { int n = 0; for (byte[] u : l) if ((u[0] >> 1 & 63) == k) n++; o.n(0x80 | k, 1).s(n); for (byte[] u : l) if ((u[0] >> 1 & 63) == k) o.s(u.length).b(u); }
            return o.toByteArray();
        }
        /** How long it is, in thousandths of a second */
        long last() { long most = 0; for (int i = 0; i < n; i++) most = Math.max(most, time[i]); long d = n > 1 ? (most - least()) / (n - 1) : 0; return (Math.max(end, most + d) - first) / 1000; }
        long least() { long l = Long.MAX_VALUE; for (int i = 0; i < n; i++) l = Math.min(l, time[i]); return l; }
        byte[] trak(int id) {
            // samples come in the order in which they are decoded. When that is follows from the times of all of them in order, early enough for the one that is shown soonest after it
            long[] shown = new long[n], when = new long[n]; for (int i = 0; i < n; i++) shown[i] = ticks(time[i]);
            System.arraycopy(shown, 0, when, 0, n); Arrays.sort(when); long early = 0; for (int i = 0; i < n; i++) early = Math.max(early, when[i] - shown[i]);
            long start = n > 0 ? when[0] : 0, whole = last() * scale / 1000 - start; boolean order = early > 0; for (int i = 0; i < n && !order; i++) order = shown[i] != when[i];
            Out stts = new Out(), ctts = new Out(), stsz = new Out(), stsc = new Out(), co = new Out(), stss = new Out(); int runs = 0, offs = 0, sc = 0;
            for (int i = 0, k; i < n; i = k) { long d = i + 1 < n ? when[i + 1] - when[i] : Math.max(whole - (when[i] - start), 0); for (k = i + 1; k < n && (k + 1 < n ? when[k + 1] - when[k] : Math.max(whole - (when[k] - start), 0)) == d; k++) { } stts.i(k - i, (int) d); runs++; }
            if (order) for (int i = 0, k; i < n; i = k) { long d = shown[i] - when[i] + early; for (k = i + 1; k < n && shown[k] - when[k] + early == d; k++) { } ctts.i(k - i, (int) d); offs++; }
            for (int i = 0; i < n; i++) stsz.i(size[i]);
            boolean far = !chunks.isEmpty() && chunks.get(chunks.size() - 1)[0] > 0xffffffffL; long before = -1;
            for (int i = 0; i < chunks.size(); i++) { long[] c = chunks.get(i); long many = (i + 1 < chunks.size() ? chunks.get(i + 1)[1] : n) - c[1]; if (many != before) { stsc.i(i + 1, (int) many, 1); sc++; } before = many; co.n(c[0], far ? 8 : 4); }
            for (int k : key) stss.i(k);
            int w = num(MediaFormat.KEY_WIDTH, 0), h = num(MediaFormat.KEY_HEIGHT, 0), turn = video ? turned : 0;
            int[] m = turn == 90 ? new int[] { 0, 0x10000, -0x10000, 0, h << 16, 0 } : turn == 180 ? new int[] { -0x10000, 0, 0, -0x10000, w << 16, h << 16 } : turn == 270 ? new int[] { 0, -0x10000, 0x10000, 0, 0, w << 16 } : new int[] { 0x10000, 0, 0, 0x10000, 0, 0 };
            long ms = whole * 1000 / scale, late = start * 1000 / scale;
            Out edits = new Out(); edits.i(0, late > 0 ? 2 : 1); if (late > 0) edits.i((int) late, -1, 0x10000); edits.i((int) ms, (int) early, 0x10000);
            byte[] stbl = box("stbl", box("stsd", new Out().i(0, 1), entry()), box("stts", new Out().i(0, runs), stts), order ? box("ctts", new Out().i(0, offs), ctts) : new byte[0], video && key.size() < n ? box("stss", new Out().i(0, key.size()), stss) : new byte[0],
                box("stsz", new Out().i(0, 0, n), stsz), box("stsc", new Out().i(0, sc), stsc), box(far ? "co64" : "stco", new Out().i(0, chunks.size()), co));
            return box("trak", box("tkhd", new Out().i(7, 0, 0, id, 0, (int) (ms + late), 0, 0).s(0, 0, video ? 0 : 0x100, 0).i(m[0], m[1], 0, m[2], m[3], 0, m[4], m[5], 0x40000000, w << 16, h << 16)), box("edts", box("elst", edits)),
                box("mdia", box("mdhd", new Out().i(0, 0, 0, scale, (int) whole).s(0x55c4, 0)), box("hdlr", new Out().i(0, 0).t(video ? "vide" : "soun").i(0, 0, 0).t(video ? "VideoHandle\0" : "SoundHandle\0")),
                    box("minf", video ? box("vmhd", new Out().i(1, 0, 0)) : box("smhd", new Out().i(0, 0)), box("dinf", box("dref", new Out().i(0, 1), box("url ", new Out().i(1)))), stbl)));
        }

        // ---- WebM ----
        byte[] about(int id) {
            String c; byte[] own = new byte[0];
            switch (mime) {
                case MediaFormat.MIMETYPE_VIDEO_VP8: c = "V_VP8"; break;
                case MediaFormat.MIMETYPE_VIDEO_VP9: c = "V_VP9"; break;
                case MediaFormat.MIMETYPE_AUDIO_OPUS: c = "A_OPUS"; if (csd0 != null) own = csd0; break;
                default: {
                    c = "A_VORBIS"; if (csd0 == null || csd1 == null) throw new IllegalStateException("no csd-0 and csd-1");
                    // three parts: the first two say how long they are. The one in the middle is a comment that nobody needs
                    byte[] say = new Out().t("\u0003vorbis").i(0x04000000).t("tiny").i(0).n(1, 1).toByteArray(); own = new Out().n(2, 1).n(csd0.length, 1).n(say.length, 1).b(csd0).b(say).b(csd1).toByteArray();
                }
            }
            byte[] d = video ? el(0xE0, new Out().b(el(0xB0, num(MediaFormat.KEY_WIDTH, 0))).b(el(0xBA, num(MediaFormat.KEY_HEIGHT, 0))).toByteArray()) : el(0xE1, new Out().b(el(0xB5, new Out().n(Double.doubleToLongBits(scale), 8).toByteArray())).b(el(0x9F, num(MediaFormat.KEY_CHANNEL_COUNT, 2))).toByteArray());
            return el(0xAE, new Out().b(el(0xD7, id)).b(el(0x73C5, id)).b(el(0x83, video ? 1 : 2)).b(el(0x86, c)).b(own.length > 0 ? el(0x63A2, own) : own).b(d).toByteArray());
        }
    }
    /** The parts of a sample, without the start codes between them */
    private static ArrayList<byte[]> units(byte[] b) {
        ArrayList<byte[]> l = new ArrayList<>(); int from = -1;
        for (int i = 0; i <= b.length; i++) {
            boolean code = i + 2 < b.length && b[i] == 0 && b[i + 1] == 0 && b[i + 2] == 1;
            if (!code && i < b.length) continue;
            if (from >= 0) { int e = i; while (e > from && b[e - 1] == 0) e--; if (e > from) l.add(Arrays.copyOfRange(b, from, e)); }
            from = i + 3; i += 2;
        }
        if (l.isEmpty() && b.length > 0) l.add(b);
        return l;
    }

    private final ParcelFileDescriptor file; private final FileChannel to; private final int format; private final ArrayList<Track> tracks = new ArrayList<>();
    private long at, body, first = Long.MAX_VALUE, cluster = Long.MIN_VALUE; private int turned; private int[] where;
    private Muxer(FileDescriptor fd, int format) throws IOException { file = ParcelFileDescriptor.dup(fd); to = new FileOutputStream(file.getFileDescriptor()).getChannel(); this.format = format; }
    private void put(byte[] b) throws IOException { put(ByteBuffer.wrap(b)); }
    private void put(ByteBuffer b) throws IOException { while (b.hasRemaining()) at += to.write(b, at); }

    private static final HashMap<Long, Muxer> all = new HashMap<>();
    private static long last;
    private static Muxer of(long h) { synchronized (all) { Muxer m = all.get(h); if (m == null) throw new IllegalStateException("Muxer is not initialized."); return m; } }

    static long nativeSetup(FileDescriptor fd, int format) throws IOException {
        if (format != MP4 && format != WEBM && format != GP3) throw new IllegalArgumentException("Failed to initialize muxer: this format is not supported");
        Muxer m = new Muxer(fd, format);
        synchronized (all) { all.put(++last, m); return last; }
    }
    static void nativeRelease(long h) { Muxer m; synchronized (all) { m = all.remove(h); } if (m != null) try { m.file.close(); } catch (IOException e) { } }
    static void nativeSetOrientationHint(long h, int degrees) { of(h).turned = degrees; }
    static void nativeSetLocation(long h, int lat, int lon) { of(h).where = new int[] { lat, lon }; }
    static int nativeAddTrack(long h, String[] keys, Object[] values) {
        Muxer m = of(h); HashMap<String, Object> f = new HashMap<>();
        for (int i = 0; i < keys.length; i++) f.put(keys[i], values[i]);
        String mime = String.valueOf(f.get(MediaFormat.KEY_MIME)), can = m.format == WEBM ? " video/x-vnd.on2.vp8 video/x-vnd.on2.vp9 audio/opus audio/vorbis " : " video/avc video/hevc video/3gpp video/mp4v-es audio/mp4a-latm audio/3gpp audio/amr-wb ";
        if (!can.contains(" " + mime + " ")) throw new IllegalStateException("Failed to add the track to the muxer");
        m.tracks.add(m.new Track(f)); return m.tracks.size() - 1;
    }
    static void nativeStart(long h) {
        Muxer m = of(h);
        try {
            m.to.truncate(0);
            if (m.format == WEBM) {
                m.put(el(0x1A45DFA3, new Out().b(el(0x4286, 1)).b(el(0x42F7, 1)).b(el(0x42F2, 4)).b(el(0x42F3, 8)).b(el(0x4282, "webm")).b(el(0x4287, 4)).b(el(0x4285, 2)).toByteArray()));
                // as long as the file goes on
                m.put(new Out().i(0x18538067).n(0x01ffffffffffffffL, 8).toByteArray()); m.body = m.at;
                m.put(el(0x1549A966, new Out().b(el(0x2AD7B1, 1000000)).b(el(0x4D80, "Tinydroid")).b(el(0x5741, "Tinydroid")).b(el(0x4489, new byte[8])).toByteArray()));
                Out t = new Out(); for (int i = 0; i < m.tracks.size(); i++) t.b(m.tracks.get(i).about(i + 1)); m.put(el(0x1654AE6B, t.toByteArray()));
            } else {
                m.put(m.format == GP3 ? box("ftyp", new Out().t("3gp4").i(0).t("isom3gp4")) : box("ftyp", new Out().t("mp42").i(0).t("isommp42")));
                m.body = m.at; m.put(new Out().i(1).t("mdat").n(16, 8).toByteArray());
            }
        } catch (IOException e) { throw new IllegalStateException("Failed to start the muxer", e); }
    }
    static void nativeWriteSampleData(long h, int track, ByteBuffer b, int offset, int size, long us, int flags) {
        Muxer m = of(h);
        synchronized (m) {
            Track t = m.tracks.get(track);
            byte[] d = new byte[size]; ByteBuffer s = b.duplicate(); s.clear(); s.position(offset); s.get(d);
            if ((flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) != 0) { if (t.csd0 == null) t.csd0 = d; if (t.nal && t.csd1 == null) t.csd1 = d; return; }
            if (size == 0) { if ((flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) t.end = us; return; }
            if (m.first == Long.MAX_VALUE) m.first = us;
            boolean sync = (flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) != 0 || !t.video;
            try {
                if (m.format == WEBM) { m.block(t, track, d, us, sync); t.add(size, us, sync, 0); return; }
                if (us < m.first) m.first = us;
                if (t.nal) { Out o = new Out(); for (byte[] u : units(d)) o.i(u.length).b(u); d = o.toByteArray(); }
                long from = m.at; m.put(d); t.add(d.length, us, sync, from);
            } catch (IOException e) { throw new IllegalStateException("writeSampleData returned an error", e); }
        }
    }
    /** Pictures and sound of a few seconds are together, with their time from there in 16 bits. */
    private void block(Track t, int id, byte[] d, long us, boolean sync) throws IOException {
        long ms = (Math.max(us - first, 0) + 500) / 1000;
        if (cluster == Long.MIN_VALUE || t.video && sync && ms > cluster || Math.abs(ms - cluster) > 5000) { cluster = ms; put(new Out().i(0x1F43B675).n(0x01ffffffffffffffL, 8).b(el(0xE7, ms)).toByteArray()); }
        put(new Out().n(0xA3, 1).n(1L << 56 | d.length + 4, 8).n(0x80 | id + 1, 1).s((int) (ms - cluster)).n(sync ? 0x80 : 0, 1).b(d).toByteArray());
    }
    static void nativeStop(long h) {
        Muxer m = of(h);
        synchronized (m) {
            long ms = 0; boolean any = false;
            for (Track t : m.tracks) if (t.n > 0) { any = true; ms = Math.max(ms, t.last()); }
            if (!any) throw new IllegalStateException("Failed to stop the muxer");
            try {
                if (m.format == WEBM) { long end = m.at; m.at = m.body + el(0x1549A966, new Out().b(el(0x2AD7B1, 1000000)).b(el(0x4D80, "Tinydroid")).b(el(0x5741, "Tinydroid")).toByteArray()).length + 10; m.put(new Out().n(Double.doubleToLongBits(ms), 8).toByteArray()); m.at = end; return; }
                long end = m.at; m.at = m.body + 8; m.put(new Out().n(end - m.body, 8).toByteArray()); m.at = end;
                ArrayList<byte[]> l = new ArrayList<>(); for (int i = 0; i < m.tracks.size(); i++) if (m.tracks.get(i).n > 0) l.add(m.tracks.get(i).trak(i + 1));
                byte[] place = new byte[0]; if (m.where != null) { String s = String.format(java.util.Locale.ROOT, "%+08.4f%+09.4f/", m.where[0] / 1e4, m.where[1] / 1e4); place = box("udta", box("\u00a9xyz", new Out().s(s.length(), 0x15c7).t(s))); }
                m.put(box("moov", box("mvhd", new Out().i(0, 0, 0, 1000, (int) ms, 0x10000).s(0x100, 0).i(0, 0, 0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x40000000, 0, 0, 0, 0, 0, 0, m.tracks.size() + 1)), cat(l), place));
            } catch (IOException e) { throw new IllegalStateException("Failed to stop the muxer", e); }
        }
    }
}
