package tinydroid;

import android.view.Choreographer;
import java.io.*;
import java.util.TreeMap;

import static tinydroid.Sys.tr;

/** What somebody has chosen for this device: a line name=value for each. */
public final class Setelan {
    private static final File FILE = new File("/data/system/prefs");
    private static TreeMap<String, String> all;
    private static TreeMap<String, String> all() {
        if (all != null) return all;
        all = new TreeMap<>();
        try (BufferedReader r = new BufferedReader(new FileReader(FILE), 256)) {
            for (String l; (l = r.readLine()) != null; ) { int i = l.indexOf('='); if (i > 0) all.put(l.substring(0, i), l.substring(i + 1)); }
        } catch (IOException e) { }
        return all;
    }
    private static synchronized String get(String k, String d) { String v = all().get(k); return v == null ? d : v; }
    /** null: as if it had never been chosen */
    private static synchronized void put(String k, String v) {
        if (java.util.Objects.equals(v, v == null ? all().remove(k) : all().put(k, v))) return;
        File n = new File(FILE.getPath() + ".new");
        try (FileWriter w = new FileWriter(n)) { for (java.util.Map.Entry<String, String> e : all.entrySet()) w.write(e.getKey() + "=" + e.getValue() + "\n"); } catch (IOException e) { android.util.Log.w("tinydroid", "settings", e); return; }
        n.renameTo(FILE);
    }

    /** The rates to choose from; 0 is for as many as there is something new, up to 60. */
    public static final int[] FPS = { 0, 30, 60, 90, 120 };
    public static int fps() {
        // the command line wins, for this run
        String s = android.os.SystemProperties.get("tinydroid.fps", "");
        try { return Integer.parseInt(s.isEmpty() ? get("fps", "0") : s); } catch (NumberFormatException e) { return 0; }
    }
    public static void fps(int n) { android.os.SystemProperties.set("tinydroid.fps", ""); put("fps", "" + n); apply(); decide(); }
    /** From the host: its menu, its console */
    static void fps(String n) { fps(Integer.parseInt(n)); }
    /** Does the status bar say how many pictures there were? */
    public static boolean meter() { return get("meter", "0").equals("1"); }
    public static void meter(boolean on) { put("meter", on ? "1" : "0"); apply(); }

    /** Does everything go to the disk at once, as on a phone? If not, caches stay in memory. The host reads it when the next app starts. */
    public static boolean safe() { return get("safe", "0").equals("1"); }
    public static void safe(boolean on) { put("safe", on ? "1" : "0"); }
    /** May native code that computes use several processors at the same time? The host reads it when the next app starts. */
    public static boolean many() { return !get("cores", "").equals("1"); }
    public static void many(boolean on) { put("cores", on ? null : "1"); }
    /** From the console: "auto", or "1" for one processor only */
    static void many(String v) { many(!v.equals("1")); }
    /** Bytes that were written since the program was started: to the disk, and to files that are only in memory */
    public static long[] written() {
        long[] r = new long[2];
        try (BufferedReader i = new BufferedReader(new FileReader("/proc/self/io"), 256)) {
            for (String l; (l = i.readLine()) != null; ) { if (l.startsWith("write_bytes: ")) r[0] = Long.parseLong(l.substring(13)); if (l.startsWith("ram_bytes: ")) r[1] = Long.parseLong(l.substring(11)); }
        } catch (IOException | NumberFormatException e) { }
        return r;
    }

    /** From the host: the other one of on and off */
    static void meter(String s) { meter(!meter()); }

    // ---- for each app: how the device is held, whether its window has the whole monitor ----
    private static String own(String k) { return k + "." + Pm.get().app.packageName; }
    /** May this app go on in the background? (PowerManager.isIgnoringBatteryOptimizations) */
    static boolean stays(String pkg) { return get("background." + pkg, "0").equals("1"); }
    static void stays(boolean on) { put(own("background"), on ? "1" : null); }
    static void held(int r) { put(own("rotate"), r == 0 ? null : "" + r); }
    /** From the window. The first time it says how one gets out again. */
    static void full(String v) {
        boolean on = !v.equals("0");
        put(own("full"), on ? "1" : null);
        if (v.equals("1 gpu")) card("1");
        if (on && !get("told-full", "0").equals("1")) { put("told-full", "1"); Sys.host("toast 6000 " + tr("Full screen. F11 brings the window back, Esc is still the back button. The other buttons appear when the mouse touches the bottom edge.")); }
    }

    /**
     * The graphics card draws this game, "1" while the device stands, "2" while it lies: from its next start on it has as many pixels as one will see of it (host/src/main.rs).
     * "coarse": they are too few for the window that it has now.
     */
    static void card(String v) {
        String n = v.substring(0, 1);
        if (n.compareTo(get(own("sharp"), "0")) > 0) put(own("sharp"), n);
        if (v.endsWith("coarse")) once("told-sharper", tr("The next time you open this game, its picture will be sharper."));
    }
    /** The card does not keep up with a picture that is so many pixels wide, held upright ("900"), maybe only because the computer lives on its battery ("900 battery"): fewer from the next start on. */
    static void heavy(String v) {
        int i = v.indexOf(' ');
        put(own(i < 0 ? "heavy" : "heavy-battery"), i < 0 ? v : v.substring(0, i));
        once("told-lighter", tr("The graphics card can't keep up. The next time you open this game, its picture will be a little less sharp, so that it runs smoothly."));
    }

