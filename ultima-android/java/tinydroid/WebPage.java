package tinydroid;

import android.content.Context;
import android.content.Intent;
import android.graphics.*;
import android.net.Uri;
import android.os.*;
import android.util.Base64;
import android.util.Log;
import android.view.*;
import android.view.inputmethod.*;
import android.webkit.*;
import java.io.*;
import java.util.*;
import org.json.*;
import static tinydroid.WebEngine.l;
import static tinydroid.Sys.tr;
import static tinydroid.WebEngine.o;

/** One WebView. Until its page is to be seen it only remembers what it should load. */
public abstract class WebPage implements WebViewProvider, WebViewProvider.ViewDelegate, WebViewProvider.ScrollDelegate {
    WebView v; WebView.PrivateAccess p; Web.Set s; private WebViewClient c; private WebChromeClient cc; private DownloadListener down;
    /** Its number with the engine (0: it has no page there), whether it can be spoken to, and whether somebody looks at it */
    int n; private boolean ready; boolean seen;
    private boolean dead, broken;
    private String url, first, title = "", frame;
    private int progress = 100;
    /** Something to load */
    private static final class Load { String url, base, data, type, keep; Map<String, String> head; byte[] post; }
    private Load want;
    /** Pages that were given as text: they are there again when somebody goes back. */
    private final HashMap<String, Load> given = new HashMap<>();
    private final ArrayList<Runnable> late = new ArrayList<>();
    private final WebBridge bridge = new WebBridge(this);
    /** What androidx.webkit wants on top, and the channels between the app and the page: only if an app asks for them */
    private WebGlue glue; final android.util.SparseArray<WebPort> ports = new android.util.SparseArray<>(0); private int channels;
    WebGlue glue() { if (glue == null) glue = new WebGlue(this); return glue; }
    boolean speaks() { return ready; }

    // ---- when there is a page ----
    private boolean big() { ViewGroup.LayoutParams a = v.getLayoutParams(); float d = density(); return v.getWidth() >= 16 * d && (v.getHeight() >= 16 * d || free || a != null && a.height == -2); }
    private boolean window(boolean leaving) { return !leaving && !dead && v.isAttachedToWindow() && v.getWindowVisibility() == View.VISIBLE; }
    /** Somebody shows it only when it has loaded: it may take that long. */
    private final Runnable hidden = () -> { if (!seen && want != null && (window(false) || alone())) see(true); };
    /** Something is to be printed */
    private boolean printing;
    /** It belongs to no window, and the app wants to hear when its own text is there: that is how one makes a page to print, or a picture of it */
    private boolean alone() { return !dead && v.getParent() == null && !v.isAttachedToWindow() && (printing || want != null && c != null && (want.data != null || want.url.startsWith("file:"))); }
    private void look(boolean leaving) {
        boolean w = window(leaving);
        boolean x = w && v.isShown() && big() || !dead && Setelan.web().equals("always") && (want != null || n != 0);
        WebEngine.main.removeCallbacks(hidden);
        if (!x && alone()) { if (!seen && want != null) WebEngine.main.postDelayed(hidden, 300); return; }
        // one that is there but tiny only counts visits
        if (!x && w && !v.isShown() && (want != null || n != 0)) { if (seen) return; if (want != null) WebEngine.main.postDelayed(hidden, 700); return; }
        see(x);
    }
    private void see(boolean x) {
        if (x && n == 0 && (want != null || url != null) && !broken) begin();
        if (x == seen) return;
        seen = x;
        if (ready) { cast(); say("Page.setWebLifecycleState", o("state", "active"), null); }
        WebEngine.look();
    }
    /** The engine is wanted: it has to have a page for this. */
    private void begin() {
        if (!WebEngine.open()) { none(); return; }
        if (want == null) want = again();
        seen = true;
        n = WebEngine.add(this);
        WebEngine.look();
    }
    private Load again() { Load w = given.get(url); if (w == null && url != null) { w = new Load(); w.url = url; } return w; }
    /** The engine has gone. If somebody still looks, there is a button to press, or the page begins in the next one ({again}). */
    void lost(boolean again) {
        boolean was = seen;
        n = 0; ready = false; seen = false; put = null; covered = asking = false; frame = null; field = null; holding = null; waits = false; line.clear();
        if (want == null) want = again();
        if (was && again) begin(); else if (was) { broken = true; none(); }
        v.invalidate();
    }
    /** There is no engine: the page says so, and callbacks report one that could not be loaded. */
    private void none() {
        broken = true;
        Load w = want;
        want = null;
        v.invalidate();
        ArrayList<Runnable> l = new ArrayList<>(late);
        late.clear();
        for (Runnable r : l) r.run();
        if (w == null || c == null) return;
        String u = w.url;
        WebEngine.main.post(() -> {
            if (c == null) return;
            c.onPageStarted(v, u, null);
            if (w.data == null && !u.startsWith("about:")) error(u, "net::ERR_INTERNET_DISCONNECTED", true);
            if (c != null) c.onPageFinished(v, u);
        });
    }
    private float density() { return v.getResources().getDisplayMetrics().density; }

