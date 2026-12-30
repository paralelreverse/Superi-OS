// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTrack;
import android.media.MediaDataSource;
import android.media.MediaPlayer;
import android.media.PlaybackParams;
import android.media.SyncParams;
import android.media.VolumeShaper;
import android.os.IBinder;
import android.os.Parcel;
import android.os.PersistableBundle;
import android.system.ErrnoException;
import android.system.Os;
import android.system.OsConstants;
import android.view.Surface;
import java.io.File;
import java.io.FileDescriptor;
import java.io.IOException;
import java.io.InputStream;
import java.lang.reflect.Method;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.ArrayDeque;

/**
 * MediaPlayer. Its native methods end up here, in static methods of the same name. Each player has
 * a thread that reads an MP4 file, feeds the sound card, and shows pictures when the sound has come
 * to their time. A file from the net is written to a nameless file while it plays, so what is not
 * needed at the moment does not take memory.
 */
public final class Player implements Runnable {
    private static final boolean LOG = android.os.SystemProperties.getBoolean("debug.player", false);
    private void log(String s) { android.util.Log.d("Player", (System.identityHashCode(this) & 0xfff) + ": " + s); }

    // ---- core/src/fw/media.rs ----
    static native long movie(byte[] moov, int n);
    static native void closeMovie(long m);
    static native long duration(long m);
    /** {number, samples, width, height, turn, can be decoded, rate, channels} */
    static native int[] track(long m, boolean video);
    static native String codec(long m, int track);
    /** out: {place in the file, size, time, is a start} */
    static native void sample(long m, int track, int i, long[] out);
    static native int find(long m, int track, long us);
    private static native void configure(long decoder, long m, int track);
    private static native void picture(long decoder, long m, int track, byte[] b, int n, long time);
    private static native long sound(long m, int track);
    /** What the file says about how to decode a track: avcC, hvcC, or the AudioSpecificConfig */
    static native byte[] config(long m, int track);
    /** Which decoder a video needs, 0: H.264, 1: H.265; its parameter sets with start codes */
    static native int sort(long m, int track);
    static native byte[] sets(long m, int track);
    private static native int rate(long s);
    private static native int channels(long s);
    private static native int decode(long s, byte[] b, int n, short[] out);
    private static native void resetSound(long s);
    private static native void closeSound(long s);

