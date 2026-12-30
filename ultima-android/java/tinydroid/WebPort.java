package tinydroid;

import android.net.Uri;
import android.os.Handler;
import android.webkit.WebMessage;
import android.webkit.WebMessagePort;
import java.util.*;
import org.json.JSONArray;
import org.json.JSONObject;

/** One end of a channel (WebView.createWebMessageChannel). The app gives the other end to a page, and there it is a MessagePort. */
final class WebPort extends WebMessagePort {
    private final WebPage page; private final int id; private WebPort other;
    private WebMessageCallback to; private Handler at;
    /** Closed; given to the page; what has come while nobody listened */
    private boolean shut, given; private final ArrayDeque<WebMessage> wait = new ArrayDeque<>();
    private WebPort(WebPage p, int i) { page = p; id = i; }
    static WebMessagePort[] pair(WebPage p, int i) { WebPort a = new WebPort(p, i), b = new WebPort(p, i); a.other = b; b.other = a; return new WebMessagePort[] { a, b }; }

    private void check() { if (shut || given) throw new IllegalStateException("Port is already closed or transferred"); }
    public void postMessage(WebMessage m) { check(); if (other.given) page.beside("globalThis.tinydroid_ports[" + id + "].postMessage(" + JSONObject.quote(text(m)) + ")"); else if (!other.shut) other.hear(m); }
    public void close() { if (given) throw new IllegalStateException("Port is already transferred"); if (shut) return; shut = true; page.ports.remove(id); if (other.given) page.beside("globalThis.tinydroid_ports[" + id + "].close()"); }
    public void setWebMessageCallback(WebMessageCallback c) { setWebMessageCallback(c, null); }
    public void setWebMessageCallback(WebMessageCallback c, Handler h) { check(); synchronized (wait) { to = c; at = h == null ? WebEngine.main : h; while (to != null && !wait.isEmpty()) hear(wait.poll()); } }
    void hear(WebMessage m) { synchronized (wait) { WebMessageCallback c = to; if (c == null) wait.add(m); else at.post(() -> { if (!shut) c.onMessage(this, m); }); } }
    private static String text(WebMessage m) { return m.getData() == null ? "" : m.getData(); }

    /** A message for the page itself, with the ends of channels that it gets */
    static void send(WebPage p, WebMessage m, Uri to) {
        JSONArray ids = new JSONArray();
        ArrayList<WebPort> l = new ArrayList<>();
        if (m.getPorts() != null) for (WebMessagePort x : m.getPorts()) { WebPort w = (WebPort) x; w.check(); w.given = true; l.add(w); ids.put(w.id); p.ports.put(w.id, w.other); }
        String o = to == null || to.toString().isEmpty() ? "*" : to.toString();
        p.beside("(()=>{const T=globalThis.tinydroid_ports||(globalThis.tinydroid_ports={}),o=" + JSONObject.quote(o) + ";if(o!='*'&&o!=location.origin)return;const P=" + ids + ".map(i=>{const c=new MessageChannel();T[i]=c.port1;"
            + "c.port1.onmessage=e=>tinydroid_say('p'+i+' '+e.data);return c.port2});window.dispatchEvent(new MessageEvent('message',{data:" + JSONObject.quote(text(m)) + ",origin:'',ports:P}))})()");
        for (WebPort w : l) while (!w.wait.isEmpty()) w.other.postMessage(w.wait.poll());
    }
}
