// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.accessibilityservice.*;
import android.app.UiAutomation;
import android.content.pm.ParceledListSlice;
import android.graphics.Rect;
import android.graphics.Region;
import android.os.*;
import android.view.*;
import android.view.accessibility.*;
import java.util.ArrayList;
import java.util.List;

/**
 * Accessibility for whoever looks at the screen of the app from outside: tests, by way of UiAutomation. There are no services for people with
 * disabilities here, so as long as no test asks, every app hears that it is off, and it costs nothing.
 */
public abstract class Access extends IAccessibilityManager.Stub {
    static Access get() { return (Access) Services.get("accessibility"); }
    /** A window that can be asked about what is in it */
    private static class Eye { int id; IWindow w; IAccessibilityInteractionConnection c; String pkg; }
    private final ArrayList<Eye> eyes = new ArrayList<>();
    private final ArrayList<IAccessibilityManagerClient> clients = new ArrayList<>();
    private int ids;
    /** The one that looks, and what it wants to know */
    private IAccessibilityServiceClient who;
    private AccessibilityServiceInfo info;
    private static final int CONNECTION = 1;

    private int state() { return who == null ? 0 : AccessibilityManager.STATE_FLAG_ACCESSIBILITY_ENABLED | ((info.flags & AccessibilityServiceInfo.FLAG_REQUEST_TOUCH_EXPLORATION_MODE) != 0 ? AccessibilityManager.STATE_FLAG_TOUCH_EXPLORATION_ENABLED : 0); }
    private int types() { return who == null ? 0 : info.eventTypes; }
    public synchronized long addClient(IAccessibilityManagerClient c, int user) { clients.add(c); return (long) state() << 32 | types() & 0xffffffffL; }
    private void tell() { for (IAccessibilityManagerClient c : new ArrayList<>(clients)) try { c.setState(state()); c.setRelevantEventTypes(types()); } catch (RemoteException e) { } }
    public long getRecommendedTimeoutMillis() { return 0; }
    public int addAccessibilityInteractionConnection(IWindow w, IBinder leash, IAccessibilityInteractionConnection c, String pkg, int user) {
        synchronized (eyes) { Eye e = new Eye(); e.id = ++ids; e.w = w; e.c = c; e.pkg = pkg; eyes.add(e); eyes.notifyAll(); return e.id; }
    }
    public void removeAccessibilityInteractionConnection(IWindow w) { synchronized (eyes) { eyes.removeIf(e -> e.w.asBinder() == w.asBinder()); } }
    private Eye eye(int id) {
        synchronized (eyes) {
            // a window opens its eyes when it hears that somebody looks: whoever asks right after that waits a little
            if (id == AccessibilityWindowInfo.ACTIVE_WINDOW_ID) for (long end = SystemClock.uptimeMillis() + 1000; ; ) {
                Wm.Win f = Wm.get().focus;
                if (f != null) for (Eye e : eyes) if (e.w.asBinder() == f.client.asBinder()) return e;
                long left = end - SystemClock.uptimeMillis();
                if (left <= 0 || Looper.myLooper() == Looper.getMainLooper()) return null;
                try { eyes.wait(left); } catch (InterruptedException e) { return null; }
            }
            for (Eye e : eyes) if (e.id == id) return e;
            return null;
        }
    }
    public IBinder getWindowToken(int id, int user) { Eye e = eye(id); return e == null ? null : e.w.asBinder(); }
    public void sendAccessibilityEvent(AccessibilityEvent e, int user) {
        IAccessibilityServiceClient c = who;
        // (an event says what stands in a view)
        if (c == null || (types() & e.getEventType()) == 0 || Sys.robot() != null) return;
        AccessibilityEvent x = AccessibilityEvent.obtain(e);
        x.setConnectionId(CONNECTION); x.setSealed(true);
        try { c.onAccessibilityEvent(x, true); } catch (RemoteException y) { }
    }
    /** Windows have come, gone or changed places. */
    void moved(int id, int how) { if (who != null) sendAccessibilityEvent(AccessibilityEvent.obtainWindowsChangedEvent(id, how), 0); }
    public void interrupt(int user) { try { if (who != null) who.onInterrupt(); } catch (RemoteException e) { } }

    public void registerUiTestAutomationService(IBinder owner, IAccessibilityServiceClient c, AccessibilityServiceInfo i, int flags) {
        if (who != null) throw new IllegalStateException("UiAutomationService " + c + "already registered!");
        info = i; who = c;
        tell();
        Link l = Sys.implement(Link.class);
        l.all = this;
        try { c.init(l, CONNECTION, new Binder()); } catch (RemoteException e) { }
    }
    public void unregisterUiTestAutomationService(IAccessibilityServiceClient c) { if (who == null) return; who = null; info = null; tell(); }