    // ---- where the bytes come from ----
    static abstract class Source {
        /** n bytes at `at`, waiting for them if need be. False: the file is not that long. */
        abstract boolean read(long at, byte[] b, int n) throws IOException;
        /** Can everything before `end` be read without waiting? */
        boolean have(long end) { return true; }
        int percent() { return 100; }
        long size() throws IOException { return 0; }
        void close() { }
        /** The file, and where in it this begins */
        abstract FileDescriptor file() throws IOException;
        long from() { return 0; }
    }
    static final class Fd extends Source {
        private final FileDescriptor fd; private final long off, len;
        /** What the decoders of music read instead if an app makes the file while somebody reads: they cannot wait for it */
        private FileDescriptor copy;
        Fd(FileDescriptor f, long off, long len) throws IOException { try { fd = Os.dup(f); } catch (ErrnoException e) { throw new IOException(e); } this.off = off; this.len = len; }
        @Override boolean read(long at, byte[] b, int n) throws IOException { return at + n <= len && fill(fd, off + at, b, n); }
        @Override long size() { return len; }
        @Override void close() { try { Os.close(fd); if (copy != null) Os.close(copy); } catch (ErrnoException e) { } }
        @Override FileDescriptor file() throws IOException {
            if (copy != null || !Sys.made(fd)) return copy != null ? copy : fd;
            FileDescriptor f = nameless();
            byte[] b = new byte[65536];
            try { for (long at = 0, r; at < len && (r = Os.pread(fd, b, 0, (int) Math.min(b.length, len - at), off + at)) > 0; at += r) for (int k = 0; k < r; ) k += Os.pwrite(f, b, k, (int) r - k, at + k); } catch (ErrnoException e) { throw new IOException(e); }
            return copy = f;
        }
        @Override long from() { return copy != null ? 0 : off; }
    }
    /** A file that only we know, and that ends with us */
    static FileDescriptor nameless() throws IOException {
        File dir = android.app.ActivityThread.currentApplication().getCacheDir();
        dir.mkdirs();
        File f = File.createTempFile("play", null, dir);
        try { return Os.open(f.getPath(), OsConstants.O_RDWR, 0600); } catch (ErrnoException e) { throw new IOException(e); } finally { f.delete(); }
    }
    private static boolean fill(FileDescriptor fd, long at, byte[] b, int n) throws IOException {
        try { for (int k = 0, r; k < n; k += r) { r = Os.pread(fd, b, k, n - k, at + k); if (r <= 0) return false; } return true; } catch (ErrnoException e) { throw new IOException(e); }
    }
    static final class App extends Source {
        private final MediaDataSource s;
        private FileDescriptor copy;
        App(MediaDataSource s) { this.s = s; }
        /** The decoders of music read files, so it becomes one. */
        @Override FileDescriptor file() throws IOException {
            if (copy != null) return copy;
            FileDescriptor f = nameless();
            byte[] b = new byte[16384];
            try { long at = 0; for (int r; (r = s.readAt(at, b, 0, b.length)) > 0; at += r) for (int k = 0; k < r; ) k += Os.pwrite(f, b, k, r - k, at + k); } catch (ErrnoException e) { throw new IOException(e); }
            return copy = f;
        }
        @Override boolean read(long at, byte[] b, int n) throws IOException { for (int k = 0, r; k < n; k += r) { r = s.readAt(at + k, b, k, n - k); if (r <= 0) return false; } return true; }
        @Override long size() throws IOException { return s.getSize(); }
        @Override void close() { try { s.close(); if (copy != null) Os.close(copy); } catch (IOException | ErrnoException e) { } }
    }
    static final int BELL = 11025;
    static byte[] bell(boolean ring) { return new Bell(ring).d; }
    /** The sound that the settings name for calls, alarms and notifications: there is no file, so it is counted out. A WAVE file with one channel. */
    private static final class Bell extends MediaDataSource {
        private static final int RATE = BELL, HEAD = 44;
        private final byte[] d;
        Bell(boolean ring) {
            int n = ring ? RATE * 2 : RATE * 2 / 3, each = RATE / 3;
            java.nio.ByteBuffer b = java.nio.ByteBuffer.allocate(HEAD + n * 2).order(java.nio.ByteOrder.LITTLE_ENDIAN);
            b.putInt(0x46464952).putInt(HEAD - 8 + n * 2).putInt(0x45564157).putInt(0x20746d66).putInt(16).putShort((short) 1).putShort((short) 1).putInt(RATE).putInt(RATE * 2).putShort((short) 2).putShort((short) 16).putInt(0x61746164).putInt(n * 2);
            // two notes in turn; each is a wave that turns by itself and fades
            for (int i = 0; i < n; ) { double w = 2 * Math.PI * ((i / each & 1) == 0 ? 880 : 1175) / RATE, c = 2 * Math.cos(w), y1 = 0, y2 = -Math.sin(w), a = 9000; for (int k = 0; k < each && i < n; k++, i++, a *= .9988) { b.putShort((short) (a * y1)); double y = c * y1 - y2; y2 = y1; y1 = y; } }
            d = b.array();
        }
        @Override public int readAt(long at, byte[] b, int off, int n) { int k = (int) Math.min(n, d.length - at); if (k <= 0) return -1; System.arraycopy(d, (int) at, b, off, k); return k; }
        @Override public long getSize() { return d.length; }
        @Override public void close() { }
    }
    private final class Web extends Source implements Runnable {
        private final String url; private final String[] keys, values;
        private final FileDescriptor fd;
        private long have, size = -1;
        private boolean done, closed;
        private IOException error;
        Web(String url, String[] keys, String[] values) throws IOException {
            this.url = url; this.keys = keys; this.values = values;
            fd = nameless();
            Thread t = new Thread(null, this, "player-net", 256 << 10);
            t.setDaemon(true);
            t.start();
        }
        @Override public void run() {
            byte[] b = new byte[16384];
            for (int left = 3; ; ) {
                HttpURLConnection c = null;
                try {
                    c = (HttpURLConnection) new URL(url).openConnection();
                    if (keys != null) for (int i = 0; i < keys.length; i++) c.setRequestProperty(keys[i], values[i]);
                    if (have > 0) c.setRequestProperty("Range", "bytes=" + have + "-");
                    c.setConnectTimeout(15000); c.setReadTimeout(20000);
                    int code = c.getResponseCode();
                    if (code / 100 != 2 || have > 0 && code != 206) throw new IOException("HTTP " + code + " for " + url);
                    if (size < 0 && c.getContentLengthLong() > 0) size = c.getContentLengthLong();
                    InputStream in = c.getInputStream();
                    for (int n; (n = in.read(b)) > 0; ) {
                        for (int k = 0; k < n; ) k += Os.pwrite(fd, b, k, n - k, have + k);
                        synchronized (this) { if (closed) return; have += n; notifyAll(); }
                        poke();
                    }
                    if (size > 0 && have < size) throw new IOException("the connection ended after " + have + " of " + size + " bytes");
                    synchronized (this) { size = have; done = true; notifyAll(); }
                    poke();
                    return;
                } catch (IOException | ErrnoException e) {
                    synchronized (this) {
                        if (closed) return;
                        if (--left <= 0 || e.getMessage() != null && e.getMessage().startsWith("HTTP 4")) { error = e instanceof IOException ? (IOException) e : new IOException(e); done = true; notifyAll(); poke(); return; }
                    }
                } finally { if (c != null) c.disconnect(); synchronized (this) { if (closed) try { Os.close(fd); } catch (ErrnoException e) { } } }
            }
        }
        @Override synchronized boolean have(long end) { return have >= end || done; }
        @Override FileDescriptor file() { return fd; }
        @Override synchronized long size() { while (size < 0 && !done && !closed) try { wait(); } catch (InterruptedException e) { return 0; } return Math.max(0, size); }
        @Override synchronized int percent() { return done ? 100 : size > 0 ? (int) (have * 100 / size) : 0; }
        @Override boolean read(long at, byte[] b, int n) throws IOException {
            synchronized (this) {
                while (have < at + n && !done && !closed) try { wait(); } catch (InterruptedException e) { throw new IOException(e); }
                if (closed) return false;
                if (have < at + n) { if (error != null) throw error; return false; }
            }
            return fill(fd, at, b, n);
        }
        @Override synchronized void close() { if (closed) return; closed = true; notifyAll(); if (done) try { Os.close(fd); } catch (ErrnoException e) { } }
    }

