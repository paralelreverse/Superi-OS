package tinydroid;

import android.media.MediaExtractor;
import android.media.MediaFormat;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;

/**
 * Matroska and WebM for MediaExtractor. A file is a row of clusters of a few seconds each: where they are is found on the way, and of the one that somebody
 * reads the places of its packets are kept, so that a film of two hours takes no more than a short one.
 */
final class Mkv {
    private static final long CLUSTER = 0x1F43B675L, UNKNOWN = -1, /* bytes of one packet */ MOST = 64 << 20;
    private final Player.Source s;
    private final byte[] h = new byte[16];
    private long id, len, body; // of the element that `at` read last: what it is, how long, and where what is in it begins
    private long scale = 1000000, us;
    final boolean web;
    final ArrayList<Extract.Track> tracks = new ArrayList<>();
    /** Where the clusters begin, and when; `next`: where the one after them would be */
    private long[] place = new long[16], when = new long[16];
    private int known;
    private long next, end;

    private boolean at(long p) throws IOException {
        // near the end of a file there are not 16 bytes any more
        int n = (int) Math.min(16, s.size() - p);
        if (n < 2 || !s.read(p, h, n)) return false;
        int k = Integer.numberOfLeadingZeros(h[0] & 255) - 23;
        if (k > 4 || k >= n) return false;
        id = 0;
        for (int i = 0; i < k; i++) id = id << 8 | h[i] & 255;
        int l = Integer.numberOfLeadingZeros(h[k] & 255) - 23;
        if (l > 8 || k + l > n) return false;
        long v = h[k] & (1 << 8 - l) - 1; boolean all = v == (1 << 8 - l) - 1;
        for (int i = 1; i < l; i++) { v = v << 8 | h[k + i] & 255; all &= h[k + i] == -1; }
        len = all ? UNKNOWN : v; body = p + k + l;
        return true;
    }
    private byte[] bytes() throws IOException { if (len < 0 || len > 16 << 20) throw new IOException("too much in one element"); byte[] b = new byte[(int) len]; if (!s.read(body, b, b.length)) throw new IOException("the file ends early"); return b; }
    private long number() throws IOException { long v = 0; for (byte b : bytes()) v = v << 8 | b & 255; return v; }
    private double real() throws IOException { byte[] b = bytes(); return b.length == 4 ? ByteBuffer.wrap(b).getFloat() : b.length == 8 ? ByteBuffer.wrap(b).getDouble() : 0; }

