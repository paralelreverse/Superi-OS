package tinydroid;

import android.net.Uri;
import android.webkit.*;
import java.io.File;
import java.io.IOException;
import java.util.*;
import org.json.*;

/**
 * The cookies of an app. They are kept here, in a small file, so that nobody needs the engine for them: it gets them when it starts,
 * and after every page we take what it has then.
 */
public abstract class WebCookies extends CookieManager {
    private static WebCookies me;
    static WebCookies get() { if (me == null) { WebCookies c = Sys.implement(WebCookies.class); if (me == null) me = c; } return me; }
    static final class Cookie {
        String name, value, domain, path, same = ""; /* seconds since 1970, 0: as long as the app wants */ long until; boolean secure, http; int order;
        String key() { return domain + "\t" + path + "\t" + name; }
        boolean over() { return until != 0 && until <= System.currentTimeMillis() / 1000; }
        /** Domains that begin with a dot count for everything below them. */
        boolean fits(String host, String p, boolean safe) {
            boolean d = domain.startsWith(".") ? host.equals(domain.substring(1)) || host.endsWith(domain) : host.equals(domain);
            return d && (!secure || safe) && (p.equals(path) || p.startsWith(path) && (path.endsWith("/") || p.charAt(path.length()) == '/'));
        }
        JSONObject json() { return WebEngine.o("name", name, "value", value, "domain", domain, "path", path, "secure", secure, "httpOnly", http, "expires", until == 0 ? null : until, "sameSite", same.isEmpty() ? null : same); }
    }
    private LinkedHashMap<String, Cookie> all;
    private int orders, changes;
    private boolean accept = true;
    private static File file() { return new File(WebEngine.folder(), "cookies"); }
    /** Several threads of an app ask here, and to read or write the file takes a while: all of it is behind the lock of this object, and nobody of the app is called there. */
    private synchronized LinkedHashMap<String, Cookie> all() {
        if (all != null) return all;
        LinkedHashMap<String, Cookie> n = new LinkedHashMap<>();
        if (file().exists()) try {
            for (String l : Apps.read(file()).split("\n")) {
                String[] f = l.split("\t", -1);
                if (f.length < 8) continue;
                Cookie c = new Cookie();
                c.domain = f[0]; c.path = f[1]; c.name = f[2]; c.value = f[3]; c.until = Long.parseLong(f[4]); c.secure = f[5].equals("1"); c.http = f[6].equals("1"); c.same = f[7]; c.order = ++orders;
                if (!c.over()) n.put(c.key(), c);
            }
        } catch (IOException | NumberFormatException e) { android.util.Log.w("tinydroid", "cookies", e); }
        return all = n;
    }
    private final Runnable save = this::save;
    private synchronized void save() {
        StringBuilder b = new StringBuilder();
        for (Cookie c : all().values()) if (!c.over()) b.append(c.key()).append('\t').append(c.value).append('\t').append(c.until).append('\t').append(c.secure ? 1 : 0).append('\t').append(c.http ? 1 : 0).append('\t').append(c.same).append('\n');
        WebEngine.folder().mkdirs();
        if (b.length() == 0) file().delete(); else Apps.write(file(), b.toString().getBytes());
    }
    /** Something is different: write it down, but not for each cookie. */
    private void changed() { changes++; WebEngine.main.removeCallbacks(save); WebEngine.main.postDelayed(save, 400); }
    /** Now, if there is anything to write. */
    synchronized void keep() { if (WebEngine.main.hasCallbacks(save)) { WebEngine.main.removeCallbacks(save); save.run(); } }

