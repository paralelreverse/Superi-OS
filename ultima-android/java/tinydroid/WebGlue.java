package tinydroid;

import android.net.Uri;
import android.webkit.WebView;
import java.lang.reflect.InvocationHandler;
import java.lang.reflect.Method;
import java.util.*;
import java.util.concurrent.Callable;
import org.json.JSONArray;
import org.json.JSONObject;
import static tinydroid.WebEngine.o;

/**
 * What apps can do with a WebView beyond android.webkit, through the library androidx.webkit. That library and the WebView of a device
 * are made at different times: they talk through objects whose methods are called by name, so that neither needs a class of the other.
 * Here is what apps cannot do without: objects in a page that send messages to the app and get answers (addWebMessageListener), and
 * scripts that run before any of the page's own (addDocumentStartJavaScript). The library hears that there is nothing else.
 */
public final class WebGlue {
    private static final String[] CAN = { "WEB_MESSAGE_LISTENER", "DOCUMENT_START_SCRIPT", "GET_WEB_VIEW_CLIENT", "GET_WEB_CHROME_CLIENT" };
    private interface Call { Object call(String name, Object[] a) throws Throwable; }
    /** An object for the library */
    private static InvocationHandler thing(Call c) {
        return (me, m, a) -> {
            if (m.getDeclaringClass() == Object.class) switch (m.getName()) { case "equals": return me == a[0]; case "hashCode": return System.identityHashCode(me); default: return "WebGlue"; }
            return m.getName().equals("getSupportedFeatures") ? CAN.clone() : c.call(m.getName(), a);
        };
    }
    private static Object no(String what) { throw new UnsupportedOperationException("not in Tinydroid: " + what); }
    /** An object of the library: it knows the method by its name and by the class that it belongs to. */
    private static void call(InvocationHandler h, String type, String name, Object... a) {
        try {
            for (Method m : Class.forName("org.chromium.support_lib_boundary." + type, false, h.getClass().getClassLoader()).getMethods()) if (m.getName().equals(name) && m.getParameterCount() == a.length) { h.invoke(null, m, a); return; }
        } catch (RuntimeException | Error e) { throw e; } catch (Throwable e) { throw new RuntimeException(e); }
    }
    public static InvocationHandler factory() { return thing((n, a) -> n.equals("createWebView") ? ((WebPage) ((WebView) a[0]).getWebViewProvider()).glue().me : no(n)); }