    // ---- the player ----
    private static final Peers<Player> all = new Peers<>(MediaPlayer.class);
    private static final int IDLE = 0, SOURCE = 1, PREPARING = 2, PREPARED = 3, STARTED = 4, PAUSED = 5, DONE = 6, STOPPED = 7, ERROR = 8;
    // events
    private static final int E_PREPARED = 1, E_COMPLETE = 2, E_BUFFER = 3, E_SEEKED = 4, E_SIZE = 5, E_ERROR = 100, E_INFO = 200;
    private static final int I_SHOWN = 3, I_WAITING = 701, I_ENOUGH = 702;
    /** Pictures decoded before their time. */
    private static final int AHEAD = 2;
    private final Object ref; // what postEventFromNative wants
    private final int session;
    private int state, stream = 3;
    private boolean loop, poked, quit, silent;
    private float volL = 1, volR = 1;
    private Surface surface;
    private Source src;
    private long seek = -1;
    private Thread thread;
    private volatile long pos, posAt; // the last known place, and when that was
    private volatile long dur = -1;
    private volatile int width, height;
    // of the thread
    /** Is the picture HEVC? For whoever asks when all of this may be gone already */
    private volatile boolean hevc;
    private long m, dec, aac, tune, len;
    private int[] v, a;
    private int vi, ai, frames, rate, ch, off, left;
    private final long[] q = new long[4];
    private byte[] buf = new byte[32768];
    private short[] pcm;
    private AudioTrack out;
    private final ArrayDeque<Long> pics = new ArrayDeque<>();
    private long base, sysAt, skip, slotAt, slotFor;
    private boolean sounding, soundEnd, sys, drained, videoEnd, shown, fresh, waiting, wrapped;
    private int told = -1;

    private Player(Object ref, int session) { this.ref = ref; this.session = session; }
    private static Player of(MediaPlayer p) { return all.get(p, "the player is released"); }
    private static Method post;
    private void post(int what, int a, int b) {
        if (LOG) log("event " + what + " " + a + " " + b);
        try {
            if (post == null) { post = MediaPlayer.class.getDeclaredMethod("postEventFromNative", Object.class, int.class, int.class, int.class, Object.class); post.setAccessible(true); }
            post.invoke(null, ref, what, a, b, null);
        } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
    }
    /** Sounds of a SoundPool that its app has not heard of yet, and how long until the next try, in ms */
    private static final class News { final java.util.ArrayDeque<Integer> ids = new java.util.ArrayDeque<>(); int wait; }
    private static final java.util.WeakHashMap<Object, News> news = new java.util.WeakHashMap<>();
    /** A sound of a SoundPool is there. On a phone they are decoded beside the app, which has asked for all of them and begun to listen before the first one is done. Here each of
     *  them is decoded while the app waits, and that can take longer: so the news waits until somebody listens, for a few seconds after the last sound. (Main thread) */
    static void loaded(Object ref, int id) {
        Object pool = ((java.lang.ref.WeakReference<?>) ref).get(); if (pool == null) return;
        News n = news.get(pool); boolean first = n == null; if (first) news.put(pool, n = new News());
        n.ids.add(id); n.wait = 30; if (first) tell(ref, n);
    }
    private static void tell(Object ref, News n) {
        new android.os.Handler(android.os.Looper.getMainLooper()).postDelayed(() -> {
            Object pool = ((java.lang.ref.WeakReference<?>) ref).get(); if (pool == null) return;
            try {
                java.lang.reflect.Field f = android.media.SoundPool.class.getDeclaredField("mEventHandler"); f.setAccessible(true);
                if (((java.util.concurrent.atomic.AtomicReference<?>) f.get(pool)).get() == null && (n.wait *= 2) < 3000) { tell(ref, n); return; }
                news.remove(pool);
                Method m = android.media.SoundPool.class.getDeclaredMethod("postEventFromNative", Object.class, int.class, int.class, int.class, Object.class); m.setAccessible(true);
                for (int id : n.ids) m.invoke(null, ref, 1, id, 0, null);
            } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
        }, n.wait);
    }
    private synchronized void poke() { poked = true; notifyAll(); }
    /** A call that the player's state does not allow: apps learn that from an event. */
    private void wrong(String what) { android.util.Log.e("MediaPlayer", what + " called in state " + state); state = ERROR; post(E_ERROR, -38, 0); }

    @Override public void run() {
        android.os.Process.setThreadPriority(-8);
        try {
            while (true) {
                long wait = step();
                synchronized (this) {
                    if (quit) return;
                    if (wait != 0 && !poked) try { wait(wait < 0 ? 0 : wait); } catch (InterruptedException e) { return; }
                    poked = false;
                    if (quit) return;
                }
            }
        } catch (Exception | OutOfMemoryError e) {
            synchronized (this) { if (quit) return; state = ERROR; notifyAll(); }
            android.util.Log.w("MediaPlayer", "cannot play", e);
            post(E_ERROR, 1, e instanceof Unsupported ? -1010 : -1004);
        } finally { empty(); }
    }
    private static final class Unsupported extends IOException { Unsupported(String s) { super(s); } }
    private void empty() {
        for (long f : pics) Codec.free(f);
        pics.clear();
        if (dec != 0) Codec.close(dec);
        if (aac != 0) closeSound(aac);
        if (tune != 0) Tune.close(tune);
        if (out != null) out.release();
        if (m != 0) closeMovie(m);
        dec = aac = m = tune = 0; out = null;
    }

