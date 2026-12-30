package tinydroid;

import android.graphics.Bitmap;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.util.SparseArray;
import java.io.File;
import org.json.*;

/**
 * What shows web pages is the browser that is on this computer. It is not there until a page is to be seen, it runs in processes
 * of its own, and it goes when nobody has looked for a while. This speaks with it: the DevTools protocol, through a pipe.
 * Everything happens on the main thread, except for what the page asks of the app (WebBridge).
 */
final class WebEngine {
    /** To the host: there, open SCALE FOLDER, page N, send N MESSAGE, place N X Y W H SEEN, shut N, quit, own (are pages windows of their own?) */
    static native boolean tell(String cmd);
    /** Pictures of this page go into this bitmap. */
    static native void into(int page, Bitmap b);
    interface Done { void done(JSONObject r) throws JSONException; }

    /** Is it running? Are pages windows that lie over ours, instead of pictures? (Only with WebView2: host/src/win/web.rs) */
    static boolean up, own;
    private static int ids, count;
    private static final SparseArray<Done> waits = new SparseArray<>();
    static final SparseArray<WebPage> pages = new SparseArray<>();
    static final Handler main = new Handler(Looper.getMainLooper());
    private static File folder;
    static File folder() {
        if (folder != null) return folder;
        File d = new File(Pm.get().app.applicationInfo.dataDir, "app_webview");
        // older versions had other names in it
        String[] n = "mesin engine kue cookies kirim send".split(" ");
        for (int i = 0; i < n.length; i += 2) new File(d, n[i]).renameTo(new File(d, n[i + 1]));
        return folder = d;
    }

    // ---- when it runs ----
    /** Somebody has chosen: "auto" for pages that can be seen, "always" for hidden ones, too, "off" for none */
    private static int there;
    /** Can there be pages at all? */
    static boolean able() { if (Setelan.web().equals("off")) return false; if (there == 0) there = tell("there") ? 1 : 2; return there == 1; }
    /** It did not work: say so once and do without until the next app. */
    static void never() { there = 2; }
    private static final Runnable end = WebEngine::quit;
    static boolean open() {
        main.removeCallbacks(end);
        if (up) return true;
        if (!able()) return false;
        File d = new File(folder(), "engine");
        d.mkdirs();
        if (!tell("open " + Sys.display()[2] / 160f + " " + d)) { never(); return false; }
        up = true;
        own = tell("own");
        fresh = true;
        if (own) Wm.web = () -> { for (int i = 0; i < pages.size(); i++) pages.valueAt(i).place(); };
        return true;
    }
    /** The first page gives it the cookies. */
    static boolean fresh;
    static int add(WebPage p) { pages.put(++count, p); tell("page " + count); return count; }
    static void shut(WebPage p) { if (p.n == 0) return; into(p.n, null); pages.remove(p.n); if (up) tell("shut " + p.n); p.n = 0; look(); }
    /** Does anybody still look? */
    static void look() {
        if (!up) return;
        main.removeCallbacks(end);
        for (int i = 0; i < pages.size(); i++) if (pages.valueAt(i).seen) return;
        main.postDelayed(end, 10000);
    }
    static void quit() { if (!up) return; WebCookies.get().keep(); tell("quit"); gone(false); }
    /** How often it has ended before it showed a page */
    private static int early;
    /** It has ended, because we wanted it to or by itself. {again}: whoever waits for a page starts it once more */
    private static void gone(boolean again) {
        up = false;
        Wm.web = null;
        waits.clear();
        WebPage[] l = new WebPage[pages.size()];
        for (int i = 0; i < l.length; i++) l[i] = pages.valueAt(i);
        pages.clear();
        for (WebPage p : l) p.lost(again);
    }
    /** Which one it is: known since it ran the last time */
    private static String version;
    /** Until it has run for the first time */
    static final String GUESS = "138.0.7204.63";
    static String version() {
        String v = version;
        if (v == null) { v = ""; try { v = Apps.read(new File("/data/system/web")).trim(); } catch (java.io.IOException e) { } if (version == null) version = v; else v = version; }
        return v.isEmpty() ? GUESS : v;
    }

    // ---- what is said ----
    /** Everything into the log, for whoever looks for a mistake: --prop debug.web=1 */
    static final boolean LOUD = android.os.SystemProperties.getBoolean("debug.web", false);
    private static String cut(String s) { return s.length() > 700 ? s.substring(0, 700) + "…" : s; }
    /** An object: name, value, name, value.. Those that are null are left out. */
    static JSONObject o(Object... a) {
        JSONObject r = new JSONObject();
        try { for (int i = 0; i < a.length; i += 2) if (a[i + 1] != null) r.put((String) a[i], a[i + 1]); } catch (JSONException e) { throw new IllegalArgumentException(e); }
        return r;
    }
    static JSONArray l(Object... a) { JSONArray r = new JSONArray(); for (Object x : a) r.put(x); return r; }
    static void say(int page, String method, JSONObject params, Done d) {
        int id;
        if (LOUD) Log.i("web", "> " + method + " " + cut(String.valueOf(params)));
        synchronized (waits) { id = ++ids; if (d != null) waits.put(id, d); }
        tell("send " + page + " {\"id\":" + id + ",\"method\":\"" + method + "\",\"params\":" + (params == null ? "{}" : params.toString()) + "}");
    }
    /** From the runtime, on the main thread: the number of the page and a message */
    static void said(String s) throws JSONException {
        int i = s.indexOf(' ');
        if (LOUD) Log.i("web", "< " + cut(s));
        JSONObject m = new JSONObject(s.substring(i + 1));
        String k = m.optString("method", null);
        if (k == null) {
            Done d;
            synchronized (waits) { int id = m.optInt("id"); d = waits.get(id); waits.remove(id); }
            if (d != null) d.done(m.has("result") ? m.getJSONObject("result") : m);
            return;
        }
        if (k.equals("Tinydroid.gone")) {
            boolean again = fresh && ++early < 3;
            if (fresh) Log.w("tinydroid", "the engine for web pages ended before it showed one" + (again ? ": once more" : ""));
            if (fresh && !again) never();
            gone(again);
            return;
        }
        WebPage p = pages.get(Integer.parseInt(s.substring(0, i)));
        JSONObject a = m.getJSONObject("params");
        if (k.equals("Tinydroid.ready")) {
            String v = a.optString("version");
            if (!v.isEmpty() && !v.equals(version)) { version = v; Apps.write(new File("/data/system/web"), v.getBytes()); }
        }
        if (p != null) p.heard(k, a);
    }
}
