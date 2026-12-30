// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.media.MediaCodec;
import android.media.MediaDataSource;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.os.IBinder;
import android.os.PersistableBundle;
import android.system.ErrnoException;
import android.system.Os;
import java.io.FileDescriptor;
import java.io.FileInputStream;
import java.io.IOException;
import java.nio.ByteBuffer;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

/**
 * MediaExtractor. Its native methods end up here, in static methods of the same name: MP4 and Matroska files with pictures and sound,
 * and files with nothing but sound, from which come packets or, where the format has none, samples.
 */
final class Extract {
    /** One of the tracks: the sample that is next, and what is behind it */
    static abstract class Track {
        final Map<String, Object> format = new HashMap<>();
        boolean on;
        abstract long time();
        abstract int size();
        abstract int flags();
        abstract void read(ByteBuffer b, int off) throws IOException;
        abstract void next();
        abstract void seek(long us, int mode);
    }
    /** What is in a film that nobody here can decode still has a name: s263 video/3gpp ... */
    private static final String[] NAMES = { "s263", "video/3gpp", "h263", "video/3gpp", "H263", "video/3gpp", "mp4v", "video/mp4v-es", "vp08", "video/x-vnd.on2.vp8", "vp09", "video/x-vnd.on2.vp9", "av01", "video/av01", "samr", "audio/3gpp", "sawb", "audio/amr-wb", "Opus", "audio/opus", "fLaC", "audio/flac", "alac", "audio/alac", ".mp3", "audio/mpeg", "mp4a", "audio/mpeg", "ac-3", "audio/ac3", "ec-3", "audio/eac3" };
    private static String called(String codec) { for (int i = 0; i < NAMES.length; i += 2) if (NAMES[i].equals(codec)) return NAMES[i + 1]; return null; }
    private final class Movie extends Track {
        final int t, n, wide; // which one, how many samples, how many bytes the size of a part has in them
        final long[] q = new long[4];
        int i;
        /** {mime}: what nobody here can decode, or null */
        Movie(boolean video, int[] v, String mime) {
            t = v[0]; n = v[1];
            byte[] c = Player.config(m, t);
            format.put(MediaFormat.KEY_DURATION, Player.duration(m));
            format.put(MediaFormat.KEY_TRACK_ID, t + 1);
            if (mime != null) {
                wide = 0; format.put(MediaFormat.KEY_MIME, mime);
                if (video) { format.put(MediaFormat.KEY_WIDTH, v[2]); format.put(MediaFormat.KEY_HEIGHT, v[3]); if (v[4] != 0) format.put(MediaFormat.KEY_ROTATION, v[4]); } else { format.put(MediaFormat.KEY_SAMPLE_RATE, v[6]); format.put(MediaFormat.KEY_CHANNEL_COUNT, v[7]); }
            } else if (video) {
                boolean hevc = Player.sort(m, t) == 1;
                format.put(MediaFormat.KEY_MIME, hevc ? MediaFormat.MIMETYPE_VIDEO_HEVC : MediaFormat.MIMETYPE_VIDEO_AVC); format.put(MediaFormat.KEY_WIDTH, v[2]); format.put(MediaFormat.KEY_HEIGHT, v[3]);
                if (v[4] != 0) format.put(MediaFormat.KEY_ROTATION, v[4]);
                wide = (c[hevc ? 21 : 4] & 3) + 1;
                // sets of parameters, each with a start code in front
                int at = 5;
                if (hevc) format.put("csd-0", ByteBuffer.wrap(Player.sets(m, t)));
                else for (int k = 0; k < 2; k++) { java.io.ByteArrayOutputStream o = new java.io.ByteArrayOutputStream(); for (int left = c[at++] & (k == 0 ? 31 : 255); left > 0; left--) { int l = (c[at] & 255) << 8 | c[at + 1] & 255; o.write(0); o.write(0); o.write(0); o.write(1); o.write(c, at + 2, l); at += 2 + l; } format.put("csd-" + k, ByteBuffer.wrap(o.toByteArray())); }
            } else { wide = 0; format.put(MediaFormat.KEY_MIME, MediaFormat.MIMETYPE_AUDIO_AAC); format.put(MediaFormat.KEY_SAMPLE_RATE, v[6]); format.put(MediaFormat.KEY_CHANNEL_COUNT, v[7]); format.put("csd-0", ByteBuffer.wrap(c)); }
            int most = 0;
            for (int k = 0; k < n; k++) { Player.sample(m, t, k, q); if (fits()) most = Math.max(most, (int) q[1]); }
            format.put(MediaFormat.KEY_MAX_INPUT_SIZE, most + 16);
            at(0);
        }
        private void at(int k) { i = k; if (k < n) { Player.sample(m, t, k, q); if (!fits()) i = n; } }
        /** Is there room for this sample in the file? The tables of a damaged one say anything. */
        private boolean fits() { try { long z = src.size(); return q[0] >= 0 && q[1] >= 0 && q[1] <= 64 << 20 && (z <= 0 || q[0] + q[1] <= z); } catch (IOException e) { return true; } }
        // sound begins a little before the start, with what only prepares the decoder; -1 is the end
        @Override long time() { return i < n ? Math.max(0, q[2]) : -1; }
        @Override int size() { return (int) q[1]; }
        @Override int flags() { return q[3] != 0 ? MediaExtractor.SAMPLE_FLAG_SYNC : 0; }
        @Override void read(ByteBuffer b, int off) throws IOException {
            byte[] d = new byte[(int) q[1]];
            if (!src.read(q[0], d, d.length)) throw new IOException("the file ends early");
            if (wide == 4) for (int k = 0; k + 4 <= d.length; ) { int l = (d[k] & 255) << 24 | (d[k + 1] & 255) << 16 | (d[k + 2] & 255) << 8 | d[k + 3] & 255; d[k] = d[k + 1] = d[k + 2] = 0; d[k + 3] = 1; if (l < 0 || l > d.length - k - 4) break; k += 4 + l; }
            ByteBuffer o = b.duplicate();
            o.clear().position(off);
            o.put(d);
        }
        @Override void next() { at(i + 1); }
        @Override void seek(long us, int mode) {
            int k = Player.find(m, t, us);
            if (mode != MediaExtractor.SEEK_TO_PREVIOUS_SYNC && us > 0) { long[] w = new long[4]; Player.sample(m, t, k, w); long a = w[2]; if (a < us) for (int j = k + 1; j < n; j++) { Player.sample(m, t, j, w); if (w[3] != 0 && w[2] >= us) { if (mode == MediaExtractor.SEEK_TO_NEXT_SYNC || w[2] - us < us - a) k = j; break; } } }
            at(k);
        }
    }
    private final class Music extends Track {
        final long t; final boolean packets; final int rate;
        long time;
        Music(long t) {
            this.t = t;
            long[] i = Tune.info(t);
            byte[][] c = Tune.setup(t);
            packets = c != null;
            rate = (int) i[0];
            format.put(MediaFormat.KEY_MIME, packets ? Tune.mime(t) : MediaFormat.MIMETYPE_AUDIO_RAW); format.put(MediaFormat.KEY_SAMPLE_RATE, rate); format.put(MediaFormat.KEY_CHANNEL_COUNT, (int) i[1]); format.put(MediaFormat.KEY_DURATION, i[2] * 1000000 / rate); format.put(MediaFormat.KEY_MAX_INPUT_SIZE, 65536);
            if (packets) for (int k = 0; k < c.length; k++) format.put("csd-" + k, ByteBuffer.wrap(c[k])); else format.put(MediaFormat.KEY_PCM_ENCODING, 2);
            next();
        }
        @Override long time() { return time; }
        @Override int size() { return Tune.size(t); }
        @Override int flags() { return MediaExtractor.SAMPLE_FLAG_SYNC; }
        @Override void read(ByteBuffer b, int off) {
            int n = size();
            if (off + n > b.capacity()) throw new IllegalArgumentException("the buffer is too small for " + n + " bytes");
            ByteBuffer d = b.isDirect() ? b : ByteBuffer.allocateDirect(n);
            Tune.copy(t, ((sun.nio.ch.DirectBuffer) d).address() + (d == b ? off : 0));
            if (d != b) { ByteBuffer o = b.duplicate(); o.clear().position(off); o.put(d); }
        }
        @Override void next() { time = Tune.load(t, packets); }
        @Override void seek(long us, int mode) { Tune.seek(t, us * rate / 1000000); do next(); while (packets && time >= 0 && time + 60000 < us); }
    }

