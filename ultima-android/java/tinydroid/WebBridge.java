package tinydroid;

import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;
import android.util.SparseArray;
import android.webkit.JavascriptInterface;
import java.lang.reflect.*;
import java.util.*;
import org.json.*;

/**
 * Objects of the app that a page can call (addJavascriptInterface). A page waits for the answer, and the only thing in every engine
 * that waits is prompt(): so calls are one, with a word in front that no page can guess.
 */
final class WebBridge {
    private final WebPage page;
    private final LinkedHashMap<String, Object> all = new LinkedHashMap<>();
    private final SparseArray<Object> given = new SparseArray<>();
    private int next;
    private final String word = "tinydroid:" + UUID.randomUUID() + ":";
    /** The script that the page has got, and its number there */
    String told; private String id;
    WebBridge(WebPage p) { page = p; }
    void add(String name, Object x) { if (name == null) return; if (x == null) all.remove(name); else all.put(name, x); }

    /** From the next document on they are there. */
    void tell() {
        String s = all.isEmpty() ? null : script();
        if (Objects.equals(s, told)) return;
        if (id != null && told != null) page.say("Page.removeScriptToEvaluateOnNewDocument", WebEngine.o("identifier", id), null);
        told = s;
        id = null;
        if (s != null) page.say("Page.addScriptToEvaluateOnNewDocument", WebEngine.o("source", s), r -> id = r.optString("identifier", null));
    }
    /** The browser takes the focus away for each prompt() and gives it back, and the page would hear of both once its own work is done: first what has the focus, then the
     *  window, and the other way round. A page that calls the app whenever it gets the focus would do so for ever. Not one of those events is news, so nobody gets them. */
    private static final String STILL = "const D=document,T=setTimeout,C=clearTimeout;let k=0,g=0,z=0;for(const t of['blur','focus','focusin','focusout'])addEventListener(t,e=>{if(!k&&!g||!e.isTrusted)return;if(e.target===window&&!--k){g=1;T(()=>{g=0},0)}e.stopImmediatePropagation()},true);"
        + "const P=(a,b)=>{if(D.hasFocus())k+=2;const r=p(a,b);C(z);z=T(()=>{k=0},500);return r};";
    private String script() {
        StringBuilder b = new StringBuilder("(()=>{const w=" + JSONObject.quote(word) + ",p=window.prompt.bind(window),S=JSON.stringify,J=JSON.parse,A=Array.from;" + STILL
            + "const f=(o,m)=>function(){const r=P(w+o+'.'+m,S(A(arguments,x=>x===undefined?null:x)));if(!r)return;const a=J(r);if('e'in a)throw new Error(a.e);if('o'in a)return O(a.o,a.m);return a.v};"
            + "const O=(o,m)=>{const x={};for(const n of m)Object.defineProperty(x,n,{value:f(o,n),enumerable:true});return x};");
        for (Map.Entry<String, Object> e : all.entrySet()) b.append("window[").append(JSONObject.quote(e.getKey())).append("]=O(").append(JSONObject.quote(e.getKey())).append(',').append(names(e.getValue())).append(");");
        return b.append("})()").toString();
    }
    /** What a page may call: what is marked for it, and in old apps everything */
    private static boolean open(Method m) { return Modifier.isPublic(m.getModifiers()) && (m.isAnnotationPresent(JavascriptInterface.class) || Pm.get().app.applicationInfo.targetSdkVersion < 17 && m.getDeclaringClass() != Object.class); }
    private static final WeakHashMap<Class<?>, Method[]> known = new WeakHashMap<>();
    private static synchronized Method[] methods(Class<?> k) {
        Method[] r = known.get(k);
        if (r != null) return r;
        ArrayList<Method> l = new ArrayList<>();
        for (Method m : k.getMethods()) if (open(m)) { m.setAccessible(true); l.add(m); }
        known.put(k, r = l.toArray(new Method[0]));
        return r;
    }
    private static JSONArray names(Object x) { TreeSet<String> s = new TreeSet<>(); for (Method m : methods(x.getClass())) s.add(m.getName()); return new JSONArray(s); }