    // ---- with the engine ----
    void say(String method, JSONObject a, WebEngine.Done d) { if (n != 0) WebEngine.say(n, method, a, d); }
    /** What is said to the page itself: while one gives way to the next the engine refuses it, so again a little later, as long as somebody wants it. */
    private void firm(String method, JSONObject a, java.util.function.BooleanSupplier wanted) {
        int m = n;
        say(method, a, r -> { if (r.optString("error").contains("active page")) WebEngine.main.postDelayed(() -> { if (m == n && wanted.getAsBoolean()) firm(method, a, wanted); }, 20); });
    }
    /** What happens in the page, told by a script that lives beside it and not in it: which field has the focus, title, height, how far it is scrolled */
    private static final String WATCH = "(()=>{const say=globalThis.tinydroid_say;if(!say)return;let f='',t=null,h=0,y='0 0';"
        + "const field=()=>{let e=document.activeElement;while(e&&e.shadowRoot&&e.shadowRoot.activeElement)e=e.shadowRoot.activeElement;let r='';"
        + "if(e&&!e.readOnly&&!e.disabled){if(e.isContentEditable||e.tagName=='TEXTAREA')r='multi';else if(e.tagName=='INPUT'&&!/^(button|checkbox|radio|submit|reset|file|image|range|color|hidden)$/.test(e.type))r=(e.inputMode||e.type)+' '+(e.enterKeyHint||'')}"
        + "if(r!=f){f=r;say('f'+r)}};addEventListener('focusin',field,true);addEventListener('focusout',()=>setTimeout(field),true);"
        // the browser would ask in a dialog of its own, which nobody sees, whether to open a program for the address of an app: it never hears of it
        + "if(globalThis.navigation)navigation.addEventListener('navigate',e=>{const u=e.destination.url;if(e.cancelable&&!/^(https?|file|data|about|blob|javascript|filesystem|chrome-error|chrome|edge):/i.test(u)){e.preventDefault();say('x'+(e.userInitiated?1:0)+(window===top?1:0)+u)}});"
        // without a doctype the body is as high as the window at least: what counts is what lies in it
        + "const inner=(e,b)=>{const r=document.createRange(),c=getComputedStyle(b);r.selectNodeContents(b);return Math.max(0,r.getBoundingClientRect().bottom-e.getBoundingClientRect().top)+(parseFloat(c.paddingBottom)||0)+(parseFloat(c.marginBottom)||0)};"
        + "if(window!==top)return;const title=()=>{const n=document.title;if(n!==t){t=n;say('t'+n)}},size=()=>{const e=document.documentElement,b=document.body,n=e?Math.ceil(document.compatMode=='BackCompat'&&b?inner(e,b):Math.max(b?b.scrollHeight:0,e.getBoundingClientRect().height)):0;if(n!=h){h=n;say('h'+n+' '+(e?e.scrollHeight:0))}};"
        + "let due=0;addEventListener('scroll',()=>{if(!due){due=1;requestAnimationFrame(()=>{due=0;const n=Math.round(scrollX)+' '+Math.round(scrollY);if(n!=y){y=n;say('s'+n)}})}},{capture:true,passive:true});"
        + "addEventListener('DOMContentLoaded',()=>{title();size();new MutationObserver(title).observe(document.head||document.documentElement,{childList:true,subtree:true,characterData:true});new ResizeObserver(size).observe(document.documentElement)});"
        + "addEventListener('load',()=>{title();size()})})()";
    /** The page is there. All of this goes out at once, nobody waits for the answers. */
    private void setup() {
        ready = true;
        boolean all = overrides(c, WebViewClient.class, "shouldInterceptRequest");
        if (WebEngine.fresh) { WebEngine.fresh = false; WebCookies.get().give(n); }
        say("Page.enable", null, null);
        if (WebEngine.LOUD) for (String s : new String[] { "Network", "Log" }) say(s + ".enable", null, null);
        // without this the engine forgets with the next page what a page may call (addBinding), and nobody hears of its title, its height and its fields
        say("Runtime.enable", null, null);
        size();
        fonts();
        paper();
        say("Emulation.setTouchEmulationEnabled", o("enabled", true, "maxTouchPoints", 5), null);
        if (WebEngine.own) say("Emulation.setEmitTouchEventsForMouse", o("enabled", true, "configuration", "mobile"), null);
        agent();
        if (!s.js) say("Emulation.setScriptExecutionDisabled", o("value", true), null);
        say("Runtime.addBinding", o("name", "tinydroid_say", "executionContextName", "tinydroid"), null);
        say("Page.addScriptToEvaluateOnNewDocument", o("source", WATCH, "worldName", "tinydroid"), null);
        bridge.told = null;
        bridge.tell();
        if (glue != null) glue.tell(true);
        say("Page.setInterceptFileChooserDialog", o("enabled", true), null);
        intercept(all);
        cast();
        // what is fetched for the page itself is known by its number: nothing goes out before that is there
        say("Page.getFrameTree", null, x -> {
            frame = x.getJSONObject("frameTree").getJSONObject("frame").getString("id");
            go();
            ArrayList<Runnable> l = new ArrayList<>(late);
            late.clear();
            for (Runnable r : l) r.run();
        });
    }
    private boolean every;
    /** Documents always wait for an answer, everything else only if the app wants to see it. */
    private void intercept(boolean all) {
        every = all;
        JSONArray a = l(o("urlPattern", "*", "resourceType", "Document", "requestStage", "Request"), o("urlPattern", "*", "resourceType", "Document", "requestStage", "Response"), o("urlPattern", "file://*", "requestStage", "Request"));
        if (all) a.put(o("urlPattern", "*", "requestStage", "Request"));
        say("Fetch.enable", o("patterns", a), null);
    }
    /** Has the app written this method itself? */
    static boolean overrides(Object x, Class<?> base, String name) {
        if (x == null) return false;
        for (Class<?> k = x.getClass(); k != null && k != base; k = k.getSuperclass()) for (java.lang.reflect.Method m : k.getDeclaredMethods()) if (m.getName().equals(name)) return true;
        return false;
    }
    private int cw, ch; private float ds = 1;
    /** So high can a piece be (points); is there one; where the page has been told to begin with it, and where the picture that is there begins (both as the page counts) */
    private static final int PIECE = 4096;
    private boolean tower; private int from; private float base;
    private final Rect sight = new Rect();
    private void piece() {
        if (!tower || !ready || !v.getLocalVisibleRect(sight)) return;
        int most = Math.max(0, tall - ch), top = Math.round(sight.top / ds), end = Math.round(sight.bottom / ds), room = ch / 8;
        if ((top >= from + room || from == 0) && (end <= from + ch - room || from >= most)) return;
        int to = Math.max(0, Math.min(most, (top + end - ch) / 2));
        if (to == from) return;
        from = to;
        say("Runtime.evaluate", o("expression", "scrollTo({left:0,top:" + to + ",behavior:'instant'})"), null);
    }
    private void size() {
        int w = v.getWidth(), h = v.getHeight();
        float d = density();
        if (w < 16 * d) w = v.getRootView().getWidth();
        if (h < 16 * d) h = v.getRootView().getHeight();
        if (w <= 0 || h <= 0) { int[] g = Sys.display(); w = g[0]; h = g[1]; }
        // one as high as a long page is not painted as a whole: a piece of it is, and that goes with what can be seen
        tower = !WebEngine.own && v.getHeight() > PIECE;
        if (tower) h = PIECE; else { from = 0; base = 0; }
        cw = Math.max(1, Math.round(w / d)); ds = (float) w / cw; ch = Math.max(1, Math.round(h / ds));
        // Only if an app asks for it a page may be wider than the view, as it says itself or as pages for big screens are (980)
        boolean wide = s.getUseWideViewPort();
        // a page that is a window has the size of that
        if (ready && WebEngine.own) { say("Emulation.setDeviceMetricsOverride", o("width", 0, "height", 0, "deviceScaleFactor", 0, "mobile", wide), null); return; }
        if (ready) say("Emulation.setDeviceMetricsOverride", o("width", cw, "height", ch, "deviceScaleFactor", (double) ds, "mobile", wide, "screenWidth", cw, "screenHeight", ch), null);
        // the bars at the side are ours
        if (ready) say("Emulation.setScrollbarsHidden", o("hidden", true), null);
    }
    private int paper = 0xffffffff;
    public void setBackgroundColor(int c) { paper = c; paper(); }
    /** What a page lies on. It comes as a picture that nothing shines through, so an app that wants that gets the colour of what is behind. */
    private void paper() {
        if (!ready) return;
        int c = paper;
        for (android.view.ViewParent p = v.getParent(); p instanceof View && c >>> 24 < 255; p = p.getParent()) { android.graphics.drawable.Drawable d = ((View) p).getBackground(); if (d != null) c = over(c, first(d)); }
        if (c >>> 24 < 255) { android.util.TypedValue t = new android.util.TypedValue(); c = over(c, v.getContext().getTheme().resolveAttribute(android.R.attr.colorBackground, t, true) && t.type >= android.util.TypedValue.TYPE_FIRST_COLOR_INT && t.type <= android.util.TypedValue.TYPE_LAST_COLOR_INT ? t.data : -1); }
        say("Emulation.setDefaultBackgroundColorOverride", c == -1 ? null : o("color", o("r", c >> 16 & 255, "g", c >> 8 & 255, "b", c & 255, "a", 1)), null);
    }
    private static int first(android.graphics.drawable.Drawable d) {
        if (d instanceof android.graphics.drawable.ColorDrawable) return ((android.graphics.drawable.ColorDrawable) d).getColor();
        android.graphics.drawable.Drawable.ConstantState s = d.getConstantState();
        if (s == null) return 0;
        // the middle of a copy, small
        android.graphics.Bitmap b = android.graphics.Bitmap.createBitmap(16, 16, android.graphics.Bitmap.Config.ARGB_8888);
        try { d = s.newDrawable(); d.setBounds(0, 0, 16, 16); d.draw(new android.graphics.Canvas(b)); return b.getPixel(8, 8); } catch (RuntimeException e) { return 0; }
    }
    /** One colour over another */
    private static int over(int a, int b) {
        int x = a >>> 24, y = (b >>> 24) * (255 - x) / 255, n = x + y, c = n << 24;
        if (n == 0) return 0;
        for (int i = 0; i < 24; i += 8) c |= ((a >> i & 255) * x + (b >> i & 255) * y) / n << i;
        return c;
    }
    /** Android writes with Roboto where a page says nothing about it, the browser of a computer with a face for books. */
    void fonts() {
        if (!ready) return;
        say("Page.setFontFamilies", o("fontFamilies", o("standard", "Arial", "sansSerif", "Arial")), null);
        say("Page.setFontSizes", o("fontSizes", o("standard", s.letters(s.getDefaultFontSize()), "fixed", s.letters(s.getDefaultFixedFontSize()))), null);
    }
    void wide() { if (ready) size(); }
    /** An Android that says what it is: the name of the device, and the version of the engine that is really there. */
    void agent() {
        String a = s.agent(), full = WebEngine.version(), v1 = full.substring(0, Math.max(0, full.indexOf('.')));
        JSONObject meta = !a.contains("Chrome/" + v1 + ".") ? null : o("platform", "Android", "platformVersion", Build.VERSION.RELEASE + ".0.0", "architecture", "", "model", Build.MODEL, "mobile", true, "bitness", "", "wow64", false,
            "brands", l(o("brand", "Android WebView", "version", v1), o("brand", "Chromium", "version", v1), o("brand", "Not/A)Brand", "version", "8")),
            "fullVersionList", l(o("brand", "Android WebView", "version", full), o("brand", "Chromium", "version", full), o("brand", "Not/A)Brand", "version", "8.0.0.0")));
        String lang = v.getResources().getConfiguration().getLocales().toLanguageTags();
        if (ready) say("Emulation.setUserAgentOverride", o("userAgent", a, "acceptLanguage", lang, "platform", "Linux aarch64", "userAgentMetadata", meta), null);
    }
    void scripts(boolean on) { if (ready) say("Emulation.setScriptExecutionDisabled", o("value", !on), null); }