    /** The tables of an MP4 file, 0 if it is none */
    // not named like the native method, which would take its place
    static long tables(Source src) throws IOException {
        byte[] h = new byte[16];
        for (long at = 0, size; src.read(at, h, 8); at += size) {
            size = be(h, 0);
            int head = 8, type = (int) be(h, 4);
            if (size == 1) { src.read(at, h, 16); size = be(h, 8) << 32 | be(h, 12); head = 16; }
            if (size < head || at == 0 && type != 0x66747970 && type != 0x6d6f6f76 && type != 0x6d646174 && type != 0x66726565 && type != 0x77696465) return 0;
            if (type == 0x6d6f6f76) { int n = (int) (size - head); byte[] t = n <= 0 || n > 64 << 20 ? null : new byte[n]; return t == null || !src.read(at + head, t, n) ? 0 : movie(t, n); }
        }
        return 0;
    }
    private void prepare() throws IOException {
        // the tables are in one box at the top level, before or after the contents
        byte[] h = new byte[16], t = null;
        int n = 0;
        for (long at = 0; t == null; ) {
            if (!src.read(at, h, 8)) throw new Unsupported("no movie in this file");
            long size = be(h, 0);
            int head = 8, type = (int) be(h, 4);
            if (size == 1) { src.read(at, h, 16); size = be(h, 8) << 32 | be(h, 12); head = 16; }
            if (at == 0 && type != 0x66747970 && type != 0x6d6f6f76 && type != 0x6d646174 && type != 0x66726565 && type != 0x77696465) {
                if (music()) return;
                // music for which there is no decoder yet goes by without a sound: games stop when they get an error instead
                dur = length(h);
                if (dur < 0) throw new Unsupported("not an MP4 file");
                silent = true;
                post(E_SIZE, 0, 0);
                jump(0);
                return;
            }
            if (type == 0x6d6f6f76) { n = (int) (size - head); if (n <= 0 || n > 64 << 20) throw new Unsupported("tables of " + n + " bytes"); t = new byte[n]; if (!src.read(at + head, t, n)) throw new Unsupported("the file ends early"); }
            if (size < head) throw new Unsupported("no movie in this file");
            at += size;
        }
        m = movie(t, n);
        if (m == 0) throw new Unsupported("no tracks");
        v = track(m, true); a = track(m, false);
        if (v != null && v[5] == 0) android.util.Log.w("MediaPlayer", "no decoder for " + codec(m, v[0]));
        if (a != null && a[5] != 0) aac = sound(m, a[0]);
        if (v != null && v[5] != 0) { int k = sort(m, v[0]); hevc = k == 1; dec = Codec.open(k); configure(dec, m, v[0]); }
        if (dec == 0 && aac == 0) throw new Unsupported("no decoder for these tracks");
        if (aac != 0) { rate = rate(aac); ch = channels(aac); pcm = new short[2048 * ch]; }
        dur = duration(m);
        if (v != null) { boolean turn = v[4] % 180 != 0; width = turn ? v[3] : v[2]; height = turn ? v[2] : v[3]; post(E_SIZE, width, height); } else post(E_SIZE, 0, 0);
        jump(0);
        if (LOG) log("prepared: " + width + "x" + height + ", " + dur / 1000 + " ms, sound " + rate + " Hz " + ch);
    }
    /** Is it a file with nothing but sound? */
    private boolean music() throws IOException {
        // from the net there may be only a part of it yet
        for (long need = 1 << 16; ; need *= 4) {
            for (byte[] one = new byte[1]; !src.have(need); ) if (!src.read(need - 1, one, 1)) break;
            len = src.size();
            tune = Tune.open(src.file(), src.from(), len > 0 ? len : Long.MAX_VALUE >> 1);
            if (tune != 0 || src.have(Long.MAX_VALUE >> 1) || need > 1 << 24) break;
        }
        if (tune == 0) return false;
        long[] i = Tune.info(tune);
        rate = (int) i[0]; ch = (int) i[1];
        pcm = new short[4096];
        dur = i[2] * 1000000 / rate;
        post(E_SIZE, 0, 0);
        jump(0);
        if (LOG) log("prepared: " + Tune.mime(tune) + ", " + dur / 1000 + " ms, " + rate + " Hz " + ch);
        return true;
    }
    /** How long a file with music is, in microseconds; -1: it is something else */
    private long length(byte[] h) throws IOException {
        long size = src.size();
        String id = new String(h, 0, 4, java.nio.charset.StandardCharsets.ISO_8859_1);
        byte[] b = new byte[4096];
        int n = (int) Math.min(b.length, size);
        if (n < 32 || !src.read(0, b, n)) return -1;
        if (id.equals("RIFF")) { long rate = le(b, 28, 4); return rate <= 0 ? 0 : Math.max(0, size - 44) * 1000000 / rate; }
        if (id.equals("fLaC")) { long rate = (be(b, 18) >> 12) & 0xfffff, all = (be(b, 21) & 15) << 32 | be(b, 22); return rate == 0 ? 0 : all * 1000000 / rate; }
        if (id.equals("MThd")) return 60000000;
        if (id.equals("OggS")) {
            boolean opus = b[28] == 'O';
            long rate = opus ? 48000 : le(b, 40, 4), end = 0;
            for (long at = Math.max(0, size - 65536); at < size; at += b.length - 27) {
                n = (int) Math.min(b.length, size - at);
                if (!src.read(at, b, n)) break;
                for (int i = 0; i + 14 <= n; i++) if (b[i] == 'O' && b[i + 1] == 'g' && b[i + 2] == 'g' && b[i + 3] == 'S') end = Math.max(end, le(b, i + 6, 8));
            }
            return rate <= 0 ? 0 : end * 1000000 / rate;
        }
        long at = 0;
        if (id.startsWith("ID3")) { at = 10 + ((b[6] & 127) << 21 | (b[7] & 127) << 14 | (b[8] & 127) << 7 | b[9] & 127); if (at + 200 > size || !src.read(at, b, n = (int) Math.min(b.length, size - at))) return -1; }
        for (int i = 0; i + 200 < n; i++) {
            if ((b[i] & 255) != 255 || (b[i + 1] & 0xe6) != 0xe2) continue; // layer III
            int v = b[i + 1] >> 3 & 3, k = b[i + 2] >> 4 & 15, r = b[i + 2] >> 2 & 3;
            if (v == 1 || k == 0 || k == 15 || r == 3) continue;
            int rate = new int[] { 44100, 48000, 32000 }[r] >> (v == 3 ? 0 : v == 2 ? 1 : 2);
            int kbit = v == 3 ? new int[] { 0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320 }[k] : new int[] { 0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160 }[k];
            // the first frame may tell how many follow
            int x = i + 4 + (v == 3 ? (b[i + 3] >> 6 & 3) == 3 ? 17 : 32 : (b[i + 3] >> 6 & 3) == 3 ? 9 : 17);
            if ((b[x] == 'X' && b[x + 1] == 'i' || b[x] == 'I' && b[x + 1] == 'n') && (b[x + 7] & 1) != 0) return be(b, x + 8) * (v == 3 ? 1152 : 576) * 1000000 / rate;
            return (size - at) * 8000 / kbit;
        }
        return -1;
    }
    private static long le(byte[] b, int o, int n) { long v = 0; for (int i = 0; i < n; i++) v |= (b[o + i] & 255L) << 8 * i; return v; }
    private static long be(byte[] b, int o) { return (b[o] & 255L) << 24 | (b[o + 1] & 255) << 16 | (b[o + 2] & 255) << 8 | b[o + 3] & 255; }