    // ---- with the engine: WebView2 knows the calls of a page, those of the browser perhaps not ----
    private static String clearing() { return WebEngine.own ? "Network.clearBrowserCookies" : "Storage.clearCookies"; }
    private static String setting() { return WebEngine.own ? "Network.setCookies" : "Storage.setCookies"; }
    /** All of them for an engine that has just started */
    synchronized void give(int page) {
        JSONArray l = new JSONArray();
        for (Cookie c : all().values()) if (!c.over()) l.put(c.json());
        WebEngine.say(page, clearing(), null, null);
        if (l.length() > 0) WebEngine.say(page, setting(), WebEngine.o("cookies", l), null);
    }
    /** What it has now. Whoever wants to know goes on afterwards. */
    void take(int page, Runnable then) {
        int then0 = changes;
        WebEngine.say(page, WebEngine.own ? "Network.getAllCookies" : "Storage.getCookies", null, r -> {
            // somebody has set one meanwhile: that is not in there
            boolean late;
            synchronized (this) { late = then0 != changes; if (!late) took(r.optJSONArray("cookies")); }
            if (late) take(page, then); else then.run();
        });
    }
    private void took(JSONArray l) throws JSONException {
            if (l != null) {
                LinkedHashMap<String, Cookie> n = new LinkedHashMap<>();
                boolean other = false;
                for (int i = 0; i < l.length(); i++) {
                    JSONObject j = l.getJSONObject(i);
                    Cookie c = new Cookie();
                    c.name = j.optString("name"); c.value = j.optString("value"); c.domain = j.optString("domain"); c.path = j.optString("path", "/"); c.secure = j.optBoolean("secure"); c.http = j.optBoolean("httpOnly"); c.same = j.optString("sameSite");
                    double e = j.optDouble("expires", -1);
                    c.until = j.optBoolean("session") || e <= 0 ? 0 : (long) e;
                    if (c.name.indexOf('\t') >= 0 || c.value.indexOf('\t') >= 0) continue;
                    Cookie o = all().get(c.key());
                    c.order = o == null ? ++orders : o.order;
                    other |= o == null || !o.value.equals(c.value) || o.until != c.until;
                    n.put(c.key(), c);
                }
                if (other || n.size() != all().size()) { all = n; changed(); }
            }
    }
    private static int page() { return WebEngine.up && WebEngine.pages.size() > 0 && !WebEngine.fresh ? WebEngine.pages.keyAt(0) : 0; }