    // ---- mode for games: no limit for memory, smooth pictures ----
    public static final String[] GAME = { "auto", "on", "off" };
    /** What was chosen: always, never, or for whatever is a game */
    public static String game() { String s = android.os.SystemProperties.get("tinydroid.game", ""); return s.isEmpty() ? get("game", "auto") : s; }
    /** From the settings, the host, its console */
    public static void game(String v) { android.os.SystemProperties.set("tinydroid.game", ""); put("game", v.equals("auto") ? null : v); decide(); }
    // ---- who draws OpenGL ----
    /** As it fits (the graphics card for games), always the graphics card, always the processor. The next app that starts goes by it. */
    public static final String[] GL = { "auto", "gpu", "cpu" };
    public static String gl() { return get("gl", "auto"); }
    public static void gl(String v) { put("gl", v.equals("auto") ? null : v); }
    /** Do pictures that the graphics card has drawn go into the window by themselves? */
    public static boolean straight() { return !get("straight", "1").equals("0"); }
    public static void straight(boolean on) { put("straight", on ? null : "0"); }

    // ---- where the device is (Tempat) ----
    /** Languages, the best one first, with commas between them; "": those of the computer */
    public static String languages() { return get("languages", ""); }
    public static void languages(String v) { put("languages", v.isEmpty() ? null : v); Boot.speaks(v.isEmpty() ? android.os.SystemProperties.get("tinydroid.languages") : v); }
    /** "": that of the computer */
    public static String zone() { return get("zone", ""); }
    public static void zone(String v) { put("zone", v.isEmpty() ? null : v); Settings.get().put("global", "auto_time_zone", v.isEmpty() ? "1" : "0"); Boot.stands(v.isEmpty() ? android.os.SystemProperties.get("tinydroid.zone") : v); }
    /** An app that starts hears what has changed since it was here, as it would have on a phone. */
    static void moved() {
        String now = android.os.SystemProperties.get("persist.sys.locale") + " " + android.os.SystemProperties.get("persist.sys.timezone"), first = get("place", "");
        if (first.isEmpty()) { put("place", now); return; }
        String was = get(own("place"), first);
        if (was.equals(now)) return;
        put(own("place"), now);
        String[] a = was.split(" "), b = now.split(" ");
        if (!a[0].equals(b[0])) Am.get().news(new android.content.Intent(android.content.Intent.ACTION_LOCALE_CHANGED));
        if (!a[a.length - 1].equals(b[b.length - 1])) Am.get().news(new android.content.Intent(android.content.Intent.ACTION_TIMEZONE_CHANGED).putExtra("time-zone", b[1]).putExtra("android.intent.extra.TIMEZONE", b[1]));
    }

    /** Says something once for each app. */
    static void once(String k, String say) { if (get(own(k), "0").equals("1")) return; put(own(k), "1"); Sys.host("toast 6000 " + say); }

    /** When web pages may start the browser of this computer: "auto" once one can be seen, "always" for hidden ones, too, "off" never */
    public static final String[] WEB = { "auto", "always", "off" };
    public static String web() { return get("web", "auto"); }
    public static void web(String v) { put("web", v.equals("auto") ? null : v); }

    /** Is it on? Only then there is no limit for memory. (A higher rate is no reason: feeds that move at 120 pictures a second need no more than at 60.) */
    public static boolean playing;
    private static boolean looks;
    /** The app has drawn with OpenGL all over the screen for a while: is there anything else? */
    static void look(String s) { if (!looks && Pm.get().app.applicationInfo.category == android.content.pm.ApplicationInfo.CATEGORY_UNDEFINED && !Pm.get().toolkit() && Look.alone()) { looks = true; decide(); } }
    private static void decide() {
        String g = game();
        Sys.host("chosen " + g);
        boolean on = !Pm.get().home() && (g.equals("on") || !g.equals("off") && (looks || Pm.get().game()));
        if (on == playing) return;
        playing = on;
        Sys.game(on);
        apply();
        Wm.get().game();
        Sys.host("game " + (on ? 1 : 0));
    }

    /** The app is known: what was chosen for it, and what it needs. */
    static void begin() {
        String s = android.os.SystemProperties.get("tinydroid.rotate", "");
        try { Wm.user = Integer.parseInt(s.isEmpty() ? get(own("rotate"), "0") : s) & 3; } catch (NumberFormatException e) { }
        if (get(own("full"), "0").equals("1")) Sys.host("penuh 1");
        unity = !Pm.get().home() && Pm.get().unity();
        decide();
    }
    private static boolean unity;
    /** How fast the screen is, for the ears of the app. Unity starts a picture after so many beats: the rate of the screen by the one that the game
     *  wants, and nearly all want 60. At 120 that makes every second beat. Such a game hears 60 and gets 120 beats: then it draws 120 pictures, and
     *  because it looks at the clock for everything that moves, nothing gets faster. */
    static int hz() { int n = Sys.display()[3]; return n > 60 && unity ? 60 : n; }
    /** A game gets an even beat, unless somebody has chosen another one. */
    static void start() { int n = fps() == 0 && playing ? 60 : fps(); Sys.pulse(n, meter(), playing); Sys.host("fps " + n); }
    private static void apply() {
        start();
        // it keeps the time between two pictures of the moment it was made
        try {
            java.lang.reflect.Field f = Choreographer.class.getDeclaredField("mFrameIntervalNanos");
            f.setAccessible(true);
            Choreographer c = Choreographer.getMainThreadInstance();
            if (c != null) f.setLong(c, 1000000000L / Sys.display()[3]);
        } catch (ReflectiveOperationException e) { android.util.Log.w("tinydroid", "settings", e); }
    }
}
