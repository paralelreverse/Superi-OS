package tinydroid;

import android.media.MediaCodec;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.view.Surface;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.lang.reflect.Constructor;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;

/** What native code calls AMediaCodec, AMediaFormat, AMediaExtractor, AMediaMuxer and AImageReader: core/src/a64/mediandk.rs. */
final class Ndk {
    private static final sun.misc.Unsafe mem = sun.misc.Unsafe.getUnsafe();
    private static final int OK = 0, UNKNOWN = -10000, UNSUPPORTED = -10002, WRONG = -10004;
    /** What native code holds, by the number that it has instead of an address */
    private static final HashMap<Long, Object> all = new HashMap<>();
    private static long last = 0x4d0000;
    private static long add(Object o) { synchronized (all) { last += 16; all.put(last, o); return last; } }
    private static Object get(long h) { synchronized (all) { return all.get(h); } }
    private static Object drop(long h) { synchronized (all) { return all.remove(h); } }

    private static final class Format {
        MediaFormat f;
        /** Strings and buffers that native code was shown; they are there until the next one of that name, or the end. */
        final HashMap<String, Long> shown = new HashMap<>();
        Format(MediaFormat f) { this.f = f; }
        long show(String k, byte[] b, boolean text) {
            long p = mem.allocateMemory(b.length + 1);
            for (int i = 0; i < b.length; i++) mem.putByte(p + i, b[i]);
            mem.putByte(p + b.length, (byte) 0);
            Long old = shown.put(k, p);
            if (old != null) mem.freeMemory(old);
            return p;
        }
        void end() { for (long p : shown.values()) mem.freeMemory(p); shown.clear(); }
    }
    private static final class Player {
        final MediaCodec c; Surface s; final MediaCodec.BufferInfo b = new MediaCodec.BufferInfo();
        /** They are there as long as native code may use them. */
        final HashMap<Integer, ByteBuffer> out = new HashMap<>();
        Player(MediaCodec c) { this.c = c; }
    }
    static native long surface(long window);
    private static Constructor<Surface> made;
    private static Surface window(long w) throws ReflectiveOperationException {
        if (w == 0) return null;
        if (made == null) { made = Surface.class.getDeclaredConstructor(long.class); made.setAccessible(true); }
        return made.newInstance(surface(w));
    }
    private static String text(long p) {
        if (p == 0) return null;
        ByteArrayOutputStream o = new ByteArrayOutputStream();
        for (byte b; (b = mem.getByte(p)) != 0; p++) o.write(b);
        return new String(o.toByteArray(), StandardCharsets.UTF_8);
    }
    private static byte[] bytes(long p, long n) { byte[] b = new byte[(int) n]; for (int i = 0; i < b.length; i++) b[i] = mem.getByte(p + i); return b; }
    private static byte[] bytes(ByteBuffer o) { ByteBuffer d = o.duplicate(); d.rewind(); byte[] b = new byte[d.remaining()]; d.get(b); return b; }
    private static long address(ByteBuffer b, long size) { if (b == null) return 0; if (size != 0) mem.putLong(size, b.capacity()); return ((sun.nio.ch.DirectBuffer) b).address(); }

