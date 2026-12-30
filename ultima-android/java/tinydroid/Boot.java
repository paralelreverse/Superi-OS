package tinydroid;

import android.app.ActivityThread;
import android.content.res.Configuration;
import android.graphics.Rect;
import android.os.Looper;
import android.telephony.TelephonyFrameworkInitializer;
import android.util.DisplayMetrics;
import java.util.Locale;

import static tinydroid.Sys.tr;

/** Takes the place of init, zygote and system_server. */
public final class Boot {
    static ActivityThread thread;
    /** The APK that runs, and what it was asked to do. */
    static String file, intent = "";

    /** @param arg path of the APK to run and maybe an intent for it, or "" for the home screen */
    public static void main(String arg) throws Throwable {
        android.os.Environment.initForCurrentUser();
        dalvik.system.RuntimeHooks.setTimeZoneIdSupplier(() -> android.os.SystemProperties.get("persist.sys.timezone"));
        ActivityThread.initializeMainlineModules();
        // which endings belong to which types: the table is made when somebody asks
        libcore.content.type.MimeMap.setDefaultSupplier(android.content.type.DefaultMimeMapFactory::create);
        Looper.prepareMainLooper();
        Thread.setDefaultUncaughtExceptionHandler((t, e) -> {
            // as on a phone, the app ends even if nobody can say why: there may be no memory left for that, or an exception cannot be printed
            try {
                // like RuntimeInit.LoggingHandler, but with what Log.getStackTraceString leaves out (UnknownHostException)
                java.io.StringWriter all = new java.io.StringWriter();
                e.printStackTrace(new java.io.PrintWriter(all, true));
                android.util.Log.e("AndroidRuntime", "FATAL EXCEPTION: " + t.getName() + "\n" + all);
            } catch (Throwable x) { }
            try { Am.fell(e.getClass().getName()); } catch (Throwable x) { }
            if (Atm.get().returning) try {
                android.util.Log.w("tinydroid", "it fell while it was brought back, so it opens anew");
                Atm.get().crashed = true; // nothing is kept of this
                Sys.host("open " + file);
                return;
            } finally { Runtime.getRuntime().halt(10); }
            try {
                Throwable c = e;
                for (int i = 0; i < 100 && c.getCause() != null && c.getCause() != c; i++) c = c.getCause();
                Probe.crashed(c.toString());
                Sys.host("crash " + c + (c.getStackTrace().length > 0 ? " at " + c.getStackTrace()[0] : ""));
            } catch (Throwable x) { Sys.host("crash " + e.getClass().getName()); } finally { Runtime.getRuntime().halt(10); }
        });
        int sp = arg.indexOf(' ');
        if (sp > 0) { intent = arg.substring(sp + 1); arg = arg.substring(0, sp); }
        file = arg.isEmpty() ? "/system/app/home.apk" : arg;
        // an archive is unpacked while the home screen is there, then the app opens
        if (Bundles.named(file)) { Bundles.wanted = file; file = "/system/app/home.apk"; intent = ""; }
        String why = Apps.arrive(file);
        if (why != null) { Sys.host("toast 6000 " + why); file = "/system/app/home.apk"; intent = ""; }
        Setelan.start();
        String gone = open();
        if (gone != null) { Sys.host("toast 9000 " + gone); intent = ""; }
        Setelan.begin();
        Am.get();
        Wm.get().bars();
        java.lang.reflect.Constructor<ActivityThread> k = ActivityThread.class.getDeclaredConstructor();
        k.setAccessible(true);
        thread = k.newInstance();
        java.lang.reflect.Method m = ActivityThread.class.getDeclaredMethod("attach", boolean.class, long.class);
        m.setAccessible(true);
        m.invoke(thread, false, 0L);
        // what ActivityThread.main would do now: others post to the main thread through this
        java.lang.reflect.Method g = ActivityThread.class.getDeclaredMethod("getHandler");
        g.setAccessible(true);
        java.lang.reflect.Field f = ActivityThread.class.getDeclaredField("sMainThreadHandler");
        f.setAccessible(true);
        f.set(null, g.invoke(thread));
        Sync.begin();
        Looper.loop();
    }