    /** Null if it is something else */
    static Mkv open(Player.Source s) throws IOException {
        byte[] b = new byte[4];
        if (!s.read(0, b, 4) || ByteBuffer.wrap(b).getInt() != 0x1A45DFA3) return null;
        Mkv m;
        // what is wrong inside is nothing that the app has done
        try { m = new Mkv(s); } catch (RuntimeException e) { throw new IOException("the file is damaged", e); }
        return m.tracks.isEmpty() ? null : m;
    }
    private Mkv(Player.Source s) throws IOException {
        this.s = s;
        String kind = "";
        at(0);
        long p = body, e = body + len;
        while (p < e && at(p)) { if (id == 0x4282) kind = new String(bytes(), StandardCharsets.US_ASCII).trim(); p = body + len; }
        web = kind.equals("webm");
        p = e;
        while (at(p) && id != 0x18538067) { if (len < 0) return; p = body + len; }
        if (id != 0x18538067) return;
        end = len < 0 ? s.size() : Math.min(s.size(), body + len);
        for (p = body; p < end && at(p); p = body + len) {
            if (id == CLUSTER) { next = p; break; }
            if (len < 0) return;
            long to = body + len, q = body, was = len, from = body;
            if (id == 0x1549A966) { double d = 0; for (; q < to && at(q); q = body + len) if (id == 0x2AD7B1) scale = number(); else if (id == 0x4489) d = real(); us = (long) (d * scale / 1000); }
            else if (id == 0x1654AE6B) for (; q < to && at(q); q = body + len) if (id == 0xAE) { long a = body, l = len; try { track(a, a + l); } catch (RuntimeException x) { android.util.Log.w("tinydroid", "a track that nobody can read", x); } body = a; len = l; }
            body = from; len = was;
        }
        if (us == 0) { while (more()); if (known > 0) us = when[known - 1]; }
        for (Extract.Track t : tracks) { t.format.put(MediaFormat.KEY_DURATION, us); ((Packets) t).go(0); }
    }
    private void track(long p, long to) throws IOException {
        long num = 0, kind = 0, w = 0, hi = 0, ch = 1, bits = 0, each = 0, delay = 0, roll = 0; double rate = 8000; String codec = "", lang = "eng"; byte[] own = { }, strip = { };
        ArrayList<Long> ends = new ArrayList<>();
        // what is in it lies flat enough to be read in one go: an element that holds others is entered
        for (; p < to && at(p); ) {
            if (id == 0xE0 || id == 0xE1 || id == 0x6D80 || id == 0x6240 || id == 0x5034) { p = body; continue; }
            if (id == 0xD7) num = number(); else if (id == 0x83) kind = number(); else if (id == 0x86) codec = new String(bytes(), StandardCharsets.US_ASCII).trim(); else if (id == 0x63A2) own = bytes();
            else if (id == 0xB0) w = number(); else if (id == 0xBA) hi = number(); else if (id == 0xB5) rate = real(); else if (id == 0x9F) ch = number(); else if (id == 0x6264) bits = number();
            else if (id == 0x23E383) each = number(); else if (id == 0x56AA) delay = number(); else if (id == 0x56BB) roll = number(); else if (id == 0x22B59C) lang = new String(bytes(), StandardCharsets.US_ASCII).trim();
            else if (id == 0x4254) { if (number() != 3) return; } else if (id == 0x4255) strip = bytes(); else if (id == 0x5033 && number() == 1) return;
            if (len < 0) return;
            p = body + len;
        }
        Packets t = new Packets(num, each / 1000, strip);
        String m; byte[][] c = { };
        switch (codec) {
            case "V_MPEG4/ISO/AVC": if (own.length < 7) return; m = MediaFormat.MIMETYPE_VIDEO_AVC; t.wide = (own[4] & 3) + 1; c = avc(own); break;
            case "V_MPEGH/ISO/HEVC": if (own.length < 23) return; m = MediaFormat.MIMETYPE_VIDEO_HEVC; t.wide = (own[21] & 3) + 1; c = new byte[][] { hevc(own) }; break;
            case "V_VP8": m = MediaFormat.MIMETYPE_VIDEO_VP8; break;
            case "V_VP9": m = MediaFormat.MIMETYPE_VIDEO_VP9; break;
            case "V_AV1": m = MediaFormat.MIMETYPE_VIDEO_AV1; if (own.length > 0) c = new byte[][] { own }; break;
            case "A_OPUS": m = MediaFormat.MIMETYPE_AUDIO_OPUS; c = new byte[][] { own, nano(delay), nano(roll) }; break;
            case "A_VORBIS": m = MediaFormat.MIMETYPE_AUDIO_VORBIS; c = vorbis(own); if (c == null) return; break;
            case "A_MPEG/L3": m = MediaFormat.MIMETYPE_AUDIO_MPEG; break;
            case "A_FLAC": m = MediaFormat.MIMETYPE_AUDIO_FLAC; c = new byte[][] { own }; break;
            case "A_AC3": m = MediaFormat.MIMETYPE_AUDIO_AC3; break;
            case "A_EAC3": m = MediaFormat.MIMETYPE_AUDIO_EAC3; break;
            case "A_PCM/INT/LIT": if (bits != 16) return; m = MediaFormat.MIMETYPE_AUDIO_RAW; t.format.put(MediaFormat.KEY_PCM_ENCODING, 2); break;
            default: if (!codec.startsWith("A_AAC") || own.length < 2) return; m = MediaFormat.MIMETYPE_AUDIO_AAC; c = new byte[][] { own };
        }
        // a length of fewer bytes has no room for a start code
        if (t.wide == 1 || t.wide == 2) return;
        if (kind != (m.startsWith("video/") ? 1 : 2)) return;
        t.format.put(MediaFormat.KEY_MIME, m); t.format.put(MediaFormat.KEY_TRACK_ID, (int) num); t.format.put(MediaFormat.KEY_LANGUAGE, lang);
        for (int i = 0; i < c.length; i++) t.format.put("csd-" + i, ByteBuffer.wrap(c[i]));
        if (kind == 1) {
            if (w < 1 || hi < 1 || w > 16384 || hi > 16384) return;
            t.format.put(MediaFormat.KEY_WIDTH, (int) w); t.format.put(MediaFormat.KEY_HEIGHT, (int) hi); t.format.put(MediaFormat.KEY_MAX_INPUT_SIZE, (int) Math.max(65536, w * hi * 3 / 2));
            if (each > 0) t.format.put(MediaFormat.KEY_FRAME_RATE, (int) Math.round(1e9 / each));
        } else { t.format.put(MediaFormat.KEY_SAMPLE_RATE, (int) rate); t.format.put(MediaFormat.KEY_CHANNEL_COUNT, (int) ch); t.format.put(MediaFormat.KEY_MAX_INPUT_SIZE, 65536); }
        tracks.add(t);
    }
    private static byte[] nano(long v) { return ByteBuffer.allocate(8).order(ByteOrder.nativeOrder()).putLong(v).array(); }
    private static void set(ByteArrayOutputStream o, byte[] c, int at, int n) { o.write(0); o.write(0); o.write(0); o.write(1); o.write(c, at, n); }
    /** The sets of parameters of an avcC and an hvcC, each with a start code in front */
    private static byte[][] avc(byte[] c) {
        byte[][] r = new byte[2][]; int at = 5;
        for (int k = 0; k < 2; k++) { ByteArrayOutputStream o = new ByteArrayOutputStream(); for (int left = c[at++] & (k == 0 ? 31 : 255); left > 0; left--) { int l = (c[at] & 255) << 8 | c[at + 1] & 255; set(o, c, at + 2, l); at += 2 + l; } r[k] = o.toByteArray(); }
        return r;
    }
    private static byte[] hevc(byte[] c) {
        ByteArrayOutputStream o = new ByteArrayOutputStream(); int at = 23;
        for (int k = c[22] & 255; k > 0; k--) { int n = (c[at + 1] & 255) << 8 | c[at + 2] & 255; at += 3; for (; n > 0; n--) { int l = (c[at] & 255) << 8 | c[at + 1] & 255; set(o, c, at + 2, l); at += 2 + l; } }
        return o.toByteArray();
    }
    /** Three packets, the lengths of the first two in front: the first and the last are what a decoder wants */
    private static byte[][] vorbis(byte[] c) {
        if (c.length < 3 || c[0] != 2) return null;
        int at = 1; int[] l = new int[2];
        for (int k = 0; k < 2; k++) { int b; do { b = c[at++] & 255; l[k] += b; } while (b == 255); }
        return new byte[][] { Arrays.copyOfRange(c, at, at + l[0]), Arrays.copyOfRange(c, at + l[0] + l[1], c.length) };
    }

