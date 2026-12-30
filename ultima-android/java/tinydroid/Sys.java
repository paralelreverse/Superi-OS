package tinydroid;

import android.view.InputChannel;
import android.view.InputEvent;

/** Doors into the runtime. */
public final class Sys {
    /** Instance of an abstract binder stub; methods nobody wrote answer with 0, null or an empty list. */
    public static native <T> T implement(Class<T> c);
    /** {rss KiB, pss KiB, java heap KiB, loaded classes} */
    public static native long[] memory();
    public static native void trim();
    /** Deliver an event to the window behind a channel, in this process, on this thread. */
    public static native boolean send(InputChannel c, InputEvent e);
    /** Tell that window that a finger has moved: it asks for the moves when it wants them (Wm.moves). False: there is nobody. */
    static native boolean moves(InputChannel c, int source);
    /** The number of the window behind a channel */
    static native long channel(InputChannel c);
    /** {width, height, dpi, pictures a second, how it is held: quarters of a turn} */
    public static native int[] display();
    /** For StorageManager.openProxyFileDescriptor: a way between an app and those who read what it makes, its end for the app, and a file. */
    static native int lane(); static native java.io.FileDescriptor laneEnd(int lane); static native java.io.FileDescriptor laneFile(int lane, int file, int mode) throws android.system.ErrnoException;
    /** Is this such a file? */
    static native boolean made(java.io.FileDescriptor f);
    /** Hold the device another way. Width and height are others from now on. */
    static native void turn(int quarters);
    /** The screen is so big from now on: a window of the desktop (ProtOS) */
    static native void resize(int w, int h, int dpi);
    /** Mode for games: smooth, and no limit for memory. */
    static native void game(boolean on);
    /** A number for something that is always the same on this device and on no other: 64 hex digits */
    static native String id(String of);
    /** Until this is said again with 0, this thread calls in the name of another user of the system: 1000 is the system itself. */
    static native void caller(int uid);
    /** What has gone over the network: bytes received, packets received, bytes sent, packets sent */
    static native long[] traffic();
    /** Does another thread of the app have something to do right now? */
    static native boolean busy();
    /** The file with the volumes has changed. */
    static native void loud();
    /** Languages with commas between them, as far as the image has their words and rules: English for others. */
    static native String spoken(String languages);
    /** How the clock in the status bar counts: up to 12, to 24, or as the language has it (0); and whether the bar begins on the right. */
    static native void hours(int n, boolean back);
    /** How many pictures a second there can be (0: up to 60), and whether the status bar shows how many there were. */
    static native void pulse(int rate, boolean meter, boolean game);
    /** What is on the screen, a number for every point; null while a picture is being made. */
    static native int[] screen();
    /** Ask the host for something: "home", "launch <package>", "title <text>", "ime 1". */
    public static native void host(String cmd);
    /** A text that people read, in the language of the device. English stands in the code and is what the others are found by, in lang/. `{0}` is the place of the first of {with}, and
     *  `{0|file|files}` stands for the word that goes with this number (core/src/lang.rs). */
    public static String tr(String en, Object... with) { return text(en, true, with); }
    /** The same in English, for the log */
    static String en(String en, Object... with) { return text(en, false, with); }
    private static String text(String en, boolean mine, Object[] with) { String[] w = new String[with.length]; for (int i = 0; i < w.length; i++) w[i] = String.valueOf(with[i]); return said(en, mine, w); }
    private static native String said(String en, boolean mine, String[] with);
    /** Milliseconds of CPU time spent in the last frames and other counters, for the overlay. */
    public static native long[] stats();
    /** Body of every thread that native code creates. */
    static native void nativeThread();
    /** Make the native libraries of an APK appear in a directory. With a name for the APK they stay where they are if they can be mapped there, and are found under that name. */
    static native void libs(String apk, String dir, String stay);
    /** The names of the libraries in these APKs, with a colon between them. */
    static native String[] libs(String apks);
    /** Who signed an APK: {{scheme}, certificate, ...}, or null. */
    static native byte[][] certs(String apk);
    /** Which app this process is for, and its APK */
    static native void setPackage(String name, String apk);
    /** May a program (a test, a shell) use the app in front? Null, or a line that says why not: core/src/robot.rs */
    static native String robot();
    /** Media.stirred is to be called a moment after something has changed in the shared storage. */
    static native void eager(boolean on);
    /** What has changed in the shared storage since the last question, a letter and the path for each: a the package that made what follows, c made
     *  by an app, s by the shell, m something else, r another name (both paths, with a tab between them), and first "*" if everything has to be looked at. Null: nothing. */
    static native String[] stirred();
    /** The files in a folder: String[] of their names, long[] with mode, size, time in ms and number of each. Null if there is none. */
    static native Object[] folder(String dir);
    /** Another name for a file or folder, from now on */
    static native void named(String name, String at);
    /** The answer to a question of adb's shell: its number, the exit code, output and complaints. */
    static native void adb(int id, int code, String out, String err);
    /** Have these APKs (a:b:c) no native libraries, or some for our processor? */
    static native boolean fits(String apks);
    static native void loader(ClassLoader l);
    /** Takes the live objects out of a parcel, so that its bytes can go to a file; null if there are open files in it. unseal puts others in their places. */
    static native Object[] seal(android.os.Parcel p);
    static native void unseal(android.os.Parcel p, Object[] live);
}