    /** Pages and services of other packages (ours, "android") run in the process of the app. Their Application is made here, before LoadedApk.makeApplication would do it: that also takes
     * their rules for the network for those of the process. If the app has rules for some domains it ended there, and otherwise it was left without its own: which certificates it trusts, and its pins. */
    static void beside(android.content.pm.ApplicationInfo i) {
        if (i.packageName.equals(Pm.get().app.packageName)) return;
        try {
            Object k = thread.getPackageInfoNoCheck(i, Am.compat());
            java.lang.reflect.Field f = k.getClass().getDeclaredField("mApplication");
            f.setAccessible(true);
            if (f.get(k) != null) return;
            Class<?> x = Class.forName("android.app.ContextImpl");
            java.lang.reflect.Method m = x.getDeclaredMethod("createAppContext", ActivityThread.class, k.getClass()), o = x.getDeclaredMethod("setOuterContext", android.content.Context.class);
            m.setAccessible(true); o.setAccessible(true);
            android.content.Context c = (android.content.Context) m.invoke(null, thread, k);
            android.app.Application a = android.app.Instrumentation.newApplication(android.app.Application.class, c);
            o.invoke(c, a);
            // (this list also keeps `k`, which the thread itself holds only weakly)
            java.lang.reflect.Field l = ActivityThread.class.getDeclaredField("mAllApplications");
            l.setAccessible(true);
            ((java.util.ArrayList<android.app.Application>) l.get(thread)).add(a);
            f.set(k, a);
        } catch (Exception e) { android.util.Log.w("tinydroid", "a page of " + i.packageName, e); }
    }

    /** Opens the app, or the home screen if that is not possible: then it says why. */
    private static String open() throws Exception {
        String name = file.substring(file.lastIndexOf('/') + 1), why;
        if (file.startsWith("/system/")) { Pm.get().install(file); return null; }
        if (!new java.io.File(Bundles.base(file)).exists()) { android.util.Log.e("tinydroid", "is not there any more: " + file); why = tr("{0} is no longer in the storage folder. Install the app again.", name); }
        else try { Pm.get().install(file); return null; } catch (Exception e) { android.util.Log.e("tinydroid", "cannot be opened: " + file, e); why = tr("{0} can't be opened because the file is damaged. Install the app again.", name); }
        android.util.Log.e("tinydroid", "in /data/app: " + java.util.Arrays.toString(new java.io.File("/data/app").list()));
        Apps.lost(file);
        file = "/system/app/home.apk";
        Pm.get().install(file);
        return why;
    }

