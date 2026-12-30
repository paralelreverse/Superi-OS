// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.graphics.Bitmap;
import android.media.Image;
import android.media.MediaCodec;
import android.media.MediaCodecInfo;
import android.media.MediaCodecList;
import android.media.MediaCrypto;
import android.media.MediaFormat;
import android.os.IHwBinder;
import android.os.PersistableBundle;
import android.view.Surface;
import java.lang.ref.WeakReference;
import java.lang.reflect.Constructor;
import java.lang.reflect.Method;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayDeque;
import java.util.HashMap;
import java.util.Map;

/**
 * MediaCodec and MediaCodecList. Their native methods end up here, in static methods of
 * the same name: there are two decoders for pictures, for H.264 and H.265, and they are part of the runtime. Each
 * MediaCodec has a thread that feeds it, a few macroblocks at a time, and that hands
 * pictures to the surface when their time has come. Those for sound go from packet to packet.
 */
public final class Codec implements Runnable {
    /** All decoders: the first ones are for pictures, the others for sound (Tune). */
    private static final int FILMS = 2;
    private static final String[] NAMES = { "OMX.tinydroid.avc.decoder", "OMX.tinydroid.hevc.decoder", "OMX.tinydroid.aac.decoder", "OMX.tinydroid.mp3.decoder", "OMX.tinydroid.vorbis.decoder", "OMX.tinydroid.raw.decoder", "OMX.tinydroid.flac.decoder", "OMX.tinydroid.opus.decoder" }, MIMES = { MediaFormat.MIMETYPE_VIDEO_AVC, MediaFormat.MIMETYPE_VIDEO_HEVC, MediaFormat.MIMETYPE_AUDIO_AAC, MediaFormat.MIMETYPE_AUDIO_MPEG, MediaFormat.MIMETYPE_AUDIO_VORBIS, MediaFormat.MIMETYPE_AUDIO_RAW, MediaFormat.MIMETYPE_AUDIO_FLAC, MediaFormat.MIMETYPE_AUDIO_OPUS };
    private static int find(String[] l, String s) { for (int i = 0; i < l.length; i++) if (l[i].equalsIgnoreCase(s)) return i; return -1; }
    /** Pictures ready for the app before it takes them; the decoder makes them when they are about to be shown. */
    private static final int AHEAD = 2;
    /** So many buffers can be with the app; while it has them all the decoder waits, as on a phone. An app with a callback gets everything at once, and one that
     *  only makes a clip ready keeps it. For pictures there are 32 places: one packet can bring sixteen of them. */
    private static final int MOST = 16, MOST_SOUND = 8;
    /** Is there room for what the next packet brings? */
    private boolean room() { int n = 0; for (Out o : held) if (o != null) n++; return kind >= FILMS ? ready.size() < 6 && n < MOST_SOUND : ready.size() < AHEAD && n < MOST; }
    private static final Peers<Codec> all = new Peers<>(MediaCodec.class);
    private static final boolean LOG = android.os.SystemProperties.getBoolean("debug.codec", false);
    private static void log(MediaCodec c, String s) { android.util.Log.d("Codec", System.identityHashCode(c) % 1000 + " " + Thread.currentThread().getName() + ": " + s); }

    // ---- the decoder: core/src/fw/codec.rs ----
    /** 0: H.264, 1: H.265 */
    static native long open(int kind);
    /** Were there parameter sets, and does it know everything that they ask for? 0: there were none, 1: yes, -1: no */
    static native int fits(long d);
    static native void close(long d);
    static native void push(long d, long at, int size, long time);
    /** Decode up to n macroblocks; true when every picture that will soon be seen is there. */
    static native boolean work(long d, int n);
    /** Is there anything to do for `work`? That changes when a picture is shown or given back. */
    static native boolean due(long d);
    static native void drain(long d);
    static native void flush(long d);
    static native long next(long d);
    static native long time(long f);
    /** {stride, rows, left, top, width, height} */
    static native int[] size(long f);
    /** ns: the time that belongs to it, for whoever takes it from the surface; turn: degrees clockwise until it stands upright */
    static native void show(long f, Surface s, long ns, int turn);
    /** It will be shown soon: `work` makes it now. */
    static native void want(long f);
    /** Which beat of the screen is the nearest to this time, and how long is it from one to the next? In ns */
    static native long beat(long ns);
    static native long every();
    /** Nothing more comes for this surface for now. */
    static native void rest(Surface s);
    static native int copy(long f, ByteBuffer out);
    static native Bitmap picture(long f);
    static native void free(long f);