    /** Go to another place: from the start before it everything is decoded, but only shown from there. */
    private void jump(long us) {
        for (long f : pics) Codec.free(f);
        pics.clear();
        skip = us; slotAt = 0;
        if (dec != 0) { Codec.flush(dec); vi = us <= 0 ? 0 : find(m, v[0], us); }
        videoEnd = dec == 0; drained = false; fresh = true;
        soundEnd = sys = aac == 0 && tune == 0; left = 0; frames = 0; base = us; wrapped = false;
        if (tune != 0) { base = Tune.seek(tune, us * rate / 1000000) * 1000000 / rate; if (out != null) { out.pause(); out.flush(); } sounding = false; }
        if (aac != 0) { resetSound(aac); ai = us <= 0 ? 0 : find(m, a[0], us); if (out != null) { out.pause(); out.flush(); } sounding = false; }
        sysAt = System.nanoTime();
        at(us, 0);
    }
    /** Where it is. Whoever has just asked for another place (`seek`) has said so himself. */
    private synchronized void at(long us, long when) { if (seek < 0) { pos = us; posAt = when; } }
    /** The time that is heard or seen now */
    private long clock() {
        long now = System.nanoTime();
        if (!sys) {
            long head = out == null ? 0 : out.getPlaybackHeadPosition() & 0xffffffffL;
            if (soundEnd && left == 0 && head >= frames) { sys = true; base += frames * 1000000L / rate; sysAt = now; return base; }
            long t = base + head * 1000000L / rate;
            return wrapped && dur > 0 ? t % dur : t;
        }
        return base + (now - sysAt) / 1000;
    }
    /** The beat of the screen at which this picture is seen. Its time does not fall on one: if always the nearest were taken, now and then two pictures would share one
     *  and the next beat had none. So the distance to the picture before counts, as long as that stays near enough to the sound. */
    private long slot(long ideal, long us) {
        if (slotAt != 0 && us == slotFor) return slotAt;
        long e = Codec.every(), at = Codec.beat(ideal);
        if (slotAt != 0 && us > slotFor) { long c = Codec.beat(slotAt + Math.round((us - slotFor) * 1000. / e) * e); if (Math.abs(c - ideal) < e) at = c; }
        slotFor = us;
        return slotAt = at;
    }
    /** Do what is to be done now. Returns how many milliseconds nothing is, 0 if there is more, -1 if everything is said. */
    private long step() throws IOException {
        int st; Surface s; long sk;
        synchronized (this) { st = state; s = surface; sk = seek; seek = -1; }
        if (st == PREPARING) {
            prepare();
            synchronized (this) { if (state == PREPARING) state = PREPARED; notifyAll(); }
            post(E_PREPARED, 0, 0);
            return 0;
        }
        int pc = src.percent();
        if (pc != told && (pc == 100 || pc >= told + 10)) { told = pc; post(E_BUFFER, pc, 0); }
        if (sk >= 0) { jump(Math.min(sk, Math.max(0, dur))); post(E_SEEKED, 0, 0); }
        boolean go = st == STARTED, starve = false;
        if (st < PREPARED || st == STOPPED || st == ERROR || st == DONE) { silence(); return -1; }

        // sound
        if ((aac != 0 || tune != 0) && go) {
            if (out == null) {
                int mask = ch == 1 ? AudioFormat.CHANNEL_OUT_MONO : AudioFormat.CHANNEL_OUT_STEREO;
                out = new AudioTrack(new AudioAttributes.Builder().setLegacyStreamType(stream).build(), new AudioFormat.Builder().setSampleRate(rate).setChannelMask(mask).setEncoding(AudioFormat.ENCODING_PCM_16BIT).build(), rate / 4 * ch * 2, AudioTrack.MODE_STREAM, session);
                out.setStereoVolume(volL, volR);
            }
            while (true) {
                if (left > 0) { int w = out.write(pcm, off, left, AudioTrack.WRITE_NON_BLOCKING); if (w <= 0) break; off += w; left -= w; frames += w / ch; if (left > 0) break; }
                if (tune != 0) {
                    if (!src.have(len > 0 ? Math.min(len, Tune.place(tune) + 65536) : Tune.place(tune) + 65536)) { starve = frames - (out.getPlaybackHeadPosition() & 0xffffffffL) < rate / 20; break; }
                    off = 0;
                    left = Tune.read(tune, pcm);
                    if (left >= 0) continue;
                    left = 0;
                    // what plays again and again does so without a gap
                    if (loop && frames > 0 && dur > 100000) { Tune.seek(tune, 0); wrapped = true; continue; }
                    soundEnd = true;
                    break;
                }
                if (ai >= a[1]) { soundEnd = true; break; }
                sample(m, a[0], ai, q);
                if (!src.have(q[0] + q[1])) { starve = frames - (out.getPlaybackHeadPosition() & 0xffffffffL) < rate / 20; break; }
                if (!get()) { soundEnd = true; break; }
                ai++;
                off = 0;
                left = decode(aac, buf, (int) q[1], pcm);
                // what lies before the place asked for is only there to warm up
                if (q[2] + left / ch * 1000000L / rate <= skip) left = 0; else if (frames == 0 && base != q[2]) base = q[2];
            }
        }
        // pictures
        while (!videoEnd && pics.size() < AHEAD) {
            long f = Codec.next(dec);
            if (f != 0) { if (Codec.time(f) < skip - 1000 && !(vi >= v[1])) Codec.free(f); else pics.add(f); continue; }
            if (vi < v[1]) {
                sample(m, v[0], vi, q);
                if (!src.have(q[0] + q[1])) { starve |= pics.isEmpty(); break; }
                if (!get()) { vi = v[1]; continue; }
                vi++;
                picture(dec, m, v[0], buf, (int) q[1], q[2]);
            } else if (!drained) { drained = true; Codec.drain(dec); } else { videoEnd = true; break; }
        }
        if (go && !pics.isEmpty()) Codec.want(pics.peek());
        while (dec != 0 && !Codec.work(dec, 300)) Thread.yield();
        if (go && starve != waiting) { waiting = starve; post(E_INFO, starve ? I_WAITING : I_ENOUGH, 0); }
        if (!go || starve) { silence(); if (fresh && !pics.isEmpty() && s != null && s.isValid()) { fresh = false; show(pics.poll(), s); } return go ? 100 : -1; }
        if (!sounding) { sounding = true; if (out != null) out.play(); if (sys) sysAt = System.nanoTime(); }

        long at = clock(), then = System.nanoTime();
        at(at, then);
        long wait = 50;
        if (!pics.isEmpty()) {
            long f = pics.peek(), due = Codec.time(f) - at;
            // the app hears of it, and draws at the beat: it has to be there soon after the one before that
            long left = due > 200000 ? due * 1000 : slot(then + due * 1000, Codec.time(f)) - Codec.every() * 8 / 10 - then;
            if (left <= 0) {
                pics.poll();
                // too late, and the next one is due as well
                if (due < -40000 && !pics.isEmpty() && Codec.time(pics.peek()) <= at) Codec.free(f); else { fresh = false; show(f, s); }
                return 0;
            }
            wait = Math.min(wait, Math.max(1, left / 1000000));
        } else if (videoEnd && soundEnd && left == 0 && (aac == 0 && tune == 0 || sys) && (!silent || at >= dur)) {
            if (loop) { jump(0); return 0; }
            silence();
            at(Math.max(pos, dur), 0);
            synchronized (this) { if (state != STARTED || seek >= 0) return 0; state = DONE; }
            post(E_COMPLETE, 0, 0);
            return -1;
        }
        return wait;
    }
    private boolean get() throws IOException { int n = (int) q[1]; if (q[1] < 0 || q[1] > 64 << 20) return false; if (buf.length < n) buf = new byte[Math.max(n, buf.length * 2)]; return src.read(q[0], buf, n); }
    private void silence() { if (!sounding) return; long c = clock(); sounding = false; slotAt = 0; if (out != null) out.pause(); if (sys) { base = c; } at(c, 0); }
    private void show(long f, Surface s) {
        if (s != null && s.isValid()) Codec.show(f, s, System.nanoTime(), v[4]);
        Codec.free(f);
        if (!shown) { shown = true; post(E_INFO, I_SHOWN, 0); }
    }