    // ---- calls ----
    private Handler h;
    /** On a phone all of this happens on a thread of its own, and apps rely on that: they wait there for the main thread. */
    synchronized void run(Runnable r) { if (h == null) { HandlerThread t = new HandlerThread("JavaBridge"); t.start(); h = new Handler(t.getLooper()); } h.post(r); }
    synchronized void end() { if (h != null) h.getLooper().quitSafely(); h = null; }
    /** Is this prompt a call? Then it gets its answer from here. */
    boolean asks(String m, String args) {
        if (!m.startsWith(word)) return false;
        String[] k = m.substring(word.length()).split("\\.", 2);
        Object x;
        synchronized (given) { x = all.get(k[0]); if (x == null && k[0].matches("#\\d+")) x = given.get(Integer.parseInt(k[0].substring(1))); }
        Object o = x;
        run(() -> { String r = o == null || k.length < 2 ? "{\"e\":\"gone\"}" : call(o, k[1], args); page.say("Page.handleJavaScriptDialog", WebEngine.o("accept", true, "promptText", r), null); });
        return true;
    }
    private String call(Object x, String name, String args) {
        try {
            JSONArray a = new JSONArray(args);
            for (Method m : methods(x.getClass())) {
                Class<?>[] t = m.getParameterTypes();
                if (!m.getName().equals(name) || t.length != a.length()) continue;
                Object[] v = new Object[t.length];
                for (int i = 0; i < v.length; i++) v[i] = from(a.get(i), t[i]);
                Object r = m.invoke(x, v);
                if (m.getReturnType() == void.class) return "{}";
                if (r == null || r instanceof String || r instanceof Number || r instanceof Boolean) return "{\"v\":" + json(r) + "}";
                if (r instanceof Character) return "{\"v\":" + (int) (Character) r + "}";
                if (r.getClass().isArray()) { JSONArray l = new JSONArray(); for (int i = 0; i < Array.getLength(r); i++) l.put(Array.get(r, i)); return "{\"v\":" + json(l) + "}"; }
                int n;
                synchronized (given) { given.put(n = ++next, r); }
                return "{\"o\":\"#" + n + "\",\"m\":" + names(r) + "}";
            }
            return "{\"e\":\"Method not found\"}";
        } catch (InvocationTargetException e) { Log.w("tinydroid", "JavascriptInterface " + name, e.getCause()); return "{\"e\":\"Java exception was raised during method invocation\"}"; }
        catch (JSONException | ReflectiveOperationException | RuntimeException e) { Log.w("tinydroid", "JavascriptInterface " + name, e); return "{\"e\":\"Java exception was raised during method invocation\"}"; }
    }
    private static Object from(Object j, Class<?> t) {
        boolean none = j == null || j == JSONObject.NULL;
        if (t == String.class) return none ? null : j instanceof JSONObject || j instanceof JSONArray ? "undefined" : j instanceof Number ? json(j) : j.toString();
        if (t == boolean.class) return j instanceof Boolean ? j : (Object) false;
        Number n = j instanceof Number ? (Number) j : (Number) 0;
        if (t == int.class) return n.intValue();
        if (t == long.class) return n.longValue();
        if (t == double.class) return n.doubleValue();
        if (t == float.class) return n.floatValue();
        if (t == short.class) return n.shortValue();
        if (t == byte.class) return n.byteValue();
        if (t == char.class) return (char) n.intValue();
        if (t.isArray() && j instanceof JSONArray) { JSONArray l = (JSONArray) j; Object r = Array.newInstance(t.getComponentType(), l.length()); for (int i = 0; i < l.length(); i++) Array.set(r, i, from(l.opt(i), t.getComponentType())); return r; }
        return null;
    }

    // ---- JSON as Chrome writes it: apps take it apart by hand ----
    static String json(Object x) { StringBuilder b = new StringBuilder(); json(b, x); return b.toString(); }
    private static void json(StringBuilder b, Object x) {
        if (x == null || x == JSONObject.NULL) b.append("null");
        else if (x instanceof JSONArray) { b.append('['); JSONArray l = (JSONArray) x; for (int i = 0; i < l.length(); i++) { if (i > 0) b.append(','); json(b, l.opt(i)); } b.append(']'); }
        else if (x instanceof JSONObject) { b.append('{'); JSONObject o = (JSONObject) x; boolean f = true; for (Iterator<String> i = o.keys(); i.hasNext(); ) { String k = i.next(); if (!f) b.append(','); f = false; json(b, k); b.append(':'); json(b, o.opt(k)); } b.append('}'); }
        else if (x instanceof Double || x instanceof Float) { double d = ((Number) x).doubleValue(); if (Double.isNaN(d) || Double.isInfinite(d)) b.append("null"); else if (d == Math.rint(d) && Math.abs(d) < 1e15) b.append((long) d); else b.append(d); }
        else if (x instanceof Number || x instanceof Boolean) b.append(x);
        else {
            String s = x.toString();
            b.append('"');
            for (int i = 0; i < s.length(); i++) {
                char c = s.charAt(i);
                switch (c) { case '"': b.append("\\\""); break; case '\\': b.append("\\\\"); break; case '\n': b.append("\\n"); break; case '\r': b.append("\\r"); break; case '\t': b.append("\\t"); break; case '\b': b.append("\\b"); break; case '\f': b.append("\\f"); break;
                    default: if (c < 32 || c == '<' || c == 0x2028 || c == 0x2029) b.append(String.format("\\u%04X", (int) c)); else b.append(c); }
            }
            b.append('"');
        }
    }
}