    static long call(int op, long a, long b, long c, long d, long e, long f) {
        try { return op < 21 ? format(op, a, b, c, d, e, f) : op < 48 ? codec(op, a, b, c, d, e, f) : op < 66 ? extractor(op, a, b, c, d) : op < 80 ? reader(op, a, b, c, d, e, f) : op < 92 ? image(op, a, b, c, d) : muxer(op, a, b, c, d); }
        catch (Throwable t) {
            android.util.Log.w("NdkMedia", "function " + op, t);
            // a pointer, or true and false: there is none
            return op < 21 || op == 29 || op == 30 || op >= 34 && op <= 36 || op == 53 || op == 54 || op == 62 || op == 92 ? 0 : op >= 57 && op <= 61 ? -1 : UNKNOWN;
        }
    }
    private static long format(int op, long a, long b, long c, long d, long e, long g) {
        if (op == 0) return add(new Format(new MediaFormat()));
        Format f = (Format) (op == 1 ? drop(a) : get(a));
        if (f == null) return op == 1 || op == 20 ? WRONG : 0;
        MediaFormat m = f.f;
        String k = op > 2 && op < 19 ? text(b) : null;
        if (op >= 3 && op <= 8 || op == 14) if (k == null || !m.containsKey(k)) return 0;
        if (op >= 9 && op <= 13 || op >= 16 && op <= 18) if (k == null) return 0;
        switch (op) {
            case 1: f.end(); return OK;
            case 2: return f.show("", m.toString().getBytes(StandardCharsets.UTF_8), true);
            case 3: case 4: case 5: case 6: case 14: {
                // each of them only as what it is
                int t = m.getValueTypeForKey(k);
                if (t != (op == 3 ? MediaFormat.TYPE_INTEGER : op == 4 || op == 6 ? MediaFormat.TYPE_LONG : MediaFormat.TYPE_FLOAT)) return 0;
                if (op == 3) mem.putInt(c, m.getInteger(k)); else if (op == 5) mem.putFloat(c, m.getFloat(k)); else if (op == 14) mem.putDouble(c, m.getFloat(k)); else mem.putLong(c, m.getLong(k));
                return 1;
            }
            case 7: { if (m.getValueTypeForKey(k) != MediaFormat.TYPE_BYTE_BUFFER) return 0; byte[] x = bytes(m.getByteBuffer(k)); mem.putLong(c, f.show(k, x, false)); mem.putLong(d, x.length); return 1; }
            case 8: if (m.getValueTypeForKey(k) != MediaFormat.TYPE_STRING) return 0; mem.putLong(c, f.show(k, m.getString(k).getBytes(StandardCharsets.UTF_8), true)); return 1;
            case 9: m.setInteger(k, (int) c); return 0;
            case 10: case 17: m.setLong(k, c); return 0;
            case 11: m.setFloat(k, Float.intBitsToFloat((int) c)); return 0;
            case 12: m.setString(k, text(c)); return 0;
            case 13: m.setByteBuffer(k, ByteBuffer.wrap(bytes(c, d))); return 0;
            // the rectangles are four numbers in Java
            case 15: { String[] r = { k + "-left", k + "-top", k + "-right", k + "-bottom" }; long[] p = { c, d, e, g }; for (String x : r) if (!m.containsKey(x)) return 0; for (int i = 0; i < 4; i++) mem.putInt(p[i], m.getInteger(r[i])); return 1; }
            case 16: m.setFloat(k, (float) Double.longBitsToDouble(c)); return 0;
            case 18: m.setInteger(k + "-left", (int) c); m.setInteger(k + "-top", (int) d); m.setInteger(k + "-right", (int) e); m.setInteger(k + "-bottom", (int) g); return 0;
            case 19: f.end(); f.f = new MediaFormat(); return 0;
            case 20: { Format o = (Format) get(b); if (o == null) return WRONG; f.end(); f.f = new MediaFormat(o.f); return OK; }
        }
        return 0;
    }
    private static long codec(int op, long a, long b, long c, long d, long e, long f) throws Exception {
        if (op < 24) try { return add(new Player(op == 21 ? MediaCodec.createByCodecName(text(a)) : op == 22 ? MediaCodec.createDecoderByType(text(a)) : MediaCodec.createEncoderByType(text(a)))); } catch (IOException | IllegalArgumentException x) { return 0; }
        if (op == 45) return UNSUPPORTED;
        Player p = (Player) (op == 24 ? drop(a) : get(a));
        if (p == null) return op == 29 || op == 30 || op >= 34 && op <= 36 ? 0 : WRONG;
        int i = (int) b;
        switch (op) {
            case 24: p.c.release(); if (p.s != null) p.s.release(); return OK;
            case 25: { Format m = (Format) get(b); if (m == null) return WRONG; Surface s = window(c), old = p.s; p.c.configure(m.f, s, null, (int) e); p.s = s; if (old != null) old.release(); return OK; }
            case 26: p.c.start(); return OK;
            case 27: p.c.stop(); p.out.clear(); return OK;
            case 28: p.c.flush(); p.out.clear(); return OK;
            case 29: return address(p.c.getInputBuffer(i), c);
            case 30: {
                ByteBuffer o = p.c.getOutputBuffer(i);
                if (o != null) synchronized (p.out) { p.out.put(i, o); }
                return address(o, c);
            }
            case 31: return p.c.dequeueInputBuffer(b);
            case 32: p.c.queueInputBuffer(i, (int) c, (int) d, e, (int) f); return OK;
            case 33: {
                int k; int[] v = new int[3]; long t;
                synchronized (p.b) { k = p.c.dequeueOutputBuffer(p.b, c); v[0] = p.b.offset; v[1] = p.b.size; v[2] = p.b.flags; t = p.b.presentationTimeUs; }
                if (k >= 0) { mem.putInt(b, v[0]); mem.putInt(b + 4, v[1]); mem.putLong(b + 8, t); mem.putInt(b + 16, v[2]); }
                return k;
            }
            case 34: return add(new Format(p.c.getOutputFormat()));
            case 35: return add(new Format(p.c.getInputFormat()));
            case 36: return add(new Format(p.c.getOutputFormat(i)));
            case 37: case 38: synchronized (p.out) { p.out.remove(i); } if (op == 37) p.c.releaseOutputBuffer(i, (c & 1) != 0); else p.c.releaseOutputBuffer(i, c); return OK;
            case 39: { Surface s = window(b), old = p.s; p.c.setOutputSurface(s); p.s = s; if (old != null) old.release(); return OK; }
            case 40: return OK;
            case 41: { byte[] n = p.c.getName().getBytes(StandardCharsets.UTF_8); long q = mem.allocateMemory(n.length + 1); for (int k = 0; k < n.length; k++) mem.putByte(q + k, n[k]); mem.putByte(q + n.length, (byte) 0); mem.putLong(b, q); return OK; }
            case 42: if (b != 0) mem.freeMemory(b); return OK;
        }
        return UNSUPPORTED;
    }
    private static long extractor(int op, long a, long b, long c, long d) throws Exception {
        if (op == 48) return add(new MediaExtractor());
        MediaExtractor x = (MediaExtractor) (op == 49 ? drop(a) : get(a));
        if (x == null) return op == 53 || op == 54 ? 0 : op == 52 ? 0 : WRONG;
        switch (op) {
            case 49: x.release(); return OK;
            case 50: try (android.os.ParcelFileDescriptor f = android.os.ParcelFileDescriptor.fromFd((int) b)) { x.setDataSource(f.getFileDescriptor(), c, d); return OK; }
            case 51: x.setDataSource(text(b)); return OK;
            case 52: return x.getTrackCount();
            case 53: return add(new Format(x.getTrackFormat((int) b)));
            case 54: { MediaFormat m = new MediaFormat(); Object t = Extract.getFileFormatNative(x).get(MediaFormat.KEY_MIME); if (t != null) m.setString(MediaFormat.KEY_MIME, (String) t); return add(new Format(m)); }
            case 55: x.selectTrack((int) b); return OK;
            case 56: x.unselectTrack((int) b); return OK;
            case 57: { long n = x.getSampleSize(); if (n < 0) return -1; if (n > c) return UNKNOWN; return x.readSampleData(Codec.view(b, (int) c), 0); }
            case 58: return x.getSampleFlags();
            case 59: return x.getSampleTrackIndex();
            case 60: return x.getSampleTime();
            case 61: return x.getSampleSize();
            case 62: return x.advance() ? 1 : 0;
            case 63: x.seekTo(b, (int) c); return OK;
            case 64: return x.getCachedDuration();
            case 65: { Format m = (Format) get(b); int t = x.getSampleTrackIndex(); if (m == null || t < 0) return WRONG; m.end(); m.f = x.getTrackFormat(t); return OK; }
        }
        return UNSUPPORTED;
    }