    List<AccessibilityWindowInfo> windows() {
        ArrayList<AccessibilityWindowInfo> l = new ArrayList<>();
        ArrayList<Wm.Win> s = Wm.get().sorted();
        for (int i = 0; i < s.size(); i++) { AccessibilityWindowInfo w = window(s.get(i), s.size() - i); if (w != null) l.add(w); }
        return l;
    }
    private AccessibilityWindowInfo window(Wm.Win w, int layer) {
        Eye e = null;
        synchronized (eyes) { for (Eye x : eyes) if (x.w.asBinder() == w.client.asBinder()) e = x; }
        if (e == null || !w.shown()) return null;
        AccessibilityWindowInfo i = AccessibilityWindowInfo.obtain();
        i.setType(w.a.type < 2000 ? AccessibilityWindowInfo.TYPE_APPLICATION : AccessibilityWindowInfo.TYPE_SYSTEM);
        i.setId(e.id); i.setConnectionId(CONNECTION); i.setLayer(layer); i.setDisplayId(0); i.setTitle(w.a.accessibilityTitle != null ? w.a.accessibilityTitle : w.a.getTitle());
        i.setFocused(w == Wm.get().focus); i.setActive(w == Wm.get().focus);
        i.setRegionInScreen(new Region(w.frame));
        if (w.a.accessibilityIdOfAnchor != AccessibilityNodeInfo.UNDEFINED_NODE_ID) i.setAnchorId(w.a.accessibilityIdOfAnchor);
        return i;
    }

    /** The views of the window that has the focus, the way `uiautomator dump` writes them. Not for the thread that draws. */
    static String dump(boolean few) throws java.io.IOException {
        UiAutomation u = new UiAutomation(Looper.getMainLooper(), Sys.implement(Probe.Hand.class));
        u.connect(UiAutomation.FLAG_DONT_SUPPRESS_ACCESSIBILITY_SERVICES);
        try {
            AccessibilityServiceInfo i = u.getServiceInfo();
            i.flags = i.flags & ~AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS | AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS | (few ? 0 : AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS);
            u.setServiceInfo(i);
            // an app that draws its views itself begins to describe them when somebody looks, and that takes it some pictures: what is there after a moment of silence counts
            try { u.waitForIdle(250, 3000); } catch (java.util.concurrent.TimeoutException e) { }
            AccessibilityNodeInfo n = null;
            for (int k = 0; n == null && k < 20; k++) { n = u.getRootInActiveWindow(); if (n == null) SystemClock.sleep(100); }
            if (n == null) throw new java.io.IOException("null root node returned by UiTestAutomationBridge.");
            org.xmlpull.v1.XmlSerializer x = android.util.Xml.newSerializer();
            java.io.StringWriter w = new java.io.StringWriter();
            int[] d = Sys.display();
            x.setOutput(w);
            x.startDocument("UTF-8", true);
            x.startTag("", "hierarchy");
            x.attribute("", "rotation", Integer.toString(d[4]));
            node(x, n, 0, new Rect(0, 0, d[0], d[1]));
            x.endTag("", "hierarchy");
            x.endDocument();
            return w.toString();
        } finally { u.disconnect(); }
    }
    private static String safe(CharSequence c) {
        if (c == null) return "";
        StringBuilder b = new StringBuilder();
        // what XML cannot hold
        for (int i = 0; i < c.length(); i++) { char k = c.charAt(i); b.append(k < 32 && k != 9 && k != 10 && k != 13 || k >= 0xfdd0 && k <= 0xfddf || k >= 0xfffe || Character.isSurrogate(k) ? '.' : k); }
        return b.toString();
    }
    private static void node(org.xmlpull.v1.XmlSerializer x, AccessibilityNodeInfo n, int at, Rect screen) throws java.io.IOException {
        x.startTag("", "node");
        String[] s = { "text", safe(n.getText()), "resource-id", safe(n.getViewIdResourceName()), "class", safe(n.getClassName()), "package", safe(n.getPackageName()), "content-desc", safe(n.getContentDescription()) };
        boolean[] b = { n.isCheckable(), n.isChecked(), n.isClickable(), n.isEnabled(), n.isFocusable(), n.isFocused(), n.isScrollable(), n.isLongClickable(), n.isPassword(), n.isSelected() };
        String[] f = { "checkable", "checked", "clickable", "enabled", "focusable", "focused", "scrollable", "long-clickable", "password", "selected" };
        x.attribute("", "index", Integer.toString(at));
        for (int i = 0; i < s.length; i += 2) x.attribute("", s[i], s[i + 1]);
        for (int i = 0; i < f.length; i++) x.attribute("", f[i], Boolean.toString(b[i]));
        Rect r = new Rect();
        n.getBoundsInScreen(r);
        if (!r.intersect(screen)) r.setEmpty();
        x.attribute("", "bounds", r.toShortString());
        for (int i = 0, c = n.getChildCount(); i < c; i++) { AccessibilityNodeInfo k = n.getChild(i); if (k == null) continue; if (k.isVisibleToUser()) node(x, k, i, screen); k.recycle(); }
        x.endTag("", "node");
    }