    private static final class In { int i, off, size, flags; long time; }
    private static final class Out { long f, time, at, ns; int flags, i = -1, size; boolean format; ByteBuffer b; long[] pcm; }
    private final WeakReference<MediaCodec> me;
    private boolean calls; // the app is told by a callback; that one is not kept, it may hold the codec
    private Surface surface;
    private Map<String, Object> format = new HashMap<>(), out;
    /** The input buffers, `each` bytes one after the other. Native memory: it is only there where something was written, and the collector does not count it. */
    private long in;
    private int each;
    private static final sun.misc.Unsafe mem = sun.misc.Unsafe.getUnsafe();
    private final boolean[] mine = new boolean[4]; // input buffers the app holds
    private final ArrayDeque<Integer> spare = new ArrayDeque<>();
    private final ArrayDeque<In> todo = new ArrayDeque<>();
    private final ArrayDeque<Out> ready = new ArrayDeque<>(), shows = new ArrayDeque<>();
    private final Out[] held = new Out[32];
    private int[] dims;
    private long dec;
    private int run; // which start() the thread belongs to; 0: not running
    private int runs;
    private boolean told, rendered, decoding;
    /** Which one of NAMES; the decoder if it is for sound; memory for samples that nobody has at the moment: address, size */
    private final int kind;
    private long ear;
    private final ArrayDeque<long[]> bowls = new ArrayDeque<>();
    private Codec(MediaCodec c, int kind) { me = new WeakReference<>(c); this.kind = kind; }
    private static Codec of(MediaCodec c) { return all.get(c, "codec is released already"); }