    private static long muxer(int op, long a, long b, long c, long d) throws IOException {
        if (op == 92) try (android.os.ParcelFileDescriptor f = android.os.ParcelFileDescriptor.fromFd((int) a)) { return add(new android.media.MediaMuxer(f.getFileDescriptor(), (int) b)); }
        android.media.MediaMuxer m = (android.media.MediaMuxer) (op == 93 ? drop(a) : get(a));
        if (m == null) return WRONG;
        switch (op) {
            case 93: m.release(); return OK;
            // (the place is in other registers, and nobody here knows where a film was made)
            case 94: return OK;
            case 95: m.setOrientationHint((int) b); return OK;
            case 96: { Format f = (Format) get(b); return f == null ? WRONG : m.addTrack(f.f); }
            case 97: m.start(); return OK;
            case 98: m.stop(); return OK;
            case 99: { MediaCodec.BufferInfo i = new MediaCodec.BufferInfo(); i.set(mem.getInt(d), mem.getInt(d + 4), mem.getLong(d + 8), mem.getInt(d + 16)); m.writeSampleData((int) b, Codec.view(c, i.offset + i.size), i); return OK; }
        }
        return UNSUPPORTED;
    }

    // ---- AImageReader and AImage: an ImageReader of Java, with a window for native code ----
    private static final class Reader { android.media.ImageReader r; Surface s; long window, by, tell; int max; }
    private static final class Pic { android.media.Image i; android.media.Image.Plane[] p; android.hardware.HardwareBuffer h; }
    private static native long windowOf(Surface s);
    private static native void leave(long window);
    private static native void tell(long function, long context, long reader);
    private static native long hard(android.hardware.HardwareBuffer b);
    private static final int NONE = -30001, TOO_MANY = -30002;
    /** Tells all of them that a picture came, as the thread of its own that each has on a phone */
    private static android.os.Handler teller;
    private static long reader(int op, long a, long b, long c, long d, long e, long f) {
        if (op < 68) {
            long to = op == 66 ? e : f; int max = (int) (op == 66 ? d : e), w = (int) a, h = (int) b;
            if (to == 0) return WRONG;
            mem.putLong(to, 0);
            if (w < 1 || h < 1 || max < 1) return WRONG;
            Reader r = new Reader(); r.max = max;
            r.r = op == 66 ? android.media.ImageReader.newInstance(w, h, (int) c, max) : android.media.ImageReader.newInstance(w, h, (int) c, max, d);
            mem.putLong(to, add(r)); return OK;
        }
        Reader r = (Reader) (op == 68 ? drop(a) : get(a));
        if (r == null || op != 68 && op != 78 && op != 79 && b == 0) return WRONG;
        switch (op) {
            case 68: r.r.setOnImageAvailableListener(null, null); if (r.window != 0) leave(r.window); r.r.close(); return OK;
            case 69: synchronized (r) { if (r.window == 0) r.window = windowOf(r.s = r.r.getSurface()); } mem.putLong(b, r.window); return OK;
            case 70: mem.putInt(b, r.r.getWidth()); return OK;
            case 71: mem.putInt(b, r.r.getHeight()); return OK;
            case 72: mem.putInt(b, r.r.getImageFormat()); return OK;
            case 73: mem.putInt(b, r.max); return OK;
            case 74: case 75: case 76: case 77: {
                mem.putLong(b, 0); if (op > 75 && c != 0) mem.putInt(c, -1);
                Pic p = new Pic();
                try { p.i = (op & 1) == 0 ? r.r.acquireNextImage() : r.r.acquireLatestImage(); } catch (IllegalStateException x) { return TOO_MANY; }
                if (p.i == null) return NONE;
                mem.putLong(b, add(p)); return OK;
            }
            case 78: {
                long by = b == 0 ? 0 : mem.getLong(b), to = b == 0 ? 0 : mem.getLong(b + 8);
                r.by = by; r.tell = to;
                if (to == 0) { r.r.setOnImageAvailableListener(null, null); return OK; }
                synchronized (all) { if (teller == null) { android.os.HandlerThread t = new android.os.HandlerThread("AImageReader"); t.start(); teller = new android.os.Handler(t.getLooper()); } }
                r.r.setOnImageAvailableListener(x -> { if (r.tell != 0 && get(a) == r) tell(r.tell, r.by, a); }, teller); return OK;
            }
            // a picture stays as long as somebody has it
            case 79: return OK;
        }
        return UNSUPPORTED;
    }
    private static long image(int op, long a, long b, long c, long d) {
        Pic p = (Pic) (op < 82 ? drop(a) : get(a));
        if (p == null || op > 81 && b == 0 && op < 88) return WRONG;
        android.media.Image i = p.i;
        switch (op) {
            case 80: case 81: if (p.h != null) p.h.close(); i.close(); return OK;
            case 82: mem.putInt(b, i.getWidth()); return OK;
            case 83: mem.putInt(b, i.getHeight()); return OK;
            case 84: mem.putInt(b, i.getFormat()); return OK;
            case 85: { android.graphics.Rect r = i.getCropRect(); mem.putInt(b, r.left); mem.putInt(b + 4, r.top); mem.putInt(b + 8, r.right); mem.putInt(b + 12, r.bottom); return OK; }
            case 86: mem.putLong(b, i.getTimestamp()); return OK;
            case 91: if (p.h == null) p.h = i.getHardwareBuffer(); if (p.h == null) return UNKNOWN; mem.putLong(b, hard(p.h)); return OK;
        }
        // the pixels themselves are not for everybody
        if (i.getFormat() == android.graphics.ImageFormat.PRIVATE) { if (op != 87) return UNSUPPORTED; mem.putInt(b, 0); return OK; }
        if (p.p == null) p.p = i.getPlanes();
        if (op == 87) { mem.putInt(b, p.p.length); return OK; }
        if (b < 0 || b >= p.p.length || c == 0) return WRONG;
        android.media.Image.Plane q = p.p[(int) b];
        switch (op) {
            case 88: mem.putInt(c, q.getPixelStride()); return OK;
            case 89: mem.putInt(c, q.getRowStride()); return OK;
            case 90: mem.putLong(c, address(q.getBuffer(), 0)); if (d != 0) mem.putInt(d, q.getBuffer().capacity()); return OK;
        }
        return UNSUPPORTED;
    }
}