    /** What a test can ask: each question goes on to the window that it is about. */
    public abstract static class Link extends IAccessibilityServiceConnection.Stub {
        Access all;
        /** The window that a question or an action is about */
        private Eye eye(int id) { Probe.robot(); return all.eye(id); }
        private int flags() { AccessibilityServiceInfo i = all.info; int f = 0; if (i == null) return f; if ((i.flags & AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS) != 0) f |= AccessibilityNodeInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS; if ((i.flags & AccessibilityServiceInfo.FLAG_REPORT_VIEW_IDS) != 0) f |= AccessibilityNodeInfo.FLAG_REPORT_VIEW_IDS; return f; }
        private String[] pkg(Eye e) { return new String[] { e.pkg }; }
        private static int pid() { return android.os.Process.myPid(); }
        public AccessibilityServiceInfo getServiceInfo() { return all.info; }
        public void setServiceInfo(AccessibilityServiceInfo i) { all.info = i; all.tell(); }
        public AccessibilityWindowInfo.WindowListSparseArray getWindows() { Probe.robot(); AccessibilityWindowInfo.WindowListSparseArray a = new AccessibilityWindowInfo.WindowListSparseArray(); a.put(0, all.windows()); return a; }
        public AccessibilityWindowInfo getWindow(int id) { Probe.robot(); for (AccessibilityWindowInfo w : all.windows()) if (w.getId() == id || id == AccessibilityWindowInfo.ACTIVE_WINDOW_ID && w.isActive()) return w; return null; }
        public int getWindowIdForLeashToken(IBinder t) { return AccessibilityWindowInfo.UNDEFINED_WINDOW_ID; }
        public String[] findAccessibilityNodeInfoByAccessibilityId(int win, long node, int id, IAccessibilityInteractionConnectionCallback cb, int fl, long tid, Bundle args) throws RemoteException {
            Eye e = eye(win); if (e == null) return null;
            e.c.findAccessibilityNodeInfoByAccessibilityId(node, null, id, cb, flags() | fl, pid(), tid, null, args); return pkg(e);
        }
        public String[] findAccessibilityNodeInfosByText(int win, long node, String text, int id, IAccessibilityInteractionConnectionCallback cb, long tid) throws RemoteException {
            Eye e = eye(win); if (e == null) return null;
            e.c.findAccessibilityNodeInfosByText(node, text, null, id, cb, flags(), pid(), tid, null); return pkg(e);
        }
        public String[] findAccessibilityNodeInfosByViewId(int win, long node, String view, int id, IAccessibilityInteractionConnectionCallback cb, long tid) throws RemoteException {
            Eye e = eye(win); if (e == null) return null;
            e.c.findAccessibilityNodeInfosByViewId(node, view, null, id, cb, flags(), pid(), tid, null); return pkg(e);
        }
        public String[] findFocus(int win, long node, int type, int id, IAccessibilityInteractionConnectionCallback cb, long tid) throws RemoteException {
            Eye e = eye(win == AccessibilityWindowInfo.ANY_WINDOW_ID ? AccessibilityWindowInfo.ACTIVE_WINDOW_ID : win); if (e == null) return null;
            e.c.findFocus(node, type, null, id, cb, flags(), pid(), tid, null); return pkg(e);
        }
        public String[] focusSearch(int win, long node, int dir, int id, IAccessibilityInteractionConnectionCallback cb, long tid) throws RemoteException {
            Eye e = eye(win); if (e == null) return null;
            e.c.focusSearch(node, dir, null, id, cb, flags(), pid(), tid, null); return pkg(e);
        }
        public boolean performAccessibilityAction(int win, long node, int action, Bundle args, int id, IAccessibilityInteractionConnectionCallback cb, long tid) throws RemoteException {
            Eye e = eye(win); if (e == null) return false;
            e.c.performAccessibilityAction(node, action, args, id, cb, flags(), pid(), tid); return true;
        }
        public boolean performGlobalAction(int a) {
            Probe.robot();
            int k = a == AccessibilityService.GLOBAL_ACTION_BACK ? KeyEvent.KEYCODE_BACK : a == AccessibilityService.GLOBAL_ACTION_HOME ? KeyEvent.KEYCODE_HOME : 0;
            if (k == 0) return false;
            Handler h = new Handler(Looper.getMainLooper());
            for (int i = 0; i < 2; i++) { int n = i; h.post(() -> { long t = SystemClock.uptimeMillis(); Wm.input(n, 0, 0, t, t * 1000000, k, 0); }); }
            return true;
        }
        public float getMagnificationScale(int d) { return 1; }
        public Region getMagnificationRegion(int d) { return new Region(); }
    }
}