    static void native_init() { }
    static void native_setup(MediaCodec c, String name, boolean type, boolean encoder) {
        int k = encoder ? -1 : find(type ? MIMES : NAMES, name);
        if (k < 0) throw new IllegalArgumentException("Failed to initialize " + name + ", error 0xfffffffe");
        android.util.Log.i("Codec", "decoder for " + name);
        all.put(c, new Codec(c, k));
    }
    static void native_finalize(MediaCodec c) { native_release(c); }
    static void native_release(MediaCodec c) { if (LOG) log(c, "release"); Codec x = all.remove(c); if (x != null) synchronized (x) { x.gone = true; x.end(true); } }
    /** Released, maybe in the middle of a flush on another thread: it does not start again. */
    private boolean gone;
    static void native_reset(MediaCodec c) { Codec x = of(c); x.end(true); synchronized (x) { x.surface = null; x.calls = false; x.format = new HashMap<>(); } }
    static void native_setCallback(MediaCodec c, MediaCodec.Callback cb) { of(c).calls = cb != null; }
    static void native_enableOnFrameRenderedListener(MediaCodec c, boolean on) { of(c).rendered = on; }
    static void native_configure(MediaCodec c, String[] k, Object[] v, Surface s, MediaCrypto crypto, IHwBinder d, int flags) {
        Codec x = of(c);
        if ((flags & MediaCodec.CONFIGURE_FLAG_ENCODE) != 0) throw new IllegalArgumentException("this codec cannot encode");
        x.end(true);
        x.format = new HashMap<>();
        for (int i = 0; i < k.length; i++) x.format.put(k[i], v[i]);
        x.surface = s;
        if (LOG) log(c, "configure " + x.format + " " + s);
    }
    static void native_setSurface(MediaCodec c, Surface s) { if (LOG) log(c, "surface " + s); Codec x = of(c); synchronized (x) { x.surface = s; } }
    static void native_setInputSurface(MediaCodec c, Surface s) { throw new IllegalArgumentException("no input surface"); }
    private int num(String k, int d) { Object o = format.get(k); return o instanceof Number ? ((Number) o).intValue() : d; }
    static void native_start(MediaCodec c) { of(c).start(); }
    private byte[] csd(int i) { Object o = format.get("csd-" + i); if (!(o instanceof ByteBuffer)) return null; byte[] b = new byte[((ByteBuffer) o).remaining()]; ((ByteBuffer) o).duplicate().get(b); return b; }
    private synchronized void start() {
        if (gone) throw new IllegalStateException("codec is released already");
        if (kind >= FILMS) { if (ear == 0) ear = Tune.start(MIMES[kind], num(MediaFormat.KEY_SAMPLE_RATE, 44100), num(MediaFormat.KEY_CHANNEL_COUNT, 2), csd(0), csd(1)); if (ear == 0) throw new IllegalStateException("start failed"); }
        else if (dec == 0) {
            dec = open(kind);
            for (int i = 0; i < 3; i++) { Object o = format.get("csd-" + i); if (o instanceof ByteBuffer) { byte[] b = new byte[((ByteBuffer) o).remaining()]; ((ByteBuffer) o).duplicate().get(b); long p = mem.allocateMemory(b.length + 1); for (int k = 0; k < b.length; k++) mem.putByte(p + k, b[k]); push(dec, p, b.length, 0); mem.freeMemory(p); } }
            work(dec, 1);
            // ten bits for a sample, for example: the app has to know now that it needs something else
            if (fits(dec) < 0) { close(dec); dec = 0; throw new IllegalStateException("start failed: " + MIMES[kind] + " of a kind that this decoder does not know"); }
        }
        if (in == 0) {
            int n = num(MediaFormat.KEY_MAX_INPUT_SIZE, 0);
            if (kind >= FILMS) n = Math.max(n, 32 << 10); else if (n <= 0) n = Math.max(256 << 10, num(MediaFormat.KEY_WIDTH, 1280) * num(MediaFormat.KEY_HEIGHT, 720) * 3 / 4);
            each = n + 63 & ~63;
            in = mem.allocateMemory((long) each * mine.length);
        }
        java.util.Arrays.fill(mine, false);
        spare.clear();
        for (int i = 0; i < mine.length; i++) free(i);
        run = ++runs;
        Thread t = new Thread(null, this, "codec", 256 << 10);
        t.setDaemon(true);
        t.start();
    }
    /** An input buffer is empty again. */
    private void free(int i) { if (calls) { mine[i] = true; post(1, i, null); } else spare.add(i); notifyAll(); }
    private static Method post;
    private void post(int what, int i, Object o) {
        MediaCodec c = me.get();
        if (c == null) return;
        try {
            if (post == null) { post = MediaCodec.class.getDeclaredMethod("postEventFromNative", int.class, int.class, int.class, Object.class); post.setAccessible(true); }
            if (what > 0) post.invoke(c, 1, what, i, o); else post.invoke(c, -what, 0, 0, o);
        } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
    }
    static void native_stop(MediaCodec c) { of(c).end(true); }
    static void native_flush(MediaCodec c) { if (LOG) log(c, "flush"); Codec x = of(c); boolean on;
        synchronized (x) { on = x.run != 0; x.between = on && !x.calls; }
        try {
            x.end(false);
            // On a phone it takes a few milliseconds, and a thread that was just about to wait for output comes back at once. If it came
            // right after a flush that takes no time it would wait for ever: VLC gives it nothing to decode until it has come back.
            if (x.between) synchronized (x) { for (long left = 3_000_000, end = System.nanoTime() + left; x.taker != null && x.taker != Thread.currentThread() && left > 0; left = end - System.nanoTime()) try { x.wait(left / 1000000 + 1); } catch (InterruptedException e) { Thread.currentThread().interrupt(); break; } }
            if (on && !x.calls) x.start();
        } finally { synchronized (x) { x.between = false; } }
    }
    /** In the middle of a flush: for another thread that asks for a buffer just now it runs all the time. */
    private boolean between;
    /** Who takes what comes out */
    private Thread taker;
    /** Stop the thread and forget all buffers. */
    private synchronized void end(boolean close) {
        run = 0;
        notifyAll();
        // the thread may be in the middle of its work with what is given back below: somebody who is cancelled waits for that, too
        boolean hit = false;
        while (decoding) try { wait(); } catch (InterruptedException e) { hit = true; }
        if (hit) Thread.currentThread().interrupt();
        for (Out o : ready) free(o); for (Out o : shows) free(o);
        for (int i = 0; i < held.length; i++) if (held[i] != null) { free(held[i]); held[i] = null; }
        ready.clear(); shows.clear(); todo.clear(); spare.clear();
        if (ear != 0) { if (close) { Tune.stop(ear); ear = 0; mem.freeMemory(in); in = 0; dims = null; out = null; for (long[] b : bowls) mem.freeMemory(b[0]); bowls.clear(); } else Tune.restart(ear); return; }
        if (dec == 0) return;
        if (close) { close(dec); dec = 0; mem.freeMemory(in); in = 0; told = false; dims = null; if (surface != null) rest(surface); } else flush(dec);
    }
    private void free(Out o) { if (o.f != 0) { free(o.f); o.f = 0; } else if (o.pcm != null) { bowls.add(o.pcm); o.pcm = null; } }
    /** Sound: one packet after the other, a few of them before the app takes them */
    private void hear(int id) {
        while (true) {
            In i;
            synchronized (this) {
                while (run == id && (todo.isEmpty() || !room())) try { wait(); } catch (InterruptedException e) { return; }
                if (run != id) return;
                i = todo.poll();
                decoding = true;
            }
            boolean last = (i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
            // the setup may come as a packet as well
            int n = i.size > 0 && (i.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0 ? Tune.packet(ear, in + (long) each * i.i + i.off, i.size) : 0;
            Out o = null;
            if (n > 0 || last) {
                o = new Out();
                o.time = i.time; o.size = n; o.flags = last ? MediaCodec.BUFFER_FLAG_END_OF_STREAM : 0;
                if (n > 0) { synchronized (this) { o.pcm = bowls.poll(); } if (o.pcm != null && o.pcm[1] < n) { mem.freeMemory(o.pcm[0]); o.pcm = null; } if (o.pcm == null) { int k = Math.max(n, 8192); o.pcm = new long[] { mem.allocateMemory(k), k }; } Tune.take(ear, o.pcm[0]); }
            }
            synchronized (this) {
                decoding = false;
                notifyAll();
                if (run != id) { if (o != null) free(o); return; }
                free(i.i);
                if (o != null) add(o);
            }
        }
    }

    @Override public void run() {
        int id;
        android.os.Process.setThreadPriority(-8);
        synchronized (this) { id = run; }
        if (kind >= FILMS) { if (id != 0) hear(id); return; }
        while (true) {
            In i;
            long d;
            synchronized (this) {
                while (true) {
                    if (run != id || id == 0) return;
                    long now = System.nanoTime(), wait = 0;
                    while (!shows.isEmpty() && shows.peek().at <= now + 1000000) show(shows.poll(), now);
                    if (!shows.isEmpty()) wait = Math.max(1, (shows.peek().at - now) / 1000000);
                    if (!todo.isEmpty() && room() || due(dec)) break;
                    try { wait(wait); } catch (InterruptedException e) { return; }
                }
                i = room() ? todo.poll() : null;
                d = dec;
                decoding = true;
            }
            if (i != null && i.size > 0) push(d, in + (long) each * i.i + i.off, i.size, i.time);
            boolean last = i != null && (i.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0;
            if (last) drain(d);
            while (!work(d, 300)) { if (!shows.isEmpty()) synchronized (this) { long now = System.nanoTime(); while (!shows.isEmpty() && shows.peek().at <= now + 1000000) show(shows.poll(), now); } Thread.yield(); }
            synchronized (this) {
                decoding = false;
                notifyAll();
                if (run != id) return;
                if (i != null) free(i.i);
                for (long f; (f = next(d)) != 0; ) { Out o = new Out(); o.f = f; o.time = time(f); add(o); }
                if (last) { Out o = new Out(); o.time = i.time; o.flags = MediaCodec.BUFFER_FLAG_END_OF_STREAM; add(o); }
            }
        }
    }
    private void add(Out o) {
        if (o.pcm != null) {
            int[] s = { Tune.rate(ear), Tune.channels(ear) };
            if (dims == null || !java.util.Arrays.equals(s, dims)) {
                dims = s;
                Map<String, Object> m = new HashMap<>();
                m.put(MediaFormat.KEY_MIME, MediaFormat.MIMETYPE_AUDIO_RAW); m.put(MediaFormat.KEY_SAMPLE_RATE, s[0]); m.put(MediaFormat.KEY_CHANNEL_COUNT, s[1]); m.put(MediaFormat.KEY_PCM_ENCODING, 2);
                out = m;
                if (calls) post(4, 0, m); else { Out n = new Out(); n.format = true; ready.add(n); }
            }
        }
        if (o.f != 0) {
            int[] s = size(o.f);
            if (dims == null || !java.util.Arrays.equals(s, dims)) {
                dims = s;
                Map<String, Object> m = new HashMap<>();
                m.put(MediaFormat.KEY_MIME, MediaFormat.MIMETYPE_VIDEO_RAW);
                m.put(MediaFormat.KEY_WIDTH, s[4]); m.put(MediaFormat.KEY_HEIGHT, s[5]);
                m.put(MediaFormat.KEY_STRIDE, s[4]); m.put(MediaFormat.KEY_SLICE_HEIGHT, s[5]);
                m.put("crop-left", 0); m.put("crop-top", 0); m.put("crop-right", s[4] - 1); m.put("crop-bottom", s[5] - 1);
                m.put(MediaFormat.KEY_COLOR_FORMAT, surface != null ? MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface : MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Planar);
                out = m;
                if (calls) post(4, 0, m); else { Out n = new Out(); n.format = true; ready.add(n); }
            }
        }
        if (calls) { MediaCodec.BufferInfo b = new MediaCodec.BufferInfo(); int i = hold(o, b); post(2, i, b); } else ready.add(o);
        notifyAll();
    }
    /** How much a picture takes. It need not be as large as the newest one. */
    private static int bytes(Out o) { int[] s = size(o.f); return s[4] * s[5] * 3 / 2; }
    private int hold(Out o, MediaCodec.BufferInfo b) {
        int i = 0;
        while (i < held.length - 1 && held[i] != null) i++;
        if (held[i] != null) free(held[i]);
        held[i] = o; o.i = i;
        b.set(0, kind >= FILMS ? o.size : o.f == 0 ? 0 : surface != null ? 8 : bytes(o), o.time, o.flags);
        return i;
    }
    private void show(Out o, long now) {
        if (surface != null && surface.isValid()) show(o.f, surface, o.ns, num(MediaFormat.KEY_ROTATION, 0));
        if (rendered) { Map<String, Object> m = new HashMap<>(); m.put("0-media-time-us", o.time); m.put("0-system-nano", now); post(-3, 0, m); }
        free(o);
    }

    // ---- buffers ----
    private boolean pause(long us, long end) {
        if (us == 0 || run == 0) return false;
        long left = us < 0 ? 0 : (end - System.nanoTime() + 999999) / 1000000;
        if (us > 0 && left <= 0) return false;
        try { wait(left); } catch (InterruptedException e) { Thread.currentThread().interrupt(); return false; }
        return true;
    }
    static int native_dequeueInputBuffer(MediaCodec c, long us) {
        Codec x = of(c);
        long end = System.nanoTime() + us * 1000;
        synchronized (x) {
            if (x.run == 0 && !x.between) throw new IllegalStateException("not running");
            // who waits when it is flushed has waited long enough: players with a thread that waits without an end count on that
            for (int id = x.run; x.spare.isEmpty(); ) if (x.run != id || !x.pause(us, end)) return MediaCodec.INFO_TRY_AGAIN_LATER;
            int i = x.spare.poll();
            x.mine[i] = true;
            return i;
        }
    }
    static void native_queueInputBuffer(MediaCodec c, int i, int off, int size, long time, int flags) {
        Codec x = of(c);
        synchronized (x) {
            if (x.run == 0 || i < 0 || i >= x.mine.length || !x.mine[i]) throw new IllegalStateException("input buffer " + i + " is not yours");
            if (off < 0 || size < 0 || off + size > x.each) throw new IllegalArgumentException("outside of the buffer");
            x.mine[i] = false;
            In n = new In(); n.i = i; n.off = off; n.size = size; n.time = time; n.flags = flags;
            x.todo.add(n);
            if (LOG) log(c, "in " + i + ": " + size + " bytes at " + time + " flags " + flags);
            x.notifyAll();
        }
    }
    static int native_dequeueOutputBuffer(MediaCodec c, MediaCodec.BufferInfo b, long us) {
        Codec x = of(c);
        long end = System.nanoTime() + us * 1000;
        synchronized (x) {
            if (x.run == 0 && !x.between) throw new IllegalStateException("not running");
            // who waits when it is flushed has waited long enough: players with a thread that waits without an end count on that
            x.taker = Thread.currentThread();
            for (int id = x.run; x.ready.isEmpty(); ) if (x.run != id || !x.pause(us, end)) return MediaCodec.INFO_TRY_AGAIN_LATER;
            Out o = x.ready.poll();
            x.notifyAll();
            int i = o.format ? MediaCodec.INFO_OUTPUT_FORMAT_CHANGED : x.hold(o, b);
            if (i >= 0) x.old(c, i);
            if (LOG) log(c, o.format ? "format " + x.out : "out " + i + ": at " + o.time + " flags " + o.flags);
            return i;
        }
    }
    static void releaseOutputBuffer(MediaCodec c, int i, boolean render, boolean timed, long ns) {
        if (LOG) log(c, "done with " + i + (render ? ", show" + (timed ? " in " + (ns - System.nanoTime()) / 1000000 + " ms" : "") : ""));
        Codec x = of(c);
        synchronized (x) {
            Out o = i < 0 || i >= x.held.length ? null : x.held[i];
            if (o == null) { if (x.run == 0) return; throw new IllegalStateException("output buffer " + i + " is not yours"); }
            x.held[i] = null;
            long now = System.nanoTime();
            o.ns = timed ? ns : o.time * 1000;
            if (!render || o.f == 0) x.free(o);
            else if (timed && ns > now + 2000000 && ns < now + 1000000000L) { o.at = ns; x.shows.add(o); want(o.f); }
            else { while (!x.shows.isEmpty()) x.show(x.shows.poll(), now); x.show(o, now); }
            x.notifyAll();
        }
    }
    private static Constructor<?> direct;
    /** A buffer on this memory; MediaCodec closes those it hands out one by one. */
    static ByteBuffer view(long at, int size) {
        try {
            if (direct == null) { direct = Class.forName("java.nio.DirectByteBuffer").getDeclaredConstructor(long.class, int.class); direct.setAccessible(true); }
            return ((ByteBuffer) direct.newInstance(at, size)).order(ByteOrder.nativeOrder());
        } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
    }
    /** The same for several pieces: address and size of each (hard.rs) */
    static ByteBuffer[] views(long[] at) { ByteBuffer[] r = new ByteBuffer[at.length / 2]; for (int i = 0; i < r.length; i++) r[i] = view(at[2 * i], (int) at[2 * i + 1]); return r; }
    static ByteBuffer getBuffer(MediaCodec c, boolean input, int i) {
        Codec x = of(c);
        synchronized (x) {
            if (input) { if (x.in == 0 || i < 0 || i >= x.mine.length) return null; return view(x.in + (long) x.each * i, x.each); }
            Out o = i < 0 || i >= x.held.length ? null : x.held[i];
            if (x.kind >= FILMS) return o == null ? null : view(o.pcm == null ? x.in : o.pcm[0], o.size);
            if (o == null || x.surface != null || o.f == 0) return null;
            if (o.b == null) { o.b = ByteBuffer.allocateDirect(bytes(o)).order(ByteOrder.nativeOrder()); copy(o.f, o.b); }
            return o.b;
        }
    }
    /** Apps that still use getOutputBuffers() look into the array that they got once: that is where a buffer has to be, too. One of its own, as
     *  MediaCodec closes it when the app asks for the same one by its number. */
    private void old(MediaCodec c, int i) {
        ByteBuffer[] l = (ByteBuffer[]) mem.getObject(c, CACHED);
        if (l == null || i >= l.length) return;
        ByteBuffer b = getBuffer(c, false, i);
        l[i] = b == null || kind >= FILMS ? b : view(((sun.nio.ch.DirectBuffer) b).address(), b.capacity());
    }
    private static final long CACHED;
    static { try { CACHED = mem.objectFieldOffset(MediaCodec.class.getDeclaredField("mCachedOutputBuffers")); } catch (NoSuchFieldException e) { throw new RuntimeException(e); } }
    static ByteBuffer[] getBuffers(MediaCodec c, boolean input) {
        Codec x = of(c);
        synchronized (x) {
            ByteBuffer[] r = new ByteBuffer[input ? x.mine.length : x.held.length];
            if (input) for (int i = 0; i < r.length; i++) r[i] = getBuffer(c, true, i);
            return r;
        }
    }
    private static Constructor<?> image;
    /** A decoded picture without a surface: three planes, one after the other */
    static Image getImage(MediaCodec c, boolean input, int i) {
        Codec x = of(c);
        synchronized (x) {
            ByteBuffer b = input || x.kind >= FILMS ? null : getBuffer(c, false, i);
            if (b == null) return null;
            int[] s = size(x.held[i].f); int w = s[4], h = s[5], n = w * h;
            ByteBuffer f = ByteBuffer.allocate(104).order(ByteOrder.nativeOrder());
            // what MediaImage2 says: YUV, planes, size, bits; then for each plane where it begins, its steps, and how much coarser it is
            for (int v : new int[] { 1, 3, w, h, 8, 8, 0, 1, w, 1, 1, n, 1, w / 2, 2, 2, n + n / 4, 1, w / 2, 2, 2 }) f.putInt(v);
            f.clear();
            try {
                if (image == null) { image = Class.forName("android.media.MediaCodec$MediaImage").getDeclaredConstructor(ByteBuffer.class, ByteBuffer.class, boolean.class, long.class, int.class, int.class, android.graphics.Rect.class); image.setAccessible(true); }
                return (Image) image.newInstance(b, f, true, x.held[i].time, 0, 0, null);
            } catch (ReflectiveOperationException e) { throw new RuntimeException(e); }
        }
    }
    static Map<String, Object> getFormatNative(MediaCodec c, boolean input) {
        Codec x = of(c);
        if (!input && x.out != null) return new HashMap<>(x.out);
        Map<String, Object> m = new HashMap<>(x.format);
        if (!input) m.put(MediaFormat.KEY_MIME, x.kind >= FILMS ? MediaFormat.MIMETYPE_AUDIO_RAW : MediaFormat.MIMETYPE_VIDEO_RAW);
        return m;
    }
    static Map<String, Object> getOutputFormatNative(MediaCodec c, int i) { return getFormatNative(c, false); }
    static PersistableBundle native_getMetrics(MediaCodec c) { return new PersistableBundle(); }
    static String getCanonicalName(MediaCodec c) { return NAMES[of(c).kind]; }
    static MediaCodecInfo getOwnCodecInfo(MediaCodec c) { return MediaCodecList.getCodecInfoAt(of(c).kind); }

    // ---- MediaCodecList ----
    static int native_getCodecCount() { return NAMES.length; }
    static String getCodecName(int i) { return NAMES[i]; }
    static String getCanonicalName(int i) { return NAMES[i]; }
    static int getAttributes(int i) { return i >= FILMS ? 4 : 2 | 8; /* from the vendor, as quick as hardware; those for sound are only software */ }
    static String[] getSupportedTypes(int i) { return new String[] { MIMES[i] }; }
    static int findCodecByName(String n) { return find(NAMES, n); }
    static Map<String, Object> native_getGlobalSettings() { return new HashMap<>(); }
    static MediaCodecInfo.CodecCapabilities getCodecCapabilities(int i, String type) throws ReflectiveOperationException {
        android.util.Log.d("Codec", "asked for " + type);
        if (i >= FILMS) {
            MediaCodecInfo.CodecProfileLevel[] l = new MediaCodecInfo.CodecProfileLevel[i == FILMS ? 3 : 0];
            for (int k = 0; k < l.length; k++) { l[k] = new MediaCodecInfo.CodecProfileLevel(); l[k].profile = new int[] { 2, 5, 29 }[k]; }
            Map<String, Object> f = new HashMap<>(), c = new HashMap<>();
            f.put(MediaFormat.KEY_MIME, MIMES[i]);
            c.put(MediaFormat.KEY_MIME, MIMES[i]); c.put("max-channel-count", "8"); c.put("sample-rate-ranges", "7350,8000,11025,12000,16000,22050,24000,32000,44100,48000,64000,88200,96000"); c.put("bitrate-range", "1-21000000"); c.put("max-concurrent-instances", "32");
            return caps(l, new int[0], f, c);
        }
        // ten bits are not among them: apps have their own ways for that
        int[] p = i == 1 ? new int[] { MediaCodecInfo.CodecProfileLevel.HEVCProfileMain } : new int[] { MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline, MediaCodecInfo.CodecProfileLevel.AVCProfileMain, MediaCodecInfo.CodecProfileLevel.AVCProfileHigh, 0x10000, 0x80000 };
        MediaCodecInfo.CodecProfileLevel[] l = new MediaCodecInfo.CodecProfileLevel[p.length];
        for (int k = 0; k < p.length; k++) { l[k] = new MediaCodecInfo.CodecProfileLevel(); l[k].profile = p[k]; l[k].level = i == 1 ? MediaCodecInfo.CodecProfileLevel.HEVCMainTierLevel41 : MediaCodecInfo.CodecProfileLevel.AVCLevel41; }
        int[] colors = { MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible, MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Planar };
        Map<String, Object> f = new HashMap<>(), c = new HashMap<>();
        f.put(MediaFormat.KEY_MIME, MIMES[i]);
        c.put(MediaFormat.KEY_MIME, MIMES[i]);
        c.put("size-range", "16x16-1920x1920"); c.put("alignment", "2x2"); c.put("block-size", "16x16"); c.put("blocks-per-second-range", "1-489600"); c.put("block-count-range", "1-8192"); c.put("frame-rate-range", "1-120"); c.put("bitrate-range", "1-40000000");
        c.put("max-concurrent-instances", "8"); c.put("feature-adaptive-playback", 0);
        return caps(l, colors, f, c);
    }
    private static MediaCodecInfo.CodecCapabilities caps(MediaCodecInfo.CodecProfileLevel[] l, int[] colors, Map<String, Object> f, Map<String, Object> c) throws ReflectiveOperationException {
        Constructor<MediaCodecInfo.CodecCapabilities> k = MediaCodecInfo.CodecCapabilities.class.getDeclaredConstructor(MediaCodecInfo.CodecProfileLevel[].class, int[].class, boolean.class, Map.class, Map.class);
        k.setAccessible(true);
        return k.newInstance(l, colors, false, f, c);
    }
}