    // one thread at a time: another one may release it while somebody reads
    private static final Peers<Extract> all = new Peers<>(MediaExtractor.class);
    private Player.Source src;
    private long m;
    Mkv mkv;
    Track[] tracks = { };
    private static Extract of(MediaExtractor e) { return all.get(e, "the extractor is released"); }

    static void native_setup(MediaExtractor e) { all.put(e, new Extract()); }
    static void native_finalize(MediaExtractor e) { release(e); }
    static void release(MediaExtractor e) { Extract x = all.remove(e); if (x != null) synchronized (x) { x.gone = true; x.close(); } }
    /** Released, maybe while another thread was still fetching a file for it: nothing is opened any more, for nobody would close it. */
    private boolean gone;
    synchronized void close() {
        for (Track t : tracks) if (t instanceof Music) Tune.close(((Music) t).t);
        if (m != 0) Player.closeMovie(m);
        if (src != null) src.close();
        m = 0; src = null; mkv = null; tracks = new Track[0];
    }
    boolean film() { return m != 0 || mkv != null; }
    /** How many pictures its video has */
    int samples() { for (Track t : tracks) if (t instanceof Movie && ((String) t.format.get(MediaFormat.KEY_MIME)).startsWith("video/")) return ((Movie) t).n; return 0; }
    synchronized void open(Player.Source s) throws IOException {
        close();
        if (gone) { s.close(); throw new IOException("the extractor is released"); }
        src = s;
        java.util.ArrayList<Track> l = new java.util.ArrayList<>();
        m = Player.tables(s);
        if (m != 0) for (int k = 0; k < 2; k++) { int[] v = Player.track(m, k == 0); String s4 = v == null || v[5] != 0 ? null : called(Player.codec(m, v[0])); if (v != null && (v[5] != 0 || s4 != null)) try { l.add(new Movie(k == 0, v, s4)); } catch (RuntimeException e) { android.util.Log.w("tinydroid", "a track that nobody can read", e); } }
        else if ((mkv = Mkv.open(s)) != null) l.addAll(mkv.tracks);
        else { long t = Tune.open(s.file(), s.from(), s.size()); if (t != 0) l.add(new Music(t)); }
        tracks = l.toArray(new Track[0]);
        if (tracks.length == 0) { close(); throw new IOException("Failed to instantiate extractor."); }
    }
    static void setDataSource(MediaExtractor e, MediaDataSource s) throws IOException { of(e).open(new Player.App(s)); }
    static void setDataSource(MediaExtractor e, FileDescriptor fd, long off, long len) throws IOException {
        long size;
        try { size = Os.fstat(fd).st_size; } catch (ErrnoException x) { throw new IOException(x); }
        of(e).open(new Player.Fd(fd, off, Math.min(len, Math.max(0, size - off))));
    }
    /** A file from the net: all of it first, as the packets may be anywhere in it */
    static Player.Source web(String path, String[] keys, String[] values) throws IOException {
        FileDescriptor f = Player.nameless();
        java.net.HttpURLConnection c = (java.net.HttpURLConnection) new java.net.URL(path).openConnection();
        if (keys != null) for (int i = 0; i < keys.length; i++) c.setRequestProperty(keys[i], values[i]);
        try (java.io.InputStream in = c.getInputStream()) {
            byte[] b = new byte[16384];
            long at = 0;
            for (int n; (n = in.read(b)) > 0; at += n) for (int k = 0; k < n; ) k += Os.pwrite(f, b, k, n - k, at + k);
            return new Player.Fd(f, 0, at);
        } catch (ErrnoException x) { throw new IOException(x); } finally { c.disconnect(); try { Os.close(f); } catch (ErrnoException x) { } }
    }
    static void nativeSetDataSource(MediaExtractor e, IBinder http, String path, String[] keys, String[] values) throws IOException {
        if (path.startsWith("http://") || path.startsWith("https://")) {
            of(e).open(web(path, keys, values));
            return;
        }
        try (FileInputStream f = new FileInputStream(path.startsWith("file://") ? android.net.Uri.parse(path).getPath() : path)) { of(e).open(new Player.Fd(f.getFD(), 0, f.getChannel().size())); }
    }
    static void nativeSetMediaCas(MediaExtractor e, android.os.IHwBinder c) { }
    static int getTrackCount(MediaExtractor e) { return of(e).tracks.length; }
    static Map<String, Object> getTrackFormatNative(MediaExtractor e, int i) { Track[] t = of(e).tracks; if (i < 0 || i >= t.length) throw new IllegalArgumentException("there is no track " + i); return new HashMap<>(t[i].format); }
    static Map<String, Object> getFileFormatNative(MediaExtractor e) { Extract x = of(e); synchronized (x) { Map<String, Object> f = new HashMap<>(); if (x.tracks.length > 0) f.put(MediaFormat.KEY_MIME, x.m != 0 ? "video/mp4" : x.mkv != null ? x.mkv.web ? "video/webm" : "video/x-matroska" : (String) x.tracks[0].format.get(MediaFormat.KEY_MIME)); return f; } }
    static void selectTrack(MediaExtractor e, int i) { Track[] t = of(e).tracks; if (i < 0 || i >= t.length) throw new IllegalArgumentException("there is no track " + i); t[i].on = true; }
    static void unselectTrack(MediaExtractor e, int i) { Track[] t = of(e).tracks; if (i < 0 || i >= t.length) throw new IllegalArgumentException("there is no track " + i); t[i].on = false; }
    /** The selected track whose sample is the earliest, -1 at the end */
    private int first() { int k = -1; for (int i = 0; i < tracks.length; i++) { Track t = tracks[i]; if (t.on && t.time() >= 0 && (k < 0 || t.time() < tracks[k].time())) k = i; } return k; }
    static int getSampleTrackIndex(MediaExtractor e) { Extract x = of(e); synchronized (x) { return x.first(); } }
    static long getSampleTime(MediaExtractor e) { Extract x = of(e); synchronized (x) { int i = x.first(); return i < 0 ? -1 : x.tracks[i].time(); } }
    static long getSampleSize(MediaExtractor e) { Extract x = of(e); synchronized (x) { int i = x.first(); return i < 0 ? -1 : x.tracks[i].size(); } }
    static int getSampleFlags(MediaExtractor e) { Extract x = of(e); synchronized (x) { int i = x.first(); return i < 0 ? -1 : x.tracks[i].flags(); } }
    static boolean getSampleCryptoInfo(MediaExtractor e, MediaCodec.CryptoInfo c) { return false; }
    static int readSampleData(MediaExtractor e, ByteBuffer b, int off) {
        Extract x = of(e);
        synchronized (x) {
            int i = x.first();
            if (i < 0) return -1;
            int n = x.tracks[i].size();
            try { x.tracks[i].read(b, off); } catch (IOException ex) { return -1; }
            b.clear().position(off).limit(off + n);
            return n;
        }
    }
    static boolean advance(MediaExtractor e) { Extract x = of(e); synchronized (x) { int i = x.first(); if (i < 0) return false; x.tracks[i].next(); return x.first() >= 0; } }
    static void seekTo(MediaExtractor e, long us, int mode) { Extract x = of(e); synchronized (x) { for (Track t : x.tracks) if (t.on) t.seek(Math.max(0, us), mode); } }
    static long getCachedDuration(MediaExtractor e) { return -1; }
    static boolean hasCacheReachedEndOfStream(MediaExtractor e) { return true; }
    static PersistableBundle native_getMetrics(MediaExtractor e) { return new PersistableBundle(); }
    static List<android.media.AudioPresentation> native_getAudioPresentations(MediaExtractor e, int i) { return new java.util.ArrayList<>(); }
}