    // ---- loading ----
    private void load(Load w) {
        if (w.url == null) return;
        want = w; url = w.url; first = w.url; broken = broken && !WebEngine.able(); title = "";
        if (ready && frame != null) go(); else if (!ready) { if (n == 0 && !WebEngine.able()) { none(); return; } look(false); v.invalidate(); }
    }
    /** Is the next document one that the app has asked for? Then it is not asked whether it wants to. */
    private Load mine; private boolean ours;
    private void go() {
        Load w = want;
        if (w == null) return;
        want = null;
        mine = w; ours = true;
        if (paper >>> 24 < 255) paper();
        bridge.tell();
        if (glue != null) glue.tell(false);
        String u = w.url;
        if (w.data != null) {
            if (web(w.base)) given.put(u = w.base, w); else if (w.data.length() < 1 << 20) { u = "data:" + w.type + ";base64," + Base64.encodeToString(w.data.getBytes(), Base64.NO_WRAP); given.put(u, w); }
            else { String d = w.data; say("Page.navigate", o("url", "about:blank"), null); say("Page.setDocumentContent", o("frameId", frame, "html", d), null); return; }
        }
        progress(10);
        String to = u;
        say("Page.navigate", o("url", u), r -> { String e = r.optString("errorText", null); if (e != null && !e.contains("ERR_ABORTED")) failed = e; if (e != null && e.contains("ERR_ABORTED")) stopped(); if (r.has("error")) { Log.w("tinydroid", "web: " + to + ": " + r.optJSONObject("error").optString("message")); error(to, "net::ERR_INVALID_URL", true); stopped(); } });
    }
    private static boolean web(String u) { return u != null && (u.startsWith("http://") || u.startsWith("https://") || u.startsWith("file://")); }
    public void loadUrl(String u) { loadUrl(u, null); }
    public void loadUrl(String u, Map<String, String> h) {
        if (u == null) return;
        if (u.startsWith("javascript:")) { evaluateJavaScript(Uri.decode(u.substring(11)), null); return; }
        Load w = new Load();
        w.url = u.contains(":") ? u : "http://" + u; w.head = h == null || h.isEmpty() ? null : new HashMap<>(h);
        load(w);
    }
    public void postUrl(String u, byte[] d) { Load w = new Load(); w.url = u; if (u.startsWith("http")) w.post = d == null ? new byte[0] : d; load(w); }
    public void loadData(String d, String m, String e) {
        Load w = new Load();
        w.url = "about:blank"; w.type = m == null || m.isEmpty() ? "text/html" : m;
        w.data = "base64".equals(e) ? new String(Base64.decode(d == null ? "" : d, 0)) : d == null ? "" : d.contains("%") ? Uri.decode(d) : d;
        if (!w.type.contains("charset")) w.type += ";charset=utf-8";
        load(w);
    }
    public void loadDataWithBaseURL(String b, String d, String m, String e, String h) {
        Load w = new Load();
        w.base = b; w.data = d == null ? "" : d; w.keep = h; w.type = (m == null || m.isEmpty() ? "text/html" : m) + ";charset=utf-8"; w.url = web(b) ? b : h == null || h.isEmpty() ? "about:blank" : h;
        load(w);
    }
    public void reload() { broken = false; if (ready) { ours = true; mine = null; firm("Page.reload", null, () -> true); } else { want = again(); if (want != null) load(want); } }
    public void stopLoading() { if (ready) say("Page.stopLoading", null, null); want = null; }

    // ---- what it says ----
    private String failed; private boolean loading, sick;
    void heard(String k, JSONObject a) throws JSONException {
        switch (k) {
            case "Tinydroid.ready": setup(); break;
            case "Page.screencastFrame": picture(a); break;
            case "Fetch.requestPaused": paused(a); break;
            case "Page.frameStartedLoading": if (a.optString("frameId").equals(frame) && progress == 100) progress(10); break;
            case "Page.frameNavigated": {
                JSONObject f = a.getJSONObject("frame");
                if (f.has("parentId")) break;
                frame = f.getString("id");
                String u = f.getString("url") + f.optString("urlFragment");
                sick = f.has("unreachableUrl");
                if (sick) u = f.getString("unreachableUrl");
                if (u.equals("about:blank") && first == null) break;
                Load g = given.get(u);
                url = g != null ? g.url : u;
                loading = true;
                if (glue != null) glue.gone();
                field(null);
                // a new page says nothing as long as it is at its top
                p.super_scrollTo(0, 0);
                from = 0;
                String at = url;
                boolean bad = sick;
                // apps look at the cookies in every one of these calls
                fresh(() -> {
                    progress(40);
                    if (c != null) { c.onPageStarted(v, at, null); if (c != null && !at.startsWith("data:")) c.doUpdateVisitedHistory(v, at, false); }
                    if (bad) { error(at, failed == null ? "net::ERR_FAILED" : failed, true); failed = null; }
                });
                break;
            }
            case "Page.navigatedWithinDocument":
                if (!a.optString("frameId").equals(frame)) break;
                url = a.getString("url");
                fresh(() -> { if (c != null) c.doUpdateVisitedHistory(v, url, false); });
                break;
            case "Page.domContentEventFired": { String u = url; if (loading) soon(() -> { progress(80); if (c != null) c.onPageCommitVisible(v, u); }); break; }
            case "Page.loadEventFired": if (!sick) finished(); break;
            case "Page.frameStoppedLoading": if (a.optString("frameId").equals(frame)) finished(); break;
            case "Page.frameRequestedNavigation": {
                String u = a.getString("url");
                // others are asked about when they are fetched, and most of these have been told already
                if (!foreign(u) || u.equals(sent) && SystemClock.uptimeMillis() < when + 1000) break;
                sent = u; when = SystemClock.uptimeMillis();
                ask(u, a.optBoolean("main", a.optString("frameId").equals(frame)), false, a.optString("reason").endsWith("Click") || a.optString("reason").startsWith("form"), null, "GET", null);
                break;
            }
            case "Page.windowOpen": opened(a.getString("url"), a.optBoolean("userGesture")); break;
            case "Page.javascriptDialogOpening": dialog(a); break;
            case "Page.fileChooserOpened": choose(a); break;
            case "Runtime.bindingCalled": if (a.getString("name").equals("tinydroid_say")) told(a.getString("payload")); else if (glue != null && a.getString("name").equals(glue.word)) glue.heard(a.getString("payload"), a.getInt("executionContextId")); break;
            case "Runtime.consoleAPICalled": console(a); break;
            case "Inspector.targetCrashed": Log.w("tinydroid", "web: the process of the page has ended"); broken = true; v.invalidate(); break;
        }
    }
    /** The next thing that the app hears may have to wait for an answer of the engine: what comes after it waits in line, so that the order stays. */
    private final ArrayDeque<Runnable> line = new ArrayDeque<>(); private boolean waits;
    private void soon(Runnable r) { if (waits) line.add(r); else r.run(); }
    /** With the cookies and the history as they are now */
    private void fresh(Runnable r) {
        soon(() -> {
            waits = true;
            WebCookies.get().take(n, () -> past(() -> { waits = false; r.run(); while (!waits && !line.isEmpty()) line.poll().run(); }));
        });
    }
    /** The last address of an app that somebody wanted to go to, and when */
    private String sent; private long when;
    /** A page that is always higher than its window would grow for ever if that follows it. */
    private int grown; private long last;
    private boolean runs() {
        long now = SystemClock.uptimeMillis();
        grown = tall > v.getHeight() / ds && now < last + 500 ? grown + 1 : 0;
        last = now;
        return grown > 12;
    }
    private void told(String t) {
        String r = t.substring(1);
        switch (t.charAt(0)) {
            case 'f': field(r.isEmpty() ? null : r); break;
            case 'x': { String u = r.substring(2); if (u.equals(sent) && SystemClock.uptimeMillis() < when + 1000) break; sent = u; when = SystemClock.uptimeMillis(); ask(u, r.charAt(1) == '1', false, r.charAt(0) == '1', null, "GET", null); break; }
            case 't': if (sick || r.equals(title)) break; title = r.isEmpty() ? url : r; if (!r.isEmpty()) soon(() -> { if (cc != null) cc.onReceivedTitle(v, r); }); break;
            case 'h': { int i = r.indexOf(' '); tall = Integer.parseInt(r.substring(0, i)); all = Integer.parseInt(r.substring(i + 1)); ViewGroup.LayoutParams l = v.getLayoutParams(); if ((free || l != null && l.height == -2) && !runs()) v.requestLayout(); break; }
            case 'p': { int i = r.indexOf(' '); WebPort x = ports.get(Integer.parseInt(r.substring(0, i))); if (x != null) x.hear(new WebMessage(r.substring(i + 1))); break; }
            case 's': { if (tower) break; int i = r.indexOf(' '); p.super_scrollTo(Math.round(Integer.parseInt(r.substring(0, i)) * ds), Math.round(Integer.parseInt(r.substring(i + 1)) * ds)); break; }
        }
    }
    private void progress(int x) { if (x == progress || x < progress && x > 10) return; progress = x; if (cc != null) cc.onProgressChanged(v, x); }
    /** It is there, or it did not work. */
    private void finished() {
        if (!loading) { stopped(); return; }
        loading = false; ours = false;
        String u = url;
        fresh(() -> { progress(100); if (c != null) c.onPageFinished(v, u); if (!v.isShown() && !Setelan.web().equals("always")) WebEngine.main.postDelayed(gone, 10000); });
    }
    /** It was loaded where nobody sees it, and nobody has shown it since. */
    private final Runnable gone = () -> { if (seen && !printing && !v.isShown() && want == null && progress == 100) see(false); };
    private void stopped() { if (!loading) soon(() -> { if (!loading) progress(100); }); }
    private void error(String u, String e, boolean main) {
        if (c == null) return;
        int k = code(e);
        Log.i("tinydroid", "web: " + u.split("\\?")[0] + ": " + e);
        c.onReceivedError(v, new Ask(u, main, false, false, "GET", null), new WebResourceError() { public int getErrorCode() { return k; } public CharSequence getDescription() { return e; } });
    }
    private static int code(String e) {
        String[] n = { "NAME_NOT_RESOLVED", "INTERNET_DISCONNECTED", "NAME_RESOLUTION", "CONNECTION_TIMED_OUT", "TIMED_OUT", "CERT", "SSL", "TOO_MANY_REDIRECTS", "UNKNOWN_URL_SCHEME", "INVALID_URL", "FILE_NOT_FOUND", "CONNECTION", "ADDRESS", "EMPTY_RESPONSE", "ACCESS_DENIED" };
        int[] k = { -2, -2, -2, -8, -8, -11, -11, -9, -10, -12, -14, -6, -6, -1, -13 };
        for (int i = 0; i < n.length; i++) if (e.contains(n[i])) return k[i];
        return WebViewClient.ERROR_UNKNOWN;
    }