    // ---- one page ----
    private static final class Ear { int id; String name; String[] from; InvocationHandler to; }
    private static final class Start { String script, id; boolean gone; }
    private final WebPage page;
    private final ArrayList<Ear> ears = new ArrayList<>();
    private final ArrayList<Start> starts = new ArrayList<>();
    /** The answers go to an object in a page, and the app hears of the same one with every message. */
    private final HashMap<String, InvocationHandler> back = new HashMap<>();
    private int next;
    /** The name of the way out of the page: the first script of all takes it away, before the page can see it. The document that was there
     *  when the way was opened can see it, so whatever does not begin with the key is not from that script. */
    final String word = "m" + UUID.randomUUID().toString().replace("-", ""); private final String key = UUID.randomUUID().toString();
    /** The script that the page has got, and its number there */
    private String told, id; private boolean open;
    private final InvocationHandler me = thing(this::asked);
    WebGlue(WebPage p) { page = p; }
    private Object asked(String n, Object[] a) {
        switch (n) {
            case "addWebMessageListener": {
                for (Ear e : ears) if (e.name.equals(a[0])) throw new IllegalArgumentException("jsObjectName " + a[0] + " was already added.");
                Ear e = new Ear();
                e.id = ++next; e.name = (String) a[0]; e.from = rules(a[1]); e.to = (InvocationHandler) a[2];
                ears.add(e);
                if (page.speaks()) tell(false);
                return null;
            }
            case "removeWebMessageListener": if (ears.removeIf(e -> e.name.equals(a[0])) && page.speaks()) tell(false); return null;
            case "addDocumentStartJavaScript": {
                Start s = new Start();
                List<String> r = Arrays.asList(rules(a[1]));
                s.script = r.contains("*") ? (String) a[0] : "if((()=>{" + FROM + "return " + new JSONArray(r) + ".some(ok)})()){" + a[0] + "\n}";
                starts.add(s);
                if (page.speaks()) give(s);
                return thing((k, b) -> { if (!k.equals("remove")) return no(k); s.gone = true; starts.remove(s); if (s.id != null) take(s.id); return null; });
            }
            case "getWebViewClient": return page.getWebViewClient();
            case "getWebChromeClient": return page.getWebChromeClient();
        }
        return no(n);
    }
    private static String[] rules(Object a) { for (String r : (String[]) a) if (!r.equals("*") && !r.contains("://")) throw new IllegalArgumentException("allowedOriginRules " + r + " is invalid"); return (String[]) a; }
    /** Where a page comes from (O), and does a rule allow that: "*", or scheme://host:port, where the host may begin with "*." */
    private static final String FROM = "const L=location,O=L.protocol=='file:'?'file://':self.origin,G=/^([^:\\/?#]+):\\/\\/(\\[[^\\]]*\\]|[^:\\/]*)(?::(\\d+))?$/,D={http:'80',https:'443'},g=G.exec(O),"
        + "ok=r=>{if(r=='*')return true;const m=G.exec(r);if(!m||!g||m[1].toLowerCase()!=g[1])return false;const h=m[2].toLowerCase(),d=D[g[1]]||'';return(h.startsWith('*.')?g[2].endsWith(h.slice(1)):h==g[2])&&(m[3]||d)==(g[3]||d)};";
    private String script() {
        JSONArray l = new JSONArray();
        for (Ear e : ears) l.put(new JSONArray().put(e.id).put(e.name).put(new JSONArray(Arrays.asList(e.from))));
        return "(()=>{const n='" + word + "',K='" + key + " ',say=window[n];if(!say)return;delete window[n];" + FROM + "const top=window===window.top?1:0;for(const[i,k,R]of " + l + "){if(!R.some(ok))continue;const x=new EventTarget();let f=null;"
            + "x.addEventListener('message',e=>{if(f)f.call(x,e)});Object.defineProperties(x,{postMessage:{enumerable:true,value(d){if(typeof d!='string')throw new TypeError('Invalid type of payload');say(K+i+' '+top+' '+O+' '+d)}},"
            + "onmessage:{enumerable:true,get(){return f},set(v){f=typeof v=='function'?v:null}}});window[k]=x}})()";
    }
    private void take(String id) { page.say("Page.removeScriptToEvaluateOnNewDocument", o("identifier", id), null); }
    private void give(Start s) { page.say("Page.addScriptToEvaluateOnNewDocument", o("source", s.script), r -> { s.id = r.optString("identifier", null); if (s.gone && s.id != null) take(s.id); }); }
    /** From the next document on it is all there. `anew`: the page has just been made, and knows nothing. */
    void tell(boolean anew) {
        if (anew) { told = id = null; open = false; for (Start s : starts) give(s); }
        String s = ears.isEmpty() ? null : script();
        if (Objects.equals(s, told)) return;
        if (id != null) take(id);
        told = s;
        id = null;
        if (s == null) { open = false; page.say("Runtime.removeBinding", o("name", word), null); return; }
        page.say("Page.addScriptToEvaluateOnNewDocument", o("source", s), r -> { String i = r.optString("identifier", null); if (s.equals(told)) id = i; else if (i != null) take(i); });
        if (!open) { open = true; page.say("Runtime.addBinding", o("name", word), null); }
    }
    /** Another document: what was in the last one has gone. */
    void gone() { back.clear(); }
    /** A page has something to say: to whom, whether it is the page itself or a frame in it, where it comes from, and what. */
    void heard(String s, int context) {
        if (!s.startsWith(key + " ")) return;
        String[] k = s.substring(key.length() + 1).split(" ", 4);
        for (Ear e : new ArrayList<>(ears)) if (e.id == Integer.parseInt(k[0])) {
            String at = context + " " + e.id;
            InvocationHandler r = back.get(at);
            if (r == null) back.put(at, r = answer(context, e.name));
            call(e.to, "WebMessageListenerBoundaryInterface", "onPostMessage", page.v, thing((n, a) -> n.equals("getData") ? k[3] : n.equals("getPorts") ? new InvocationHandler[0] : no(n)), Uri.parse(k[2]), k[1].equals("1"), r);
            return;
        }
    }
    private InvocationHandler answer(int context, String name) {
        Object[] peer = new Object[1];
        return thing((n, a) -> {
            switch (n) {
                case "postMessage": page.say("Runtime.evaluate", o("contextId", context, "expression", "window[" + JSONObject.quote(name) + "].dispatchEvent(new MessageEvent('message',{data:" + JSONObject.quote((String) a[0]) + "}))"), null); return null;
                case "getOrCreatePeer": synchronized (peer) { if (peer[0] == null) peer[0] = ((Callable<?>) a[0]).call(); return peer[0]; }
            }
            return no(n);
        });
    }
}