    private static Configuration cfg;
    private static int seq;
    /** The languages of the device. This is one process, so `Locale.getDefault` is what the app has chosen for itself from some moment on: taken from there, the device seemed to speak another
     *  language as soon as it was turned, and activities that do not deal with that were made anew, which ends a game. */
    private static android.os.LocaleList locales = android.os.LocaleList.forLanguageTags(android.os.SystemProperties.get("tinydroid.locales"));
    static Locale locale() { return locales.get(0); }
    /** The device speaks another language from now on. `tags`: languages, the best one first, with commas between them */
    static void speaks(String tags) {
        android.os.LocaleList l = android.os.LocaleList.forLanguageTags(Sys.spoken(tags));
        if (l.equals(locales)) return;
        locales = l;
        android.os.SystemProperties.set("persist.sys.locale", l.get(0).toLanguageTag());
        android.os.SystemProperties.set("tinydroid.locales", l.toLanguageTags());
        Settings.get().put("system", "system_locales", l.toLanguageTags());
        Sys.host("language " + l.toLanguageTags());
        Atm.get().follow(true);
        clock();
        Am.get().news(new android.content.Intent(android.content.Intent.ACTION_LOCALE_CHANGED));
    }
    /** And stands in another time zone. */
    static void stands(String zone) {
        if (zone.equals(android.os.SystemProperties.get("persist.sys.timezone"))) return;
        android.os.SystemProperties.set("persist.sys.timezone", zone);
        try { if (Am.get().app != null) Am.get().app.updateTimeZone(); } catch (android.os.RemoteException e) { }
        clock();
        Am.get().news(new android.content.Intent(android.content.Intent.ACTION_TIMEZONE_CHANGED).putExtra("time-zone", zone).putExtra("android.intent.extra.TIMEZONE", zone));
    }
    /** "12", "24" or null. As long as nobody has changed a setting the table of them can wait until the app asks for one. */
    static String hours() {
        if (new java.io.File("/data/system/settings").exists()) return Settings.get().get("system", "time_12_24");
        String h = android.os.SystemProperties.get("tinydroid.hours");
        return h.isEmpty() ? null : h;
    }
    /** Hours up to 12 or up to 24: what was chosen, or else what the language has. Returns 0 and 1 for that and 2 for nothing chosen, as Android does. */
    static int clock() { String s = hours(); int n = "24".equals(s) ? 24 : "12".equals(s) ? 12 : 0; Sys.hours(n, config().getLayoutDirection() == android.view.View.LAYOUT_DIRECTION_RTL); return n == 24 ? 1 : n == 12 ? 0 : 2; }
    static void counts() {
        int n = clock();
        try { if (Am.get().app != null) Am.get().app.updateTimePrefs(n); } catch (android.os.RemoteException e) { }
        Am.get().news(new android.content.Intent(android.content.Intent.ACTION_TIME_CHANGED).putExtra("android.intent.extra.TIME_PREF_24_HOUR_FORMAT", n));
    }
    /** The device is held another way: the next one who asks gets a new one. */
    static void turned() { cfg = null; }
    static Configuration config() {
        if (cfg != null) return cfg;
        int[] d = Sys.display();
        Configuration c = new Configuration();
        c.setToDefaults();
        c.fontScale = 1f;
        c.densityDpi = d[2];
        c.screenWidthDp = c.compatScreenWidthDp = d[0] * 160 / d[2];
        c.screenHeightDp = c.compatScreenHeightDp = (d[1] - Wm.barHeight()) * 160 / d[2];
        c.smallestScreenWidthDp = c.compatSmallestScreenWidthDp = Math.min(d[0], d[1]) * 160 / d[2];
        c.orientation = d[0] <= d[1] ? Configuration.ORIENTATION_PORTRAIT : Configuration.ORIENTATION_LANDSCAPE;
        c.screenLayout = Configuration.reduceScreenLayout(Configuration.resetScreenLayout(0), Math.max(d[0], d[1]) * 160 / d[2], Math.min(d[0], d[1]) * 160 / d[2]);
        c.screenLayout = c.screenLayout & ~(Configuration.SCREENLAYOUT_LAYOUTDIR_MASK | Configuration.SCREENLAYOUT_ROUND_MASK) | Configuration.SCREENLAYOUT_LAYOUTDIR_LTR | Configuration.SCREENLAYOUT_ROUND_NO;
        c.colorMode = Configuration.COLOR_MODE_HDR_NO | Configuration.COLOR_MODE_WIDE_COLOR_GAMUT_NO;
        c.touchscreen = Configuration.TOUCHSCREEN_FINGER;
        c.keyboard = Configuration.KEYBOARD_NOKEYS;
        c.keyboardHidden = Configuration.KEYBOARDHIDDEN_NO;
        c.hardKeyboardHidden = Configuration.HARDKEYBOARDHIDDEN_YES;
        c.navigation = Configuration.NAVIGATION_NONAV;
        c.uiMode = Configuration.UI_MODE_TYPE_NORMAL | Configuration.UI_MODE_NIGHT_NO;
        c.setLocales(locales);
        c.windowConfiguration.setBounds(new Rect(0, 0, d[0], d[1]));
        c.windowConfiguration.setAppBounds(new Rect(0, 0, d[0], d[1]));
        c.windowConfiguration.setWindowingMode(1);
        c.windowConfiguration.setActivityType(1);
        c.windowConfiguration.setRotation(d[4]);
        c.seq = ++seq;
        return cfg = c;
    }
}