    // ---- where to go ----
    /** What the engine cannot open: the addresses of apps */
    private static boolean foreign(String u) { int i = u.indexOf(':'); if (i <= 0) return false; switch (u.substring(0, i).toLowerCase(Locale.ROOT)) { case "http": case "https": case "file": case "data": case "about": case "blob": case "javascript": case "chrome-error": case "ws": case "wss": case "filesystem": return false; default: return true; } }
    static final class Ask implements WebResourceRequest {
        private final String u, m; private final boolean main, red, hand; private final Map<String, String> h;
        Ask(String u, boolean main, boolean red, boolean hand, String m, Map<String, String> h) { this.u = u; this.main = main; this.red = red; this.hand = hand; this.m = m; this.h = h == null ? new HashMap<>() : h; }
        public Uri getUrl() { return Uri.parse(u); } public boolean isForMainFrame() { return main; } public boolean isRedirect() { return red; } public boolean hasGesture() { return hand; } public String getMethod() { return m; } public Map<String, String> getRequestHeaders() { return h; }
    }
    /** Does the app want to go there itself? `then` hears whether it does. */
    private void ask(String u, boolean main, boolean red, boolean hand, Map<String, String> h, String m, android.webkit.ValueCallback<Boolean> then) {
        WebCookies.get().take(n, () -> {
            boolean r = c != null && c.shouldOverrideUrlLoading(v, new Ask(u, main, red, hand, m, h));
            if (then != null) then.onReceiveValue(r);
            else if (!r && c == null) try { v.getContext().startActivity(u.startsWith("intent:") ? Intent.parseUri(u, Intent.URI_INTENT_SCHEME) : new Intent(Intent.ACTION_VIEW, Uri.parse(u)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)); } catch (Exception e) { Log.w("tinydroid", "web: nobody opens " + u.split("[?#]")[0]); }
        });
    }
    private static Map<String, String> heads(JSONObject q) { HashMap<String, String> r = new HashMap<>(); JSONObject h = q.optJSONObject("headers"); if (h != null) for (Iterator<String> i = h.keys(); i.hasNext(); ) { String k = i.next(); r.put(k, h.optString(k)); } return r; }
    private static String head(JSONArray h, String n) { for (int i = 0; h != null && i < h.length(); i++) { JSONObject x = h.optJSONObject(i); if (x.optString("name").equalsIgnoreCase(n)) return x.optString("value"); } return null; }
    private void on(String id) { say("Fetch.continueRequest", o("requestId", id), null); }
    private void fail(String id, String why) { say("Fetch.failRequest", o("requestId", id, "errorReason", why), null); }
    /** Something is about to be fetched, or its answer has begun to come. */
    private void paused(JSONObject a) throws JSONException {
        String id = a.getString("requestId");
        JSONObject q = a.getJSONObject("request");
        String u = q.getString("url"), m = q.optString("method", "GET");
        boolean doc = a.optString("resourceType").equals("Document"), main = doc && a.optString("frameId").equals(frame);
        if (a.has("responseStatusCode") || a.has("responseErrorReason")) { answered(a, id, u, m, doc, main); return; }
        Load w = main && ours ? mine : null;
        boolean red = a.has("redirectedRequestId");
        if (doc && !red && w != null && w.data != null && (u.equals(w.base) || same(u, w.base))) { mine = null; serve(id, 200, "OK", w.type, null, w.data.getBytes()); return; }
        // somebody goes back to what was given as text
        Load g = main && !red && !m.equals("POST") ? given.get(u) : null;
        if (g != null && (ours || q.optBoolean("isSameSite"))) { serve(id, 200, "OK", g.type, null, g.data.getBytes()); return; }
        if (u.startsWith("file:")) { file(id, u); return; }
        if (every && !(main && w == null && !ours)) { through(id, u, m, main, red, q, w); return; }
        if (main && !m.equals("POST") && (!ours || red)) {
            ask(u, true, red, true, heads(q), m, r -> { if (r) { ours = false; fail(id, "Aborted"); } else if (every) try { through(id, u, m, true, red, q, null); } catch (JSONException e) { on(id); } else on(id); });
            return;
        }
        send(id, q, w);
    }
    private static boolean same(String a, String b) { return b != null && (a.equals(b + "/") || Uri.parse(a).normalizeScheme().equals(Uri.parse(b).normalizeScheme())); }
    /** Let it go, with what the app has given along. */
    private void send(String id, JSONObject q, Load w) {
        if (w == null || w.post == null && w.head == null) { mine = null; on(id); return; }
        mine = null;
        Map<String, String> h = heads(q);
        if (w.head != null) for (Map.Entry<String, String> e : w.head.entrySet()) { h.keySet().removeIf(k -> k.equalsIgnoreCase(e.getKey())); h.put(e.getKey(), e.getValue()); }
        if (w.post != null) h.put("Content-Type", "application/x-www-form-urlencoded");
        JSONArray l = new JSONArray();
        for (Map.Entry<String, String> e : h.entrySet()) l.put(o("name", e.getKey(), "value", e.getValue()));
        say("Fetch.continueRequest", o("requestId", id, "headers", l, "method", w.post == null ? null : "POST", "postData", w.post == null ? null : Base64.encodeToString(w.post, Base64.NO_WRAP)), null);
    }
    /** The app sees everything that is fetched and may answer itself: on a thread of its own, as on a phone. */
    private void through(String id, String u, String m, boolean main, boolean red, JSONObject q, Load w) throws JSONException {
        WebViewClient k = c;
        Map<String, String> h = heads(q);
        bridge.run(() -> {
            WebResourceResponse r = null;
            try { r = k == null ? null : k.shouldInterceptRequest(v, new Ask(u, main, red, false, m, h)); } catch (RuntimeException e) { Log.w("tinydroid", "shouldInterceptRequest", e); }
            WebResourceResponse x = r;
            byte[] b = null;
            if (x != null) try { b = x.getData() == null ? new byte[0] : bytes(x.getData()); } catch (IOException e) { b = new byte[0]; }
            byte[] y = b;
            WebEngine.main.post(() -> { if (x == null) send(id, q, w); else serve(id, x.getStatusCode() == 0 ? 200 : x.getStatusCode(), x.getReasonPhrase(), x.getMimeType() == null ? null : x.getMimeType() + (x.getEncoding() == null || x.getMimeType().contains("charset") ? "" : ";charset=" + x.getEncoding()), x.getResponseHeaders(), y); });
        });
    }
    private static byte[] bytes(InputStream i) throws IOException { ByteArrayOutputStream o = new ByteArrayOutputStream(); byte[] b = new byte[16384]; try { for (int n; (n = i.read(b)) > 0; ) o.write(b, 0, n); } finally { i.close(); } return o.toByteArray(); }
    private void serve(String id, int code, String phrase, String type, Map<String, String> h, byte[] d) {
        JSONArray l = new JSONArray();
        if (type != null) l.put(o("name", "Content-Type", "value", type));
        if (h != null) for (Map.Entry<String, String> e : h.entrySet()) if (e.getKey() != null && !(type != null && e.getKey().equalsIgnoreCase("Content-Type"))) l.put(o("name", e.getKey(), "value", String.valueOf(e.getValue())));
        say("Fetch.fulfillRequest", o("requestId", id, "responseCode", code, "responsePhrase", phrase == null || phrase.isEmpty() ? null : phrase, "responseHeaders", l, "body", Base64.encodeToString(d, Base64.NO_WRAP)), null);
    }
    /** Files of the app and of the device: the engine has others. */
    private void file(String id, String u) {
        String f = Uri.parse(u).getPath();
        InputStream i = null;
        try {
            if (f.startsWith("/android_asset/")) i = v.getContext().getAssets().open(f.substring(15));
            else if (f.startsWith("/android_res/")) { String[] r = f.substring(13).split("[/.]"); i = v.getResources().openRawResource(v.getResources().getIdentifier(r[1], r[0], v.getContext().getPackageName())); }
            else if (s.files && new File(f).isFile()) i = new FileInputStream(f);
            if (i == null) { fail(id, s.files ? "Failed" : "AccessDenied"); return; }
            String t = java.net.URLConnection.guessContentTypeFromName(f);
            if (t == null) t = MimeTypeMap.getSingleton().getMimeTypeFromExtension(MimeTypeMap.getFileExtensionFromUrl(f));
            if (f.endsWith(".js")) t = "text/javascript"; else if (f.endsWith(".css")) t = "text/css"; else if (f.endsWith(".svg")) t = "image/svg+xml";
            serve(id, 200, "OK", t == null ? "application/octet-stream" : t.startsWith("text/") ? t + ";charset=utf-8" : t, null, bytes(i));
        } catch (IOException | RuntimeException e) { Log.w("tinydroid", "web: " + u + ": " + e); fail(id, "Failed"); }
    }
    private void answered(JSONObject a, String id, String u, String m, boolean doc, boolean main) throws JSONException {
        int k = a.optInt("responseStatusCode");
        JSONArray h = a.optJSONArray("responseHeaders");
        if (k == 0 || !doc) { on(id); return; }
        String to = k >= 300 && k < 400 ? head(h, "location") : null;
        // sent on to an app: that is how a sign-in ends that began in one
        if (to != null && foreign(to)) { ours = false; fail(id, "Aborted"); ask(to, main, true, true, null, "GET", null); return; }
        String type = head(h, "content-type"), as = head(h, "content-disposition");
        String t = type == null ? "" : type.split(";")[0].trim().toLowerCase(Locale.ROOT);
        if (main && k == 200 && (as != null && as.trim().toLowerCase(Locale.ROOT).startsWith("attachment") || !t.isEmpty() && !(t.startsWith("text/") || t.startsWith("image/") || t.startsWith("video/") || t.startsWith("audio/") || t.endsWith("html+xml") || t.endsWith("json") || t.endsWith("xml") || t.endsWith("javascript") || t.startsWith("multipart/")))) {
            long n = -1; try { n = Long.parseLong(head(h, "content-length")); } catch (NumberFormatException e) { }
            ours = false;
            fail(id, "Aborted");
            if (down != null) down.onDownloadStart(u, s.agent(), as, t, n);
            return;
        }
        if (k >= 400 && c != null) {
            HashMap<String, String> r = new HashMap<>();
            for (int i = 0; h != null && i < h.length(); i++) r.put(h.getJSONObject(i).optString("name"), h.getJSONObject(i).optString("value"));
            String phrase = a.optString("responseStatusText");
            c.onReceivedHttpError(v, new Ask(u, main, false, false, m, null), new WebResourceResponse(t.isEmpty() ? "text/html" : t, "utf-8", k, phrase.isEmpty() ? "Error" : phrase, r, new ByteArrayInputStream(new byte[0])));
        }
        on(id);
    }
    /** The page wants another window. Without one it goes on in this one. */
    private void opened(String u, boolean hand) {
        if (u == null || u.isEmpty() || u.equals("about:blank") && !s.many) return;
        if (s.many && cc != null) {
            WebView.WebViewTransport t = v.new WebViewTransport();
            Message m = Message.obtain(new Handler(Looper.getMainLooper(), x -> { WebView w = ((WebView.WebViewTransport) x.obj).getWebView(); if (w != null) w.loadUrl(u); return true; }), 0, t);
            if (cc.onCreateWindow(v, false, hand, m)) return;
        }
        if (foreign(u)) { ask(u, true, false, hand, null, "GET", null); return; }
        ask(u, true, false, hand, null, "GET", r -> { if (!r) loadUrl(u); });
    }

