package tinydroid;

import java.io.FileDescriptor;

/** Files with nothing but sound, decoded a piece at a time: core/src/sound and core/src/fw/tunes.rs. */
final class Tune {
    private Tune() { }
    /** 0 if there is no decoder for it. The file may be closed afterwards. */
    static native long open(FileDescriptor fd, long off, long len);
    static native void close(long t);
    /** {samples a second, channels (1 or 2), length in samples or 0, bits} */
    static native long[] info(long t);
    static native String mime(long t);
    /** Up to b.length samples of all channels, taking turns; -1: that was all. */
    static native int read(long t, short[] b);
    /** Go on at a sample; answers at which one it really does. */
    static native long seek(long t, long frame);
    /** How far the file has been read. At most 64 KiB more are needed for the next piece. */
    static native long place(long t);

    // ---- the packets of the file: for Extract ----
    /** What a decoder has to know first (csd-0, csd-1); null: this kind has no packets, only samples. */
    static native byte[][] setup(long t);
    /** The next packet, or the next samples as bytes: when it is heard in microseconds, -1 at the end. Then size, and copy to an address. */
    static native long load(long t, boolean packets);
    static native int size(long t);
    static native void copy(long t, long at);

    // ---- packets that somebody else has found: for Codec ----
    /** 0 if there is no decoder for this kind */
    static native long start(String mime, int rate, int ch, byte[] csd0, byte[] csd1);
    /** Decodes what lies at an address; tells how many bytes of samples came out, 16 bits each. */
    static native int packet(long p, long at, int size);
    static native void take(long p, long at);
    static native int rate(long p);
    static native int channels(long p);
    static native void restart(long p);
    static native void stop(long p);
}