    // ---- what MediaPlayer calls ----
    static void native_setup(MediaPlayer p, Object ref) { all.put(p, new Player(ref, android.media.AudioSystem.newAudioSessionId())); }
    static void native_finalize(MediaPlayer p) { _release(p); }
    static void _release(MediaPlayer p) { Player x = all.remove(p); if (x != null) x.end(); }
    static void _reset(MediaPlayer p) {
        Player x = of(p);
        if (x.end()) return;
        // its thread hangs in something of the app: that one ends when it comes back, with what belongs to it, and has nothing to do with what comes now
        Player n = new Player(x.ref, x.session);
        n.stream = x.stream; n.volL = x.volL; n.volR = x.volR; n.surface = x.surface;
        all.put(p, n);
    }
    /** False if the thread does not end */
    private boolean end() {
        Source s;
        Thread t;
        synchronized (this) { s = src; t = thread; thread = null; quit = true; state = IDLE; notifyAll(); }
        if (s != null) s.close();
        // the thread lets go of the surface and the decoder before anybody else gets them
        if (t != null && t != Thread.currentThread()) {
            boolean hit = false;
            for (long till = System.nanoTime() + 2000000000L, left; t.isAlive() && (left = (till - System.nanoTime()) / 1000000) > 0; ) try { t.join(left); } catch (InterruptedException e) { hit = true; }
            if (hit) Thread.currentThread().interrupt();
        }
        if (surface != null) Codec.rest(surface);
        if (t != null && t.isAlive()) return false;
        synchronized (this) { src = null; quit = false; seek = -1; pos = posAt = 0; dur = -1; width = height = 0; told = -1; shown = waiting = sounding = silent = false; loop = false; }
        return true;
    }
    private synchronized void source(Source s) { if (state != IDLE) { s.close(); throw new IllegalStateException("there is a data source already"); } src = s; state = SOURCE; }
    static void nativeSetDataSource(MediaPlayer p, IBinder http, String path, String[] keys, String[] values) throws IOException {
        Player x = of(p);
        if (LOG) x.log("source " + path);
        if (path.startsWith("http://") || path.startsWith("https://")) { x.source(x.new Web(path, keys, values)); return; }
        if (path.startsWith("content://settings/")) { x.source(new App(new Bell(!path.contains("notification")))); return; }
        try (java.io.FileInputStream f = new java.io.FileInputStream(path.startsWith("file://") ? android.net.Uri.parse(path).getPath() : path)) { x.source(new Fd(f.getFD(), 0, f.getChannel().size())); }
    }
    static void _setDataSource(MediaPlayer p, FileDescriptor fd, long off, long len) throws IOException {
        long size;
        try { size = Os.fstat(fd).st_size; } catch (ErrnoException e) { throw new IOException(e); }
        of(p).source(new Fd(fd, off, Math.min(len, Math.max(0, size - off))));
    }
    static void _setDataSource(MediaPlayer p, MediaDataSource s) { of(p).source(new App(s)); }
    static void prepareAsync(MediaPlayer p) { of(p).go(); }
    static void _prepare(MediaPlayer p) throws IOException {
        Player x = of(p);
        x.go();
        synchronized (x) { while (x.state == PREPARING) try { x.wait(); } catch (InterruptedException e) { throw new IOException(e); } if (x.state == ERROR) throw new IOException("Prepare failed.: status=0x1"); }
    }
    private synchronized void go() {
        if (state != SOURCE && state != STOPPED) throw new IllegalStateException("prepare called in state " + state);
        // its thread is still there, with everything that it has found out
        if (state == STOPPED && (m != 0 || tune != 0 || silent)) { state = PREPARED; seek = 0; poke(); post(E_PREPARED, 0, 0); return; }
        state = PREPARING;
        thread = new Thread(null, this, "player", 256 << 10);
        thread.setDaemon(true);
        thread.start();
    }
    static void _start(MediaPlayer p) { Player x = of(p); synchronized (x) { if (x.state == DONE) x.seek = 0; else if (x.state != PREPARED && x.state != PAUSED && x.state != STARTED) { x.wrong("start"); return; } x.state = STARTED; x.poke(); } }
    // On a phone it is an error to pause what is only prepared or stopped. There are apps that answer that with a new
    // player which they pause again, for ever: here it is just quiet already.
    static void _pause(MediaPlayer p) { Player x = of(p); synchronized (x) { if (x.state == PAUSED || x.state == DONE || x.state == PREPARED || x.state == STOPPED) return; if (x.state != STARTED) { x.wrong("pause"); return; } x.state = PAUSED; x.poke(); } }
    static void _stop(MediaPlayer p) { Player x = of(p); synchronized (x) { if (x.state < PREPARED || x.state == ERROR) { x.wrong("stop"); return; } x.state = STOPPED; x.poke(); } }
    static void _seekTo(MediaPlayer p, long ms, int mode) { Player x = of(p); synchronized (x) { if (x.state < PREPARED || x.state == STOPPED || x.state == ERROR) { x.wrong("seekTo"); return; } x.seek = Math.max(0, ms * 1000); x.pos = x.seek; x.posAt = 0; if (x.state == DONE) x.state = PAUSED; x.poke(); } }
    static void _setVideoSurface(MediaPlayer p, Surface s) { Player x = of(p); synchronized (x) { x.surface = s; x.fresh = true; x.poke(); } }
    static void _setVolume(MediaPlayer p, float l, float r) { Player x = of(p); x.volL = l; x.volR = r; AudioTrack t = x.out; if (t != null) t.setStereoVolume(l, r); }
    static void _setAudioStreamType(MediaPlayer p, int t) { of(p).stream = t; }
    static int _getAudioStreamType(MediaPlayer p) { return of(p).stream; }
    static boolean setParameter(MediaPlayer p, int key, Parcel v) { return true; }
    static void setLooping(MediaPlayer p, boolean on) { of(p).loop = on; }
    static boolean isLooping(MediaPlayer p) { return of(p).loop; }
    static boolean isPlaying(MediaPlayer p) { return of(p).state == STARTED; }
    static int getCurrentPosition(MediaPlayer p) {
        Player x = of(p);
        long t = x.posAt, us = x.pos;
        if (t != 0 && x.state == STARTED) us += Math.min(100000, (System.nanoTime() - t) / 1000);
        return (int) (Math.max(0, x.dur > 0 ? Math.min(us, x.dur) : us) / 1000);
    }
    static int getDuration(MediaPlayer p) { Player x = of(p); if (x.dur < 0) { if (x.state == ERROR || x.state == IDLE) synchronized (x) { x.wrong("getDuration"); } return -1; } return (int) (x.dur / 1000); }
    static int getVideoWidth(MediaPlayer p) { return of(p).width; }
    static int getVideoHeight(MediaPlayer p) { return of(p).height; }
    static int getAudioSessionId(MediaPlayer p) { return of(p).session; }
    static void setAudioSessionId(MediaPlayer p, int id) { }
    static PlaybackParams getPlaybackParams(MediaPlayer p) { return new PlaybackParams().setSpeed(of(p).state == STARTED ? 1 : 0).setPitch(1).setAudioFallbackMode(0); }
    static void setPlaybackParams(MediaPlayer p, PlaybackParams q) {
        Player x = of(p);
        float speed;
        try { speed = q.getSpeed(); } catch (IllegalStateException e) { speed = 1; } // nothing said about it
        // any speed but 0 means that it plays from now on
        if (speed == 0) { if (x.state == STARTED) _pause(p); } else if (x.state == PREPARED || x.state == PAUSED || x.state == DONE) _start(p);
    }
    static SyncParams getSyncParams(MediaPlayer p) { return new SyncParams().allowDefaults(); }
    static void setSyncParams(MediaPlayer p, SyncParams q) { }
    static void setNextMediaPlayer(MediaPlayer p, MediaPlayer n) { }
    static void attachAuxEffect(MediaPlayer p, int id) { }
    static void _setAuxEffectSendLevel(MediaPlayer p, float f) { }
    static void _notifyAt(MediaPlayer p, long us) { }
    static int native_invoke(MediaPlayer p, Parcel ask, Parcel answer) {
        Player x = of(p);
        ask.setDataPosition(0);
        ask.enforceInterface("android.media.IMediaPlayer");
        if (ask.readInt() == 1 && answer != null) { // which tracks are there?
            int[][] t = { x.v, x.a };
            answer.writeInt((t[0] != null ? 1 : 0) + (t[1] != null ? 1 : 0));
            for (int i = 0; i < 2; i++) if (t[i] != null) { answer.writeInt(1); answer.writeInt(i + 1); answer.writeString(i > 0 ? "audio/mp4a-latm" : x.hevc ? "video/hevc" : "video/avc"); answer.writeString("und"); }
            answer.setDataPosition(0);
        }
        return 0;
    }
    static boolean native_getMetadata(MediaPlayer p, boolean update, boolean filter, Parcel r) { return false; }
    static int native_setMetadataFilter(MediaPlayer p, Parcel r) { return 0; }
    static PersistableBundle native_getMetrics(MediaPlayer p) { return new PersistableBundle(); }
    static int native_applyVolumeShaper(MediaPlayer p, VolumeShaper.Configuration c, VolumeShaper.Operation o) { return 0; }
    static VolumeShaper.State native_getVolumeShaperState(MediaPlayer p, int id) { return null; }
    static void native_enableDeviceCallback(MediaPlayer p, boolean on) { }
    static int native_getRoutedDeviceId(MediaPlayer p) { return 0; }
    static boolean native_setOutputDevice(MediaPlayer p, int id) { return true; }
    static int native_setRetransmitEndpoint(MediaPlayer p, String a, int port) { return -1; }
}