    // ---- what was before ----
    private JSONArray been; private int at, start = -1;
    /** Ask where we are among all the pages that were seen, then go on. */
    private void past(Runnable then) {
        say("Page.getNavigationHistory", null, r -> {
            JSONArray e = r.optJSONArray("entries");
            if (e != null) {
                been = new JSONArray();
                // the empty page from the start does not count
                int skip = 0;
                while (skip < e.length() - 1 && (e.getJSONObject(skip).getString("url").equals("about:blank") || e.getJSONObject(skip).getString("url").startsWith("chrome://"))) skip++;
                for (int i = skip; i < e.length(); i++) been.put(e.getJSONObject(i));
                at = Math.max(0, r.optInt("currentIndex") - skip);
            }
            then.run();
        });
    }
    public boolean canGoBack() { return been != null && at > 0; }
    public boolean canGoForward() { return been != null && at < been.length() - 1; }
    public boolean canGoBackOrForward(int k) { return been != null && at + k >= 0 && at + k < been.length(); }
    public void goBack() { goBackOrForward(-1); }
    public void goForward() { goBackOrForward(1); }
    public void goBackOrForward(int k) { if (!canGoBackOrForward(k) || !ready) return; at += k; ours = true; mine = null; firm("Page.navigateToHistoryEntry", o("entryId", been.optJSONObject(at).optInt("id")), () -> true); }
    public void clearHistory() { if (ready) say("Page.resetNavigationHistory", null, null); if (been != null) { JSONObject e = been.optJSONObject(at); been = new JSONArray(); if (e != null) been.put(e); at = 0; } }
    private final class Item extends WebHistoryItem {
        final String u, t; Item(String u, String t) { this.u = u; this.t = t; }
        public int getId() { return 0; } public String getUrl() { return u; } public String getOriginalUrl() { return u; } public String getTitle() { return t; } public Bitmap getFavicon() { return null; } protected WebHistoryItem clone() { return new Item(u, t); }
    }
    private final class Past extends WebBackForwardList {
        final ArrayList<Item> l = new ArrayList<>(); int k;
        public WebHistoryItem getCurrentItem() { return l.isEmpty() ? null : l.get(k); } public int getCurrentIndex() { return l.isEmpty() ? -1 : k; } public WebHistoryItem getItemAtIndex(int i) { return i < 0 || i >= l.size() ? null : l.get(i); } public int getSize() { return l.size(); }
        protected WebBackForwardList clone() { Past p = new Past(); p.l.addAll(l); p.k = k; return p; }
    }
    public WebBackForwardList copyBackForwardList() {
        Past r = new Past();
        if (been == null) { if (url != null) r.l.add(new Item(url, title)); return r; }
        for (int i = 0; i < been.length(); i++) { JSONObject e = been.optJSONObject(i); Load g = given.get(e.optString("url")); r.l.add(new Item(g == null ? e.optString("url") : g.url, i == at ? title : e.optString("title"))); }
        r.k = at;
        return r;
    }
    public WebBackForwardList saveState(Bundle b) { if (url == null) return null; b.putString("tinydroid.url", url); return copyBackForwardList(); }
    public WebBackForwardList restoreState(Bundle b) { String u = b.getString("tinydroid.url"); if (u == null) return null; loadUrl(u); return copyBackForwardList(); }

    // ---- scripts ----
    public void evaluateJavaScript(String j, ValueCallback<String> r) {
        if (!ready) {
            // it waits for the page, if one is on its way
            boolean[] done = { false };
            Runnable x = () -> { if (done[0]) return; done[0] = true; if (ready) evaluateJavaScript(j, r); else if (r != null) r.onReceiveValue("null"); };
            if (want == null && n == 0 || broken) { WebEngine.main.post(x); return; }
            late.add(x);
            WebEngine.main.postDelayed(x, 8000);
            return;
        }
        say("Runtime.evaluate", o("expression", j, "returnByValue", true, "userGesture", true, "allowUnsafeEvalBlockedByCSP", true), a -> {
            if (r == null) return;
            JSONObject q = a.optJSONObject("result");
            r.onReceiveValue(q == null || a.has("exceptionDetails") || !q.has("value") ? "null" : WebBridge.json(q.get("value")));
        });
    }
    /** Something for the script that lives beside the page */
    void beside(String j) {
        if (!ready || frame == null) { if (!dead) late.add(() -> { if (ready) beside(j); }); return; }
        say("Page.createIsolatedWorld", o("frameId", frame, "worldName", "tinydroid"), a -> { if (a.has("executionContextId")) say("Runtime.evaluate", o("expression", j, "contextId", a.getInt("executionContextId")), null); });
    }
    public WebMessagePort[] createWebMessageChannel() { return WebPort.pair(this, ++channels); }
    public void postMessageToMainFrame(WebMessage m, Uri to) { WebPort.send(this, m, to); }
    public void addJavascriptInterface(Object x, String name) { bridge.add(name, x); }
    public void removeJavascriptInterface(String name) { bridge.add(name, null); }