    /** Finds one more cluster. */
    private boolean more() throws IOException {
        while (next > 0 && next < end && at(next)) {
            long p = next, a = body, l = len;
            boolean it = id == CLUSTER;
            long time = 0;
            if (it) for (long q = a; at(q) && (l < 0 || q < a + l); q = body + len) if (id == 0xE7) { time = number(); break; } else if (len < 0 || id == 0xA3 || id == 0xA0) break;
            // of what was written as it came nobody knows the length: it ends where the next one begins
            if (l < 0) { if (!it) break; long q = a; while (q < end && at(q) && id != CLUSTER && id != 0x1C53BB6BL && len >= 0) q = body + len; next = q; } else next = a + l;
            if (!it) continue;
            if (known == place.length) { place = Arrays.copyOf(place, known * 2); when = Arrays.copyOf(when, known * 2); }
            place[known] = p; when[known++] = time * scale / 1000;
            return true;
        }
        next = end;
        return false;
    }

    final class Packets extends Extract.Track {
        final long num, each; final byte[] strip; int wide;
        /** Of the cluster `k`: where the packets of this track are, how long, when, and whether one can begin there */
        private long[] place = new long[64], time = new long[64]; private int[] size = new int[64]; private boolean[] key = new boolean[64];
        private int k = -1, n, i;
        Packets(long num, long each, byte[] strip) { this.num = num; this.each = each; this.strip = strip; }
        private void add(long p, long l, long t, boolean y) throws IOException {
            // (lengths come from the file, and nothing is longer than that)
            if (l < 0 || l > MOST || p + l > s.size()) return;
            if (n == place.length) { place = Arrays.copyOf(place, n * 2); time = Arrays.copyOf(time, n * 2); size = Arrays.copyOf(size, n * 2); key = Arrays.copyOf(key, n * 2); }
            place[n] = p; size[n] = (int) l; time[n] = t; key[n++] = y;
        }
        /** Reads what is in a cluster; false if there is none */
        private boolean load(int c) throws IOException {
            while (c >= known) if (!more()) return false;
            if (c == k) return true;
            n = 0; k = c;
            at(Mkv.this.place[c]);
            long to = len < 0 ? end : Math.min(end, body + len), p = body; boolean open = len < 0;
            while (p < to && at(p)) {
                if (open && (id == CLUSTER || id == 0x1C53BB6BL) || len < 0) break;
                long a = body, l = len; p = a + l;
                if (id == 0xA3) block(a, l, when[c], true, false);
                else if (id == 0xA0) { long b = 0, m = 0; boolean y = true; for (long q = a; q < a + l && at(q); q = body + len) if (id == 0xA1) { b = body; m = len; } else if (id == 0xFB) y = false; else if (len < 0) break; if (b != 0) block(b, m, when[c], false, y); }
            }
            return true;
        }
        private void block(long p, long l, long base, boolean simple, boolean y) throws IOException {
            int g = (int) Math.min(l, 16);
            if (g < 5 || !s.read(p, h, g)) return;
            int w = Integer.numberOfLeadingZeros(h[0] & 255) - 23; long t = h[0] & (1 << 8 - w) - 1;
            if (w > 8) return;
            for (int j = 1; j < w; j++) t = t << 8 | h[j] & 255;
            if (t != num || w + 3 > g) return;
            long at = base + (short) ((h[w] & 255) << 8 | h[w + 1] & 255) * scale / 1000;
            int f = h[w + 2]; if (simple) y = (f & 128) != 0;
            p += w + 3; l -= w + 3;
            if ((f & 6) == 0) { add(p, l, at, y); return; }
            // several in one
            byte[] b = new byte[(int) Math.min(l, 4096)];
            if (!s.read(p, b, b.length)) return;
            int c = (b[0] & 255) + 1, o = 1; long[] z = new long[c]; long sum = 0;
            for (int j = 0; j < c - 1; j++) {
                if ((f & 6) == 2) { int x; do { x = b[o++] & 255; z[j] += x; } while (x == 255); }
                else if ((f & 6) == 6) { int e = Integer.numberOfLeadingZeros(b[o] & 255) - 23; long v = b[o++] & (1 << 8 - e) - 1; for (int r = 1; r < e; r++) v = v << 8 | b[o++] & 255; z[j] = j == 0 ? v : z[j - 1] + v - ((1L << 7 * e - 1) - 1); }
                else z[j] = (l - 1) / c;
                sum += z[j];
            }
            z[c - 1] = l - o - sum;
            p += o;
            for (int j = 0; j < c; j++) { if (z[j] < 0) return; add(p, z[j], at + j * each, y); p += z[j]; }
        }
        /** The first packet from cluster `c` on */
        private void go(int c) { i = 0; try { while (load(c) && n == 0) c++; } catch (IOException | RuntimeException e) { n = 0; } if (c >= known) { n = 0; k = -1; } }
        @Override long time() { return i < n ? Math.max(0, time[i]) : -1; }
        @Override int size() { return size[i] + strip.length; }
        @Override int flags() { return key[i] ? MediaExtractor.SAMPLE_FLAG_SYNC : 0; }
        @Override void next() { if (i < n && ++i == n) go(k + 1); }
        @Override void read(ByteBuffer b, int off) throws IOException {
            byte[] d = new byte[size[i]];
            if (!s.read(place[i], d, d.length)) throw new IOException("the file ends early");
            if (strip.length > 0) { byte[] x = Arrays.copyOf(strip, strip.length + d.length); System.arraycopy(d, 0, x, strip.length, d.length); d = x; }
            if (wide > 0) for (int j = 0; j + wide <= d.length; ) { int l = 0; for (int r = 0; r < wide; r++) { l = l << 8 | d[j + r] & 255; d[j + r] = (byte) (r == wide - 1 ? 1 : 0); } if (l < 0 || l > d.length - j - wide) break; j += wide + l; }
            ByteBuffer o = b.duplicate();
            o.clear().position(off);
            o.put(d);
        }
        @Override void seek(long us, int mode) {
            try {
                int c = 0;
                while (true) { if (c + 1 >= known && !more()) break; if (when[c + 1] > us) break; c++; }
                // back to where one can begin, which is mostly the beginning of the cluster
                for (; ; c--) { load(c); int j = -1; for (int r = 0; r < n; r++) if (key[r] && (time[r] <= us && (j < 0 || time[r] > time[j]) || j < 0 && c == 0)) j = r; if (j >= 0) { i = j; break; } if (c == 0) { go(0); return; } }
                if (mode == MediaExtractor.SEEK_TO_PREVIOUS_SYNC || time() >= us) return;
                int bc = k, bi = i; long was = time();
                do next(); while (time() >= 0 && (time() < us || flags() == 0));
                if (time() < 0 || mode == MediaExtractor.SEEK_TO_CLOSEST_SYNC && us - was <= time() - us) { load(bc); i = bi; }
            } catch (IOException | RuntimeException e) { n = 0; }
        }
    }
}