    // ---- as apps know it ----
    private static Uri uri(String u) { if (u == null) return null; if (!u.contains("://")) u = "https://" + u; return Uri.parse(u); }
    public String getCookie(String url) {
        Uri u = uri(url);
        if (u == null || u.getHost() == null) return null;
        String h = u.getHost().toLowerCase(Locale.ROOT), p = u.getEncodedPath() == null || u.getEncodedPath().isEmpty() ? "/" : u.getEncodedPath();
        ArrayList<Cookie> l = new ArrayList<>();
        synchronized (this) { for (Cookie c : all().values()) if (!c.over() && c.fits(h, p, "https".equals(u.getScheme()) || h.equals("localhost") || h.equals("127.0.0.1"))) l.add(c); }
        if (l.isEmpty()) return null;
        l.sort((a, b) -> a.path.length() != b.path.length() ? b.path.length() - a.path.length() : a.order - b.order);
        StringBuilder b = new StringBuilder();
        for (Cookie c : l) { if (b.length() > 0) b.append("; "); if (!c.name.isEmpty()) b.append(c.name).append('='); b.append(c.value); }
        return b.toString();
    }
    public String getCookie(String url, boolean incognito) { return getCookie(url); }
    public void setCookie(String url, String v, ValueCallback<Boolean> r) {
        boolean ok = set(uri(url), v);
        if (r != null) WebEngine.main.post(() -> r.onReceiveValue(ok));
    }
    public void setCookie(String url, String v) { set(uri(url), v); }
    private synchronized boolean set(Uri u, String v) {
        if (u == null || u.getHost() == null || v == null) return false;
        String[] f = v.split(";");
        int e = f[0].indexOf('=');
        Cookie c = new Cookie();
        c.name = e < 0 ? "" : f[0].substring(0, e).trim(); c.value = f[0].substring(e + 1).trim();
        c.domain = u.getHost().toLowerCase(Locale.ROOT);
        String p = u.getEncodedPath();
        int s = p == null ? -1 : p.lastIndexOf('/');
        c.path = s <= 0 ? "/" : p.substring(0, s);
        boolean age = false;
        for (int i = 1; i < f.length; i++) {
            int k = f[i].indexOf('=');
            String n = (k < 0 ? f[i] : f[i].substring(0, k)).trim().toLowerCase(Locale.ROOT), a = k < 0 ? "" : f[i].substring(k + 1).trim();
            switch (n) {
                case "domain": if (!a.isEmpty()) { a = a.toLowerCase(Locale.ROOT); c.domain = a.startsWith(".") ? a : "." + a; } break;
                case "path": if (a.startsWith("/")) c.path = a; break;
                case "secure": c.secure = true; break;
                case "httponly": c.http = true; break;
                case "samesite": c.same = a.isEmpty() ? "" : a.substring(0, 1).toUpperCase(Locale.ROOT) + a.substring(1).toLowerCase(Locale.ROOT); if (!c.same.equals("Strict") && !c.same.equals("Lax") && !c.same.equals("None")) c.same = ""; break;
                case "max-age": try { long q = Long.parseLong(a); c.until = q <= 0 ? 1 : System.currentTimeMillis() / 1000 + q; age = true; } catch (NumberFormatException x) { } break;
                case "expires": if (!age) { long q = when(a); if (q != 0) c.until = Math.max(1, q / 1000); } break;
            }
        }
        // one for another place than its own
        if (c.domain.startsWith(".") && !u.getHost().equalsIgnoreCase(c.domain.substring(1)) && !u.getHost().toLowerCase(Locale.ROOT).endsWith(c.domain)) return false;
        if (c.value.indexOf('\t') >= 0 || c.value.indexOf('\n') >= 0) return false;
        int g = page();
        Cookie old = all().get(c.key());
        if (c.over()) { all().remove(c.key()); if (g != 0) WebEngine.say(g, "Network.deleteCookies", WebEngine.o("name", c.name, "domain", c.domain, "path", c.path), null); }
        else { c.order = old == null ? ++orders : old.order; all().put(c.key(), c); if (g != 0) WebEngine.say(g, setting(), WebEngine.o("cookies", WebEngine.l(c.json())), null); }
        changed();
        return true;
    }
    private static long when(String s) {
        for (String f : new String[] { "EEE, dd MMM yyyy HH:mm:ss zzz", "EEE, dd-MMM-yyyy HH:mm:ss zzz", "EEE, dd-MMM-yy HH:mm:ss zzz", "EEEE, dd-MMM-yy HH:mm:ss zzz", "EEE MMM dd HH:mm:ss yyyy" }) try { java.text.SimpleDateFormat d = new java.text.SimpleDateFormat(f, Locale.US); d.setTimeZone(TimeZone.getTimeZone("GMT")); return d.parse(s).getTime(); } catch (java.text.ParseException e) { }
        return 0;
    }
    private synchronized boolean remove(boolean session) {
        boolean any = false;
        int g = page();
        for (Iterator<Cookie> i = all().values().iterator(); i.hasNext(); ) { Cookie c = i.next(); if (session && c.until != 0) continue; any = true; i.remove(); if (g != 0 && session) WebEngine.say(g, "Network.deleteCookies", WebEngine.o("name", c.name, "domain", c.domain, "path", c.path), null); }
        if (g != 0 && !session) WebEngine.say(g, clearing(), null, null);
        if (any) changed();
        return any;
    }
    private void answer(ValueCallback<Boolean> r, boolean b) { if (r != null) WebEngine.main.post(() -> r.onReceiveValue(b)); }
    /** Whoever waits for it hears it when they are gone in the engine, too. */
    private void removed(ValueCallback<Boolean> r, boolean any) { int g = page(); if (g == 0 || r == null) answer(r, any); else WebEngine.say(g, WebEngine.own ? "Network.getAllCookies" : "Storage.getCookies", null, x -> r.onReceiveValue(any)); }
    public void removeAllCookies(ValueCallback<Boolean> r) { removed(r, remove(false)); }
    public void removeSessionCookies(ValueCallback<Boolean> r) { removed(r, remove(true)); }
    public void removeAllCookie() { remove(false); }
    public void removeSessionCookie() { remove(true); }
    public synchronized void removeExpiredCookie() { all().values().removeIf(Cookie::over); }
    public boolean hasCookies() { return !all().isEmpty(); }
    public boolean hasCookies(boolean incognito) { return hasCookies(); }
    public void flush() { keep(); }
    public void setAcceptCookie(boolean a) { accept = a; }
    public boolean acceptCookie() { return accept; }
    public boolean acceptThirdPartyCookies(WebView w) { return true; }
}