    // ---- dialogs ----
    private void dialog(JSONObject a) {
        String k = a.optString("type"), m = a.optString("message"), d = a.optString("defaultPrompt"), u = a.optString("url");
        if (k.equals("prompt") && bridge.asks(m, d)) return;
        JsPromptResult r = new JsPromptResult(x -> say("Page.handleJavaScriptDialog", o("accept", x.getResult(), "promptText", ((JsPromptResult) x).getStringResult()), null));
        if (cc == null) { r.cancel(); return; }
        boolean done;
        int t;
        switch (k) {
            case "alert": t = JsDialogHelper.ALERT; done = cc.onJsAlert(v, u, m, r); break;
            case "confirm": t = JsDialogHelper.CONFIRM; done = cc.onJsConfirm(v, u, m, r); break;
            case "prompt": t = JsDialogHelper.PROMPT; done = cc.onJsPrompt(v, u, m, d, r); break;
            default: t = JsDialogHelper.UNLOAD; done = cc.onJsBeforeUnload(v, u, m, r);
        }
        if (!done) new JsDialogHelper(r, t, d, m, u).showDialog(v.getContext());
    }
    private void console(JSONObject a) {
        if (cc == null) return;
        StringBuilder b = new StringBuilder();
        JSONArray l = a.optJSONArray("args");
        for (int i = 0; l != null && i < l.length(); i++) { JSONObject x = l.optJSONObject(i); if (i > 0) b.append(' '); b.append(x.has("value") ? String.valueOf(x.opt("value")) : x.optString("description", x.optString("type"))); }
        ConsoleMessage.MessageLevel k;
        switch (a.optString("type")) { case "error": case "assert": k = ConsoleMessage.MessageLevel.ERROR; break; case "warning": k = ConsoleMessage.MessageLevel.WARNING; break; case "debug": k = ConsoleMessage.MessageLevel.TIP; break; default: k = ConsoleMessage.MessageLevel.LOG; }
        String src = url; int line = 0;
        JSONObject st = a.optJSONObject("stackTrace"); JSONArray f = st == null ? null : st.optJSONArray("callFrames");
        if (f != null && f.length() > 0) { src = f.optJSONObject(0).optString("url", src); line = f.optJSONObject(0).optInt("lineNumber") + 1; }
        cc.onConsoleMessage(new ConsoleMessage(b.toString(), src, line, k));
    }
    /** The page wants a file. What the app gives is copied to where the engine can read it. */
    private void choose(JSONObject a) {
        int id = a.optInt("backendNodeId");
        boolean many = a.optString("mode").equals("selectMultiple");
        ValueCallback<Uri[]> got = l -> {
            JSONArray f = new JSONArray();
            for (int i = 0; l != null && i < l.length; i++) { String x = copy(l[i], i); if (x != null) f.put(x); }
            if (f.length() > 0) say("DOM.setFileInputFiles", o("files", f, "backendNodeId", id), null);
        };
        if (cc == null) return;
        cc.onShowFileChooser(v, got, new WebChromeClient.FileChooserParams() {
            public int getMode() { return many ? MODE_OPEN_MULTIPLE : MODE_OPEN; } public String[] getAcceptTypes() { return new String[] { "*/*" }; } public boolean isCaptureEnabled() { return false; } public CharSequence getTitle() { return null; } public String getFilenameHint() { return null; }
            public Intent createIntent() { Intent i = new Intent(Intent.ACTION_GET_CONTENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*"); if (many) i.putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true); return i; }
        });
    }
    private String copy(Uri u, int k) {
        File d = new File(WebEngine.folder(), "send/" + k);
        d.mkdirs();
        String n = u.getLastPathSegment();
        try (android.database.Cursor q = "content".equals(u.getScheme()) ? v.getContext().getContentResolver().query(u, new String[] { "_display_name" }, null, null, null) : null) { if (q != null && q.moveToFirst() && q.getString(0) != null) n = q.getString(0); } catch (RuntimeException e) { }
        File f = new File(d, n == null ? "file" : n.replace('/', '_'));
        try (InputStream i = v.getContext().getContentResolver().openInputStream(u); OutputStream o = new FileOutputStream(f)) { byte[] b = new byte[16384]; for (int x; (x = i.read(b)) > 0; ) o.write(b, 0, x); } catch (IOException | RuntimeException e) { Log.w("tinydroid", "web: " + u, e); return null; }
        // the engine lives on the computer: it knows files by another name
        return "tinydroid:" + f.getPath();
    }

    // ---- to be seen ----
    private Bitmap shown; private final Paint soft = new Paint(Paint.FILTER_BITMAP_FLAG); private boolean casting; private int casts;
    /** Pictures come as long as somebody looks. */
    private void cast() {
        if (WebEngine.own) { place(); return; }
        if (seen) { casting = true; int k = ++casts; firm("Page.startScreencast", o("format", "jpeg", "quality", 85, "maxWidth", Math.round(cw * ds) + 2, "maxHeight", Math.round(ch * ds) + 2), () -> casting && k == casts); }
        else if (casting) { casting = false; say("Page.stopScreencast", null, null); }
    }
    private void picture(JSONObject a) {
        // the runtime has put it into place, or says how big it is and waits for a place
        String[] g = a.optString("data").split(" ");
        if (g.length == 2) {
            int w = Integer.parseInt(g[0]), h = Integer.parseInt(g[1]);
            if (w > 0 && h > 0 && w <= 4096 && h <= 8192 && Math.abs(w - cw * ds) < 4 && Math.abs(h - ch * ds) < 4) { if (shown == null || shown.getWidth() != w || shown.getHeight() != h) { shown = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888); WebEngine.into(n, shown); } }
            else {
                // from before it got another size
                say("Page.screencastFrameAck", o("sessionId", a.optInt("sessionId")), null);
                say("Page.stopScreencast", null, null);
                cast();
                return;
            }
        }
        JSONObject m = a.optJSONObject("metadata");
        base = tower && m != null ? (float) m.optDouble("scrollOffsetY", 0) : 0;
        v.invalidate();
        // the next one when this one can be seen
        int k = a.optInt("sessionId");
        v.postOnAnimation(() -> say("Page.screencastFrameAck", o("sessionId", k), null));
    }
    public void onDraw(Canvas g) {
        int w = v.getWidth(), h = v.getHeight();
        g.save();
        g.translate(v.getScrollX(), v.getScrollY());
        if (shown != null && n != 0) {
            if (Math.abs(shown.getWidth() - w) < 4) g.drawBitmap(shown, 0, Math.round(base * ds), null); else g.drawBitmap(shown, null, new Rect(0, 0, w, h), soft);
        } else if (broken) sorry(g, w, h);
        g.restore();
        if (WebEngine.own && n != 0) place();
    }
    // where the page lies on the screen, if it is a window of its own: all of it and what can be seen, and whether something of ours is above it
    private final int[] spot = new int[2], inside = new int[2]; private final Rect part = new Rect(); private String put; private boolean covered, asking;
    void place() {
        if (!WebEngine.own || !ready) return;
        v.getLocationOnScreen(spot);
        v.getLocationInWindow(inside);
        boolean x = seen && v.isShown() && v.getGlobalVisibleRect(part);
        part.offset(spot[0] - inside[0], spot[1] - inside[1]);
        // a display that the app has made for itself lies on no screen: there are only pictures of the page there, a new one every now and then
        boolean aside = v.getDisplay() != null && v.getDisplay().getDisplayId() != 0, over = x && (aside || Wm.get().covers(v.getWindowToken(), part));
        // before it goes, its picture takes its place
        if (over && (aside || !covered)) { if (!asking) { asking = true; if (covered) v.postDelayed(this::still, 400); else still(); } } else if (!over) covered = false;
        put(x && !(over && covered));
    }
    private void put(boolean x) {
        String s = spot[0] + " " + spot[1] + " " + (spot[0] + v.getWidth()) + " " + (spot[1] + v.getHeight()) + " " + part.left + " " + part.top + " " + part.right + " " + part.bottom + " " + (x ? 1 : 0);
        if (s.equals(put)) return;
        put = s;
        WebEngine.tell("place " + n + " " + s);
    }
    private void still() {
        say("Page.captureScreenshot", o("format", "jpeg", "quality", 85), r -> {
            String[] g = r.optString("data").split(" ");
            if (g.length == 2) { shown = Bitmap.createBitmap(Math.min(4096, Integer.parseInt(g[0])), Math.min(8192, Integer.parseInt(g[1])), Bitmap.Config.ARGB_8888); WebEngine.into(n, shown); }
            asking = false; covered = true;
            v.invalidate();
            place();
        });
    }
    /** The page on paper, as the engine divides it */
    public android.print.PrintDocumentAdapter createPrintDocumentAdapter(String name) {
        return new android.print.PrintDocumentAdapter() {
            private android.print.PrintAttributes how; private int tries;
            @Override public void onStart() { printing = true; if (n == 0 && url != null && !broken) begin(); }
            @Override public void onFinish() { printing = false; look(false); }
            @Override public void onLayout(android.print.PrintAttributes was, android.print.PrintAttributes a, CancellationSignal c, LayoutResultCallback r, android.os.Bundle b) {
                if (c != null && c.isCanceled()) { r.onLayoutCancelled(); return; }
                how = a;
                r.onLayoutFinished(new android.print.PrintDocumentInfo.Builder(name).setContentType(android.print.PrintDocumentInfo.CONTENT_TYPE_DOCUMENT).setPageCount(android.print.PrintDocumentInfo.PAGE_COUNT_UNKNOWN).build(), !a.equals(was));
            }
            @Override public void onWrite(android.print.PageRange[] p, ParcelFileDescriptor to, CancellationSignal c, WriteResultCallback r) {
                // the engine may have gone meanwhile, and loads the page again
                if (n != 0 && how != null && (!ready || progress < 100) && !(c != null && c.isCanceled()) && tries++ < 60) { WebEngine.main.postDelayed(() -> onWrite(p, to, c, r), 250); return; }
                if (n == 0 || how == null) { r.onWriteFailed("no page"); return; }
                android.print.PrintAttributes.MediaSize s = how.getMediaSize(); android.print.PrintAttributes.Margins m = how.getMinMargins();
                // thousandths of an inch here, inches there
                say("Page.printToPDF", o("printBackground", true, "paperWidth", s.getWidthMils() / 1000., "paperHeight", s.getHeightMils() / 1000., "marginLeft", m.getLeftMils() / 1000., "marginTop", m.getTopMils() / 1000., "marginRight", m.getRightMils() / 1000., "marginBottom", m.getBottomMils() / 1000.), x -> {
                    byte[] d = android.util.Base64.decode(x.optString("data"), 0);
                    if (d.length == 0) { r.onWriteFailed(x.optString("error", "nothing")); return; }
                    try (java.io.OutputStream f = new java.io.FileOutputStream(to.getFileDescriptor())) { f.write(d); } catch (java.io.IOException e) { r.onWriteFailed(e.toString()); return; }
                    r.onWriteFinished(new android.print.PageRange[] { android.print.PageRange.ALL_PAGES });
                });
            }
        };
    }
    private final ViewTreeObserver.OnPreDrawListener before = () -> { place(); piece(); return true; };

    // ---- without an engine ----
    private final RectF button = new RectF();
    private void sorry(Canvas g, int w, int h) {
        Paint q = new Paint(1);
        float d = density(), x = w / 2f, y = h / 2f;
        boolean off = Setelan.web().equals("off"), out = url != null && url.startsWith("http");
        q.setTextSize(14 * d); q.setColor(0xff5b6b8a); q.setTextAlign(Paint.Align.CENTER);
        g.drawText(off ? tr("Web pages are turned off in the settings") : tr("Web pages can't be shown here"), x, y - 34 * d, q);
        q.setTextSize(12 * d);
        String t = !off && !out ? tr("This computer has no Chrome or Chromium") : url;
        if (t != null) { int k = q.breakText(t, true, w - 32 * d, null); g.drawText(k < t.length() ? t.substring(0, Math.max(0, k - 1)) + "…" : t, x, y - 12 * d, q); }
        button.setEmpty();
        if (!out) return;
        q.setTextSize(14 * d);
        String b = tr("Open in the computer's browser");
        float r = q.measureText(b) / 2 + 20 * d;
        button.set(x - r, y + 8 * d, x + r, y + 48 * d);
        q.setColor(0xff1f6feb);
        g.drawRoundRect(button, 20 * d, 20 * d, q);
        q.setColor(0xffffffff);
        g.drawText(b, x, y + 33 * d, q);
    }

    // ---- fingers and keys ----
    private boolean moving; private MotionEvent holding;
    public boolean onTouchEvent(MotionEvent e) {
        int a = e.getActionMasked();
        if (!ready) { if (broken && a == MotionEvent.ACTION_UP && button.contains(e.getX(), e.getY())) Sys.host("url " + url); return broken; }
        if (a == MotionEvent.ACTION_DOWN && !v.hasFocus()) v.requestFocus();
        if (a == MotionEvent.ACTION_MOVE) { if (moving) { if (holding != null) holding.recycle(); holding = MotionEvent.obtain(e); return true; } moving = true; }
        else if (holding != null) { MotionEvent h = holding; holding = null; finger(h, null); h.recycle(); }
        finger(e, a != MotionEvent.ACTION_MOVE ? null : r -> { moving = false; MotionEvent h = holding; holding = null; if (h != null) { onTouchEvent(h); h.recycle(); } });
        if (a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) moving = false;
        return true;
    }
    private void finger(MotionEvent e, WebEngine.Done d) {
        int a = e.getActionMasked();
        String t = a == 0 || a == 5 ? "touchStart" : a == 2 ? "touchMove" : a == 1 || a == 6 ? "touchEnd" : a == 3 ? "touchCancel" : null;
        if (t == null) return;
        JSONArray l = new JSONArray();
        if (a == 0 || a == 5 || a == 2) for (int i = 0; i < e.getPointerCount(); i++) l.put(o("x", (double) (e.getX(i) / ds), "y", (double) (e.getY(i) / ds - base), "id", e.getPointerId(i)));
        say("Input.dispatchTouchEvent", o("type", t, "touchPoints", l), d);
    }
    public boolean onGenericMotionEvent(MotionEvent e) {
        if (!ready || e.getActionMasked() != MotionEvent.ACTION_SCROLL) return p.super_onGenericMotionEvent(e);
        say("Input.dispatchMouseEvent", o("type", "mouseWheel", "x", (double) (e.getX() / ds), "y", (double) (e.getY() / ds - base), "deltaX", 0, "deltaY", (double) (-e.getAxisValue(MotionEvent.AXIS_VSCROLL) * 64)), null);
        return true;
    }
    /** Which kind of text the page wants now, null: none */
    private String field;
    private void field(String f) {
        if (Objects.equals(f, field)) return;
        field = f;
        InputMethodManager m = (InputMethodManager) v.getContext().getSystemService(Context.INPUT_METHOD_SERVICE);
        if (m == null) return;
        if (f != null) { if (!v.hasFocus()) v.requestFocus(); m.restartInput(v); m.showSoftInput(v, 0); } else { m.restartInput(v); m.hideSoftInputFromWindow(v.getWindowToken(), 0); }
    }
    public boolean onCheckIsTextEditor() { return field != null; }
    public InputConnection onCreateInputConnection(EditorInfo a) {
        if (field == null) return null;
        String[] f = field.split(" ");
        int t = 1;
        switch (f[0]) { case "multi": t = 1 | 0x20000 | 0x4000; break; case "password": t = 0xe1; break; case "email": t = 0xd1; break; case "url": t = 0x11; break; case "number": case "numeric": case "decimal": t = 2; break; case "tel": t = 3; break; default: t = 0xa1; }
        a.inputType = t;
        a.imeOptions = EditorInfo.IME_FLAG_NO_EXTRACT_UI | EditorInfo.IME_FLAG_NO_FULLSCREEN | (f[0].equals("multi") ? EditorInfo.IME_FLAG_NO_ENTER_ACTION : f.length > 1 && f[1].equals("next") ? EditorInfo.IME_ACTION_NEXT : EditorInfo.IME_ACTION_GO);
        return new BaseInputConnection(v, false) {
            private String half = "";
            // the page hears of both as from any keyboard for such a language
            public boolean commitText(CharSequence x, int k) { if (half.isEmpty()) type(x.toString()); else say("Input.insertText", o("text", x.toString()), null); half = ""; return true; }
            public boolean setComposingText(CharSequence x, int k) { half = x.toString(); say("Input.imeSetComposition", o("text", half, "selectionStart", half.length(), "selectionEnd", half.length()), null); return true; }
            public boolean finishComposingText() { if (!half.isEmpty()) say("Input.insertText", o("text", half), null); half = ""; return true; }
            public boolean deleteSurroundingText(int b, int z) { for (int i = 0; i < b; i++) press(KeyEvent.KEYCODE_DEL); for (int i = 0; i < z; i++) press(KeyEvent.KEYCODE_FORWARD_DEL); return true; }
            public boolean performEditorAction(int k) { press(k == EditorInfo.IME_ACTION_NEXT ? KeyEvent.KEYCODE_TAB : KeyEvent.KEYCODE_ENTER); return true; }
            public boolean sendKeyEvent(KeyEvent e) { v.dispatchKeyEvent(e); return true; }
        };
    }
    /** As if somebody had typed it: pages wait for keys, too. */
    private void type(String t) {
        if (t.isEmpty()) return;
        boolean plain = t.length() <= 64;
        for (int i = 0; plain && i < t.length(); i++) plain = t.charAt(i) >= 32 && t.charAt(i) < 127;
        if (!plain) { say("Input.insertText", o("text", t), null); return; }
        for (int i = 0; i < t.length(); i++) {
            char x = t.charAt(i), y = Character.toUpperCase(x);
            int k = y >= 'A' && y <= 'Z' || y >= '0' && y <= '9' || y == ' ' ? y : 0;
            String w = y >= 'A' && y <= 'Z' ? "Key" + y : y >= '0' && y <= '9' ? "Digit" + y : y == ' ' ? "Space" : null;
            say("Input.dispatchKeyEvent", o("type", "keyDown", "text", "" + x, "unmodifiedText", "" + x, "key", "" + x, "code", w, "windowsVirtualKeyCode", k), null);
            say("Input.dispatchKeyEvent", o("type", "keyUp", "key", "" + x, "code", w, "windowsVirtualKeyCode", k), null);
        }
    }
    private static final int[] KEYS = { KeyEvent.KEYCODE_DEL, 8, KeyEvent.KEYCODE_TAB, 9, KeyEvent.KEYCODE_ENTER, 13, KeyEvent.KEYCODE_NUMPAD_ENTER, 13, KeyEvent.KEYCODE_ESCAPE, 27, KeyEvent.KEYCODE_PAGE_UP, 33, KeyEvent.KEYCODE_PAGE_DOWN, 34, KeyEvent.KEYCODE_MOVE_END, 35, KeyEvent.KEYCODE_MOVE_HOME, 36, KeyEvent.KEYCODE_DPAD_LEFT, 37, KeyEvent.KEYCODE_DPAD_UP, 38, KeyEvent.KEYCODE_DPAD_RIGHT, 39, KeyEvent.KEYCODE_DPAD_DOWN, 40, KeyEvent.KEYCODE_FORWARD_DEL, 46 };
    private static final String[] NAMES = { "Backspace", "Tab", "Enter", "Enter", "Escape", "PageUp", "PageDown", "End", "Home", "ArrowLeft", "ArrowUp", "ArrowRight", "ArrowDown", "Delete" };
    private static int key(int k) { for (int i = 0; i < KEYS.length; i += 2) if (KEYS[i] == k) return i; return -1; }
    private void press(int k) { stroke(k, true, 0); stroke(k, false, 0); }
    private void stroke(int k, boolean on, int meta) {
        int i = key(k);
        if (i < 0) return;
        String e = NAMES[i / 2];
        int m = ((meta & KeyEvent.META_ALT_ON) != 0 ? 1 : 0) | ((meta & KeyEvent.META_CTRL_ON) != 0 ? 2 : 0) | ((meta & KeyEvent.META_SHIFT_ON) != 0 ? 8 : 0);
        say("Input.dispatchKeyEvent", o("type", on ? e.equals("Enter") ? "keyDown" : "rawKeyDown" : "keyUp", "key", e, "code", e, "windowsVirtualKeyCode", KEYS[i + 1], "modifiers", m, "text", on && e.equals("Enter") ? "\r" : null), null);
    }
    public boolean dispatchKeyEvent(KeyEvent e) { return p.super_dispatchKeyEvent(e); }
    public boolean onKeyDown(int k, KeyEvent e) {
        if (!ready || c != null && c.shouldOverrideKeyEvent(v, e)) return false;
        if (key(k) >= 0) { stroke(k, true, e.getMetaState()); return true; }
        int u = e.getUnicodeChar();
        if (u >= 32 && (e.getMetaState() & (KeyEvent.META_CTRL_ON | KeyEvent.META_ALT_ON)) == 0) { type(new String(Character.toChars(u & 0x7fffffff))); return true; }
        return false;
    }
    public boolean onKeyUp(int k, KeyEvent e) { if (!ready || key(k) < 0) return false; stroke(k, false, e.getMetaState()); return true; }
    public boolean onKeyMultiple(int k, int r, KeyEvent e) { if (!ready || e.getCharacters() == null) return false; type(e.getCharacters()); return true; }

    // ---- the view ----
    private int tall, all;
    /** It may be as high as its page, whatever its layout says: it lies in something that scrolls. */
    private boolean free;
    /** What every WebView can do from its beginning: be drawn, and take the keys */
    public void init(Map<String, Object> scripts, boolean secret) {
        v.setWillNotDraw(false);
        v.setFocusable(true);
        v.setFocusableInTouchMode(true);
        v.setClickable(true);
        v.setLongClickable(true);
        if (scripts != null) for (Map.Entry<String, Object> e : scripts.entrySet()) bridge.add(e.getKey(), e.getValue());
    }
    public WebViewProvider.ViewDelegate getViewDelegate() { return this; }
    public WebViewProvider.ScrollDelegate getScrollDelegate() { return this; }
    public void onAttachedToWindow() { look(false); v.getViewTreeObserver().addOnPreDrawListener(before); }
    public void onDetachedFromWindow() { v.getViewTreeObserver().removeOnPreDrawListener(before); look(true); if (WebEngine.own && ready) put(false); }
    public void onVisibilityChanged(View x, int k) { if (v != null) look(false); }
    public void onWindowVisibilityChanged(int k) { look(false); }
    public void onSizeChanged(int w, int h, int ow, int oh) { if (ready) { size(); cast(); } look(false); }
    public boolean setFrame(int l, int t, int r, int b) { return p.super_setFrame(l, t, r, b); }
    public void setLayoutParams(ViewGroup.LayoutParams l) { p.super_setLayoutParams(l); }
    public void onMeasure(int w, int h) {
        int k = View.MeasureSpec.getMode(h), y = View.MeasureSpec.getSize(h), x = View.MeasureSpec.getMode(w) == View.MeasureSpec.UNSPECIFIED ? v.getResources().getDisplayMetrics().widthPixels : View.MeasureSpec.getSize(w);
        ViewGroup.LayoutParams a = v.getLayoutParams();
        boolean wrap = a != null && a.height == -2;
        free = k == View.MeasureSpec.UNSPECIFIED;
        if (k == View.MeasureSpec.UNSPECIFIED || k == View.MeasureSpec.AT_MOST && wrap) { int q = Math.round(tall * ds); y = k == View.MeasureSpec.UNSPECIFIED ? q : Math.min(q, y); }
        p.setMeasuredDimension(x, y);
    }
    public boolean requestFocus(int d, Rect r) { return p.super_requestFocus(d, r); }
    public View findFocus(View x) { return x; }
    public Handler getHandler(Handler h) { return h; }
    public boolean performLongClick() { return v.getParent() != null && p.super_performLongClick(); }
    public boolean shouldDelayChildPressedState() { return true; }
    public void computeScroll() { }
    public int computeVerticalScrollRange() { return Math.max(v.getHeight(), Math.round(all * ds)); }
    public int computeVerticalScrollOffset() { return v.getScrollY(); }
    public int computeVerticalScrollExtent() { return v.getHeight(); }
    public int computeHorizontalScrollRange() { return v.getWidth(); }
    public int computeHorizontalScrollOffset() { return v.getScrollX(); }
    public void onScrollChanged(int x, int y, int ox, int oy) { }
    public int getContentHeight() { return all; }
    public int getContentWidth() { return cw; }
    public boolean pageDown(boolean end) { if (!ready) return false; evaluateJavaScript(end ? "scrollTo(0,document.documentElement.scrollHeight)" : "scrollBy(0,innerHeight*0.9)", null); return true; }
    public boolean pageUp(boolean top) { if (!ready) return false; evaluateJavaScript(top ? "scrollTo(0,0)" : "scrollBy(0,-innerHeight*0.9)", null); return true; }

    public WebSettings getSettings() { return s; }
    public String getUrl() { return url; }
    public String getOriginalUrl() { return first; }
    public String getTitle() { return title.isEmpty() && url != null ? url : title; }
    public int getProgress() { return want != null ? 0 : progress; }
    public float getScale() { return density(); }
    public WebView.HitTestResult getHitTestResult() { return new WebView.HitTestResult(); }
    public void setWebViewClient(WebViewClient x) { c = x; boolean a = overrides(x, WebViewClient.class, "shouldInterceptRequest"); if (ready && a != every) intercept(a); }
    public WebViewClient getWebViewClient() { return c; }
    public void setWebChromeClient(WebChromeClient x) { cc = x; }
    public WebChromeClient getWebChromeClient() { return cc; }
    public void setDownloadListener(DownloadListener x) { down = x; }
    public Looper getWebViewLooper() { return Looper.getMainLooper(); }
    public void insertVisualStateCallback(long id, WebView.VisualStateCallback r) { WebEngine.main.post(() -> r.onComplete(id)); }
    public void documentHasImages(Message m) { evaluateJavaScript("document.images.length", r -> { m.arg1 = r.equals("0") || r.equals("null") ? 0 : 1; m.sendToTarget(); }); }
    public void clearCache(boolean files) { if (ready) { say("Network.clearBrowserCache", null, null); } }
    public void onPause() { }
    public void onResume() { look(false); }
    public void destroy() { if (dead) return; dead = true; want = null; late.clear(); c = null; cc = null; seen = false; ready = false; WebEngine.shut(this); shown = null; bridge.end(); }
}
