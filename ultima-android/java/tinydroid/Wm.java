package tinydroid;

import android.graphics.Point;
import android.graphics.Rect;
import android.graphics.Region;
import android.os.*;
import android.util.Log;
import android.util.MergedConfiguration;
import android.view.*;
import java.util.ArrayList;

import static tinydroid.Sys.tr;

/** Window manager: a list of windows, front last, in one process. */
public abstract class Wm extends IWindowManager.Stub {
    private static Wm me;
    static Wm get() { if (me == null) me = Sys.implement(Wm.class); return me; }

    static class Win {
        IWindow client; Id id; WindowManager.LayoutParams a; Win parent; InputChannel in; SurfaceControl sc; final Rect frame = new Rect(); final android.graphics.Point told = new android.graphics.Point(); int reqW, reqH, vis = View.GONE, order, rank; boolean drawn; Splash splash; InsetsState wants; IBinder app; /* the display of the app that it lies on, if not on the screen */ Boards.Board on;
        boolean shown() { return sc != null && vis == View.VISIBLE && (parent == null || parent.shown()); }
        int z() { return parent == null ? rank * 100 : parent.z() + sub(a.type); }
    }
    /** What a window is called by others: transitions of views ask whether two of them are in the same one. */
    static class Id extends IWindowId.Stub {
        private final Win w;
        private final RemoteCallbackList<IWindowFocusObserver> who = new RemoteCallbackList<>();
        Id(Win w) { this.w = w; }
        public void registerFocusObserver(IWindowFocusObserver o) { who.register(o); }
        public void unregisterFocusObserver(IWindowFocusObserver o) { who.unregister(o); }
        public boolean isFocused() { return get().focus == w; }
        void tell(boolean has) {
            for (int k = who.beginBroadcast() - 1; k >= 0; k--) try { if (has) who.getBroadcastItem(k).focusGained(this); else who.getBroadcastItem(k).focusLost(this); } catch (RemoteException e) { }
            who.finishBroadcast();
        }
    }
    final ArrayList<Win> wins = new ArrayList<>();
    int orders;
    Win focus, touch;
    Session session;
    final SurfaceSession ss = new SurfaceSession();
    boolean barHidden;
    int imeHeight;

    static int layer(int t) {
        if (t < 1000) return 2;
        switch (t) {
            case WindowManager.LayoutParams.TYPE_WALLPAPER: return 1;
            case WindowManager.LayoutParams.TYPE_PHONE: return 3;
            case WindowManager.LayoutParams.TYPE_TOAST: return 7;
            case WindowManager.LayoutParams.TYPE_PRIORITY_PHONE: return 8;
            case WindowManager.LayoutParams.TYPE_SYSTEM_ALERT: return 9;
            case WindowManager.LayoutParams.TYPE_APPLICATION_OVERLAY: return 11;
            case WindowManager.LayoutParams.TYPE_INPUT_METHOD: return 13;
            case WindowManager.LayoutParams.TYPE_STATUS_BAR: return 15;
            default: return 10;
        }
    }
    static int sub(int t) { switch (t) { case 1001: return -2; case 1004: return -1; case 1002: return 2; case 1005: return 3; default: return 1; } }
    /** Height of the status bar; the bar itself is drawn by the compositor. */
    static int barHeight() { return Box.ON ? 0 : 24 * Sys.display()[2] / 160; }
    Rect screen() { int[] d = Sys.display(); return new Rect(0, 0, d[0], d[1]); }
    private Rect screen(Win w) { return w == null || w.on == null ? screen() : w.on.all(); }
    void bars() { Sys.host(barHidden ? "bar 0" : "bar 1"); }

    InsetsState insets(Win w) {
        InsetsState s = new InsetsState();
        Rect d = screen(w);
        s.setDisplayFrame(d);
        if (w != null && w.on != null) return s;
        InsetsSource b = s.getSource(InsetsState.ITYPE_STATUS_BAR);
        b.setFrame(0, 0, d.right, barHeight());
        b.setVisible(!barHidden);
        InsetsSource n = s.getSource(InsetsState.ITYPE_NAVIGATION_BAR);
        n.setFrame(0, d.bottom, d.right, d.bottom);
        n.setVisible(true);
        InsetsSource t = s.getSource(InsetsState.ITYPE_TOP_TAPPABLE_ELEMENT);
        t.setFrame(0, 0, d.right, barHeight());
        t.setVisible(!barHidden);
        if (imeHeight > 0) { InsetsSource i = s.getSource(InsetsState.ITYPE_IME); i.setFrame(0, d.bottom - imeHeight, d.right, d.bottom); i.setVisible(true); }
        return s;
    }
    void layout(Win w) {
        WindowManager.LayoutParams a = w.a;
        Rect d = screen(w), p = new Rect(d);
        int fit = w.on != null ? 0 : a.getFitInsetsTypes();
        if ((fit & WindowInsets.Type.statusBars()) != 0 && !barHidden) p.top += barHeight();
        if ((fit & WindowInsets.Type.ime()) != 0) p.bottom -= imeHeight;
        if (w.parent != null && (a.flags & WindowManager.LayoutParams.FLAG_LAYOUT_IN_SCREEN) == 0) p.set(w.parent.frame);
        int pw = p.width(), ph = p.height();
        int W = a.width == -1 ? pw : a.width == -2 ? w.reqW : a.width, H = a.height == -1 ? ph : a.height == -2 ? w.reqH : a.height;
        boolean free = (a.flags & WindowManager.LayoutParams.FLAG_LAYOUT_NO_LIMITS) != 0;
        if (!free) { W = Math.min(W, a.width == -2 && w.parent != null ? d.width() : Math.max(pw, 0)); H = Math.min(H, w.parent != null ? d.height() : Math.max(ph, 0)); }
        Gravity.apply(a.gravity, W, H, p, (int) (a.x + a.horizontalMargin * pw), (int) (a.y + a.verticalMargin * ph), w.frame);
        if (!free) Gravity.applyDisplay(a.gravity, d, w.frame);
    }
    private void place(Win w) {
        try (SurfaceControl.Transaction t = new SurfaceControl.Transaction()) {
            if (w.sc != null) {
                t.setLayer(w.sc, w.z()).setPosition(w.sc, w.frame.left, w.frame.top).setBufferSize(w.sc, w.frame.width(), w.frame.height()).setAlpha(w.sc, w.a.alpha).setSecure(w.sc, (w.a.flags & WindowManager.LayoutParams.FLAG_SECURE) != 0);
                if (w.vis == View.VISIBLE && (w.parent == null || w.parent.vis == View.VISIBLE)) t.show(w.sc); else t.hide(w.sc);
            }
            dim(t);
            t.apply();
        }
    }
    private SurfaceControl dimmer; private boolean dimmed;
    /** What lies behind the topmost window that wants it gets darker. */
    private void dim(SurfaceControl.Transaction t) {
        Win w = null;
        for (Win x : wins) if (x.shown() && (x.a.flags & WindowManager.LayoutParams.FLAG_DIM_BEHIND) != 0 && (w == null || x.z() > w.z())) w = x;
        if (w != null) {
            if (dimmer == null) dimmer = new SurfaceControl.Builder(ss).setName("dim").setColorLayer().build();
            Rect d = screen();
            t.setLayer(dimmer, w.z() - 1).setPosition(dimmer, 0, 0).setBufferSize(dimmer, d.width(), d.height()).setAlpha(dimmer, w.a.dimAmount).setColor(dimmer, new float[] { 0, 0, 0 }).show(dimmer);
        } else if (dimmed) t.hide(dimmer);
        dimmed = w != null;
    }
    Win of(IWindow c) { return of(c.asBinder()); }
    Win of(IBinder t) { for (Win w : wins) if (w.client.asBinder() == t) return w; for (Win w : Boards.wins) if (w.client.asBinder() == t) return w; return null; }

    /** Which of two windows lies further back, neither being part of another one. */
    private static int compare(Win x, Win y) {
        int a = layer(x.a.type), b = layer(y.a.type);
        if (a != b) return a - b;
        if (a == 2) {
            int i = Atm.get().level(x.a.token), j = Atm.get().level(y.a.token);
            if (i != j) return Integer.compare(i, j);
            // an activity's own window stays below the dialogs it has opened, even earlier ones
            boolean p = x.a.type == WindowManager.LayoutParams.TYPE_BASE_APPLICATION, q = y.a.type == WindowManager.LayoutParams.TYPE_BASE_APPLICATION;
            if (p != q) return p ? -1 : 1;
        }
        return x.order - y.order;
    }
    /** Pages that are windows of the computer have to know when something of ours lies above them. */
    static Runnable web;
    /** Is there a window above this one that covers a part of `r`? */
    boolean covers(IBinder t, Rect r) { Win me = of(t); if (me == null) return false; for (Win w : wins) if (w != me && w.shown() && w.z() > me.z() && Rect.intersects(w.frame, r)) return true; return false; }
    void restack() {
        ArrayList<Win> l = new ArrayList<>();
        for (Win w : wins) if (w.parent == null) l.add(w);
        l.sort(Wm::compare);
        boolean moved = false;
        for (int i = 0; i < l.size(); i++) { Win w = l.get(i); if (w.rank != i + 1) { w.rank = i + 1; moved |= w.sc != null; } }
        if (!moved) return;
        try (SurfaceControl.Transaction t = new SurfaceControl.Transaction()) {
            for (Win w : wins) if (w.sc != null) t.setLayer(w.sc, w.z());
            dim(t);
            t.apply();
        }
    }

    static final int NF = WindowManager.LayoutParams.FLAG_NOT_FOCUSABLE;
    ArrayList<Win> sorted() { ArrayList<Win> l = new ArrayList<>(wins); l.sort((x, y) -> y.z() - x.z()); return l; }
    /** The window in front that fills the screen has the status bar in hand, and no other: it is heard when it hides it with a WindowInsetsController. The bar has no surface of its own. */
    private Win holder;
    private final InsetsSourceControl bar = new InsetsSourceControl(InsetsState.ITYPE_STATUS_BAR, null, new Point());
    private void hand() {
        Win top = null, old = holder;
        for (Win w : wins) if (w.a.type < 1000 && w.a.width == -1 && w.a.height == -1 && w.shown() && (top == null || w.z() > top.z())) top = w;
        if (top == null || top == old) return;
        holder = top;
        try {
            if (old != null && wins.contains(old)) old.client.insetsControlChanged(insets(old), new InsetsSourceControl[0]);
            top.client.insetsControlChanged(insets(top), new InsetsSourceControl[] { bar });
        } catch (RemoteException e) { }
    }
    void refocus() {
        hand();
        if (web != null) new Handler(Looper.getMainLooper()).post(web);
        Win best = null;
        for (Win w : sorted()) if (w.shown() && (w.a.flags & NF) == 0 && w.a.type != WindowManager.LayoutParams.TYPE_TOAST) { best = w; break; }
        if (best == focus) return;
        Win old = focus;
        focus = best;
        // (a window that loses the focus knows by itself that the pointer is free again)
        captured = false;
        try {
            // (each of these may wait for the queue of that window, and somebody else may give the focus away meanwhile)
            if (old != null && focus != old && wins.contains(old)) old.client.windowFocusChanged(false, fingers);
            if (best != null && focus == best) { best.client.windowFocusChanged(true, fingers); unaware = true; new Handler(Looper.getMainLooper()).post(() -> unaware = false); appearance(best); }
        } catch (RemoteException e) { }
        if (old != null && old.id != null) old.id.tell(false);
        if (best != null && best.id != null) best.id.tell(true);
    }
    /** The window in front wants the pointer for itself alone (View.requestPointerCapture) */
    private boolean captured;
    void capture(IBinder window, boolean on) {
        Win w = of(window);
        if (w == null || w != focus || captured == on) return;
        captured = on;
        try { w.client.dispatchPointerCaptureChanged(on); } catch (RemoteException e) { }
    }
    /** Something that is dragged: until the finger goes up it is no longer a touch for any window */
    static class Drag { final IBinder token = new Binder(); SurfaceControl sc; float cx, cy, x, y; android.content.ClipData data; Win over; final ArrayList<Win> told = new ArrayList<>(); boolean dropped; }
    Drag drag;
    IBinder drag(Win w, SurfaceControl s, float x, float y, float cx, float cy, android.content.ClipData data) {
        // without a finger there is nobody who could let go of it
        if (w == null || drag != null || touch == null) return null;
        Drag g = new Drag();
        g.sc = s; g.cx = cx; g.cy = cy; g.data = data; g.x = x + w.frame.left; g.y = y + w.frame.top;
        // the finger belongs to what is dragged now. (The view may still be busy with the event that began it)
        Win t = touch;
        { tell(-1); touch = null; long now = SystemClock.uptimeMillis(); new Handler(Looper.getMainLooper()).post(() -> { if (wins.contains(t)) motion(t, MotionEvent.ACTION_CANCEL, g.x, g.y, now, now); }); }
        drag = g;
        shadow(g);
        for (Win k : new ArrayList<>(wins)) if (k.shown() && k.in != null) { g.told.add(k); say(k, DragEvent.ACTION_DRAG_STARTED, g, false); }
        return g.token;
    }
    private void shadow(Drag g) { if (g.sc == null) return; try (SurfaceControl.Transaction t = new SurfaceControl.Transaction()) { t.setLayer(g.sc, 1000000).setPosition(g.sc, g.x - g.cx, g.y - g.cy).setAlpha(g.sc, 0.7071f).show(g.sc).apply(); } }
    private void say(Win w, int what, Drag g, boolean ok) {
        boolean bare = what == DragEvent.ACTION_DRAG_EXITED || what == DragEvent.ACTION_DRAG_ENDED, drop = what == DragEvent.ACTION_DROP;
        try { w.client.dispatchDragEvent(DragEvent.obtain(what, bare ? 0 : g.x - w.frame.left, bare ? 0 : g.y - w.frame.top, null, bare || g.data == null ? null : g.data.getDescription(), drop ? g.data : null, null, ok)); } catch (RemoteException e) { }
    }
    /** Where the finger goes that drags */
    private void draw(int action, float x, float y) {
        Drag g = drag;
        if (g.dropped) return;
        if (action == MotionEvent.ACTION_CANCEL) { dragged(false); return; }
        g.x = x; g.y = y;
        shadow(g);
        Win t = null;
        for (Win w : sorted()) if (w.shown() && w.in != null && (w.a.flags & WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE) == 0 && w.frame.contains((int) x, (int) y)) { t = w; break; }
        // one that has come since then hears first that there is something
        if (t != null && !g.told.contains(t)) { g.told.add(t); say(t, DragEvent.ACTION_DRAG_STARTED, g, false); }
        if (g.over != t && g.over != null) say(g.over, DragEvent.ACTION_DRAG_EXITED, g, false);
        g.over = t;
        if (t != null) say(t, DragEvent.ACTION_DRAG_LOCATION, g, false);
        if (action != MotionEvent.ACTION_UP) return;
        if (t == null) { dragged(false); return; }
        g.dropped = true;
        say(t, DragEvent.ACTION_DROP, g, false);
        new Handler(Looper.getMainLooper()).postDelayed(() -> { if (drag == g) dragged(false); }, 5000);
    }
    void dragged(boolean ok) {
        Drag g = drag;
        if (g == null) return;
        drag = null;
        for (Win w : g.told) if (wins.contains(w)) say(w, DragEvent.ACTION_DRAG_ENDED, g, ok);
        if (g.sc != null) try (SurfaceControl.Transaction t = new SurfaceControl.Transaction()) { t.remove(g.sc).apply(); }
    }
    /** Dark or light status bar icons. */
    void appearance(Win w) {
        if (w.a.type >= 1000 || w.frame.top > 0) return;
        int v = w.a.systemUiVisibility | w.a.subtreeSystemUiVisibility;
        boolean light = (v & View.SYSTEM_UI_FLAG_LIGHT_STATUS_BAR) != 0 || (w.a.insetsFlags.appearance & WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS) != 0;
        Sys.host("bar " + (barHidden ? 0 : light ? 2 : 1));
    }
    private boolean wish;
    /** A game has the whole screen for itself, whether it knows how to ask for it or not. */
    void game() { hideBar(wish); }
    void hideBar(boolean h) {
        wish = h;
        h |= Setelan.playing;
        if (h == barHidden) return;
        barHidden = h;
        for (Win w : new ArrayList<>(wins)) changed(w);
        if (focus != null) appearance(focus); else Sys.host("bar " + (h ? 0 : 1));
    }
    /** How whoever sits before the device holds it, in quarters of a turn. It counts where the app does not mind. */
    static int user;
    /** From the window of the computer, from adb. Without a number: lying if it stands, and the other way round. */
    static void user(String s) {
        int was = user, r = s.isEmpty() ? Sys.display()[4] & 1 ^ 1 : Integer.parseInt(s) & 3;
        user = r;
        Atm.get().follow();
        if (s.isEmpty() && Sys.display()[4] != r) { user = was; Sys.host("toast 3000 " + (r == 1 ? tr("This app only works in portrait") : tr("This app only works in landscape"))); return; }
        Setelan.held(r);
    }
    /** The window of the desktop has another size: width, height, dpi. (ProtOS) */
    static void resized(String s) {
        String[] v = s.split(" ");
        Sys.resize(Integer.parseInt(v[0]), Integer.parseInt(v[1]), Integer.parseInt(v[2]));
        Atm.get().resized();
    }
    private static IBinder owner(Win w) { while (w.parent != null) w = w.parent; return w.a.token; }
    /** The device is held another way. The windows of this activity get their new places, or without one those that belong to none. */
    void turned(IBinder t) {
        android.content.res.Configuration c = Boot.config();
        for (Win w : new ArrayList<>(wins)) {
            IBinder o = owner(w);
            if (t == null ? Atm.get().level(o) != Integer.MAX_VALUE : o != t) continue;
            // the picture comes when they have drawn themselves (finishDrawing)
            moved(w, w.shown() && t != null, c);
        }
    }
    /** The place that a window lies on has another size now. */
    void moved(Win w, boolean draws, android.content.res.Configuration c) {
        layout(w); place(w);
        int b = w.on != null || w.frame.top > 0 ? 0 : barHeight();
        try { w.client.resized(w.frame, new Rect(0, barHidden ? 0 : b, 0, 0), new Rect(), new Rect(0, b, 0, 0), draws, new MergedConfiguration(c, c), w.frame, true, false, w.on == null ? 0 : w.on.id, new DisplayCutout.ParcelableWrapper()); } catch (RemoteException e) { }
    }
    /** It keeps its place, but nothing to draw on. */
    static void bare(Win w) { if (w.sc != null) try (SurfaceControl.Transaction t = new SurfaceControl.Transaction()) { t.hide(w.sc); t.remove(w.sc); t.apply(); } w.sc = null; }
    private final ArrayList<IRotationWatcher> watchers = new ArrayList<>();
    public int watchRotation(IRotationWatcher w, int d) { watchers.add(w); return getDefaultDisplayRotation(); }
    public void removeRotationWatcher(IRotationWatcher w) { for (int i = watchers.size() - 1; i >= 0; i--) if (watchers.get(i).asBinder() == w.asBinder()) watchers.remove(i); }
    public int getDefaultDisplayRotation() { return Sys.display()[4]; }
    void changed(Win w) {
        layout(w); place(w);
        try { w.client.insetsChanged(insets(w)); } catch (RemoteException e) { }
    }
    void ime(int h) { if (h == imeHeight) return; imeHeight = h; for (Win w : new ArrayList<>(wins)) changed(w); }
    void focusApp(IBinder t) { }
    void appVisible(IBinder t, boolean v) { for (Win w : new ArrayList<>(wins)) if (w.a.token == t) try { w.client.dispatchAppVisibility(v); } catch (RemoteException e) { } }

    // ---- input ----
    static final MotionEvent.PointerProperties[] pp = { new MotionEvent.PointerProperties() };
    static final MotionEvent.PointerCoords[] pc = { new MotionEvent.PointerCoords() };
    /** Every pointer and key event of the machine comes through here. Called by the runtime. */
    static void input(int action, float x, float y, long down, long at, int key, int meta) {
        Wm w = get();
        // `at` is in ns, `down` as an app is told
        long time = at / 1000000;
        if (key != 0) { int k = w.shortcut(action, key, meta); if (k != key) meta &= ~KeyEvent.META_META_MASK; if (k == KeyEvent.KEYCODE_HOME) home(action); else w.key(action, k, down, time, meta); return; }
        if (w.drag != null && action != 0) { w.draw(action, x, y); return; }
        if (action == 0 && w.wheels) w.lift.run();
        if (action != 2) w.tell(-1);
        if (action == 0) { w.lt = at; w.lx = x; w.ly = y; w.touch = w.hit((int) x, (int) y); if (android.os.SystemProperties.getBoolean("debug.touch", false)) for (Win i : w.sorted()) Log.i("tinydroid", (i == w.touch ? "touch -> " : "         ") + i.a.getTitle() + " " + i.frame + " type " + i.a.type + " flags " + Integer.toHexString(i.a.flags) + (i.shown() ? "" : " hidden")); }
        Win t = w.touch;
        if (t == null) return;
        if (action == 2) { w.move(t, x, y, down, at); return; }
        w.motion(t, action, x, y, down, time);
        if (action == 1 || action == 3) w.touch = null;
    }

    // ---- moves of a finger. They come when the mouse says so, and pictures when the monitor does. As on a phone they wait until the app begins with a picture,
    // which then hears all of them at once, and the last one says where the finger was at just the moment that the picture shows. So things under a finger
    // move evenly, even if an app does not begin with all of its pictures in time. ----
    /** The window that they are for, how many there are, when each was (ns) and where on the screen, when the finger came down, whether the window knows that there are some */
    private Win moved; private int moves; private final long[] mt = new long[32]; private final float[] mx = new float[32], my = new float[32]; private long mdown; private boolean told;
    /** The last one that the app has heard of */
    private long lt; private float lx, ly;
    private void move(Win t, float x, float y, long down, long at) {
        if (t != moved || moves == mt.length) tell(-1);
        moved = t; mdown = down;
        mt[moves] = at; mx[moves] = x; my[moves++] = y;
        if (told) return;
        told = true;
        // most answer by asking for them when the next picture begins, some at once
        if (!Sys.moves(t.in, InputDevice.SOURCE_TOUCHSCREEN)) { told = false; moves = 0; }
    }
    /** A window asks for its moves: those until the moment that its next picture shows, or all there are (-1). Called by the runtime. */
    static boolean moves(long channel, long frame) { Wm w = me; return w != null && w.moves > 0 && Sys.channel(w.moved.in) == channel && w.tell(frame); }
    private boolean tell(long frame) {
        int n = moves, k = n;
        if (n == 0) return false;
        float x = 0, y = 0;
        boolean between = false;
        if (frame >= 0) {
            for (k = 0; k < n && mt[k] <= frame; ) k++;
            if (k < n) {
                long a = k > 0 ? mt[k - 1] : lt;
                float ax = k > 0 ? mx[k - 1] : lx, ay = k > 0 ? my[k - 1] : ly, f = (float) (frame - a) / (mt[k] - a);
                // nobody knows where it was before that: then there is nothing to wait for
                if (frame <= a) k = n; else { x = ax + (mx[k] - ax) * f; y = ay + (my[k] - ay) * f; between = true; }
            }
        }
        MotionEvent e = null;
        for (int i = 0; i < k || i == k && between; i++) {
            if (i < k) { lt = mt[i]; lx = mx[i]; ly = my[i]; } else { lt = frame; lx = x; ly = y; }
            finger(lx, ly, 1);
            if (e == null) e = MotionEvent.obtain(mdown, lt / 1000000, 2, 1, pp, pc, 0, 0, 1f, 1f, 1, 0, InputDevice.SOURCE_TOUCHSCREEN, 0); else e.addBatch(lt / 1000000, pc, 0);
        }
        moves = n - k;
        System.arraycopy(mt, k, mt, 0, moves); System.arraycopy(mx, k, mx, 0, moves); System.arraycopy(my, k, my, 0, moves);
        if (moves == 0) told = false;
        e.offsetLocation(-moved.frame.left, -moved.frame.top);
        if (!Sys.send(moved.in, e)) e.recycle();
        return true;
    }

    // ---- the wheel of a mouse is a finger that drags. It does not jump from notch to notch: it follows, and slows down where it is to go. ----
    private boolean wheels, rolls; private float wx, wy, tox, toy, slow; private long wat, wdown;
    private Handler hand;
    private final Runnable lift = () -> { if (!wheels) return; wheels = false; input(1, wx, wy, wdown, System.nanoTime(), 0, 0); };
    private final Runnable roll = this::roll;
    /** "x y dx dy notch": where the mouse is and how far to go; notch 0: small steps, from something that is smooth itself. Called by the runtime. */
    static void wheel(String s) {
        String[] v = s.split(" ");
        float x = Float.parseFloat(v[0]), y = Float.parseFloat(v[1]), dx = Float.parseFloat(v[2]), dy = Float.parseFloat(v[3]);
        Wm w = get();
        long now = System.nanoTime();
        if (!w.wheels) {
            // there is a finger already
            if (w.touch != null) return;
            input(0, x, y, now / 1000000, now, 0, 0);
            if (w.touch == null) return;
            w.wheels = true;
            w.wx = w.tox = x; w.wy = w.toy = y; w.wdown = now / 1000000;
            // so far a finger goes before anything moves: that is not to be missing
            float slop = 8 * Sys.display()[2] / 160f + 1;
            dx += Math.signum(dx) * slop; dy += Math.signum(dy) * slop;
        }
        w.tox += dx; w.toy += dy;
        w.slow = v[4].equals("0") ? 12e6f : 45e6f;
        if (w.hand == null) w.hand = new Handler(Looper.getMainLooper());
        w.hand.removeCallbacks(w.lift);
        if (!w.rolls) { w.wat = now; w.next(); }
    }
    private void next() { rolls = true; Choreographer.getInstance().postCallback(Choreographer.CALLBACK_INPUT, roll, null); }
    private void roll() {
        rolls = false;
        if (!wheels || touch == null) { wheels = false; return; }
        long t = Choreographer.getInstance().getFrameTimeNanos();
        float k = t <= wat ? 0 : 1 - (float) Math.exp((wat - t) / slow);
        wat = Math.max(t, wat);
        wx += (tox - wx) * k; wy += (toy - wy) * k;
        boolean there = Math.abs(tox - wx) < 0.5f && Math.abs(toy - wy) < 0.5f;
        if (there) { wx = tox; wy = toy; }
        // (the picture may have begun before the finger came down)
        motion(touch, 2, wx, wy, wdown, wat / 1000000);
        // the next notch goes on with the same finger if it comes soon
        if (there) hand.postDelayed(lift, 120); else next();
    }
    private static void finger(float x, float y, float pressure) {
        pp[0].id = 0; pp[0].toolType = MotionEvent.TOOL_TYPE_FINGER;
        pc[0].clear(); pc[0].x = x; pc[0].y = y; pc[0].pressure = pressure; pc[0].size = 0.05f; pc[0].touchMajor = pc[0].touchMinor = 20;
    }
    private void motion(Win t, int action, float x, float y, long down, long time) {
        finger(x, y, action == 1 ? 0 : 1);
        MotionEvent e = MotionEvent.obtain(down, time, action, 1, pp, pc, 0, 0, 1f, 1f, 1, 0, InputDevice.SOURCE_TOUCHSCREEN, 0);
        e.offsetLocation(-t.frame.left, -t.frame.top);
        if (!Sys.send(t.in, e)) e.recycle();
    }
    private Win hit(int x, int y) {
        for (Win w : sorted()) {
            int f = w.a.flags;
            if (!w.shown() || w.in == null) continue;
            boolean in = w.frame.contains(x, y);
            if ((f & WindowManager.LayoutParams.FLAG_NOT_TOUCHABLE) != 0) continue;
            if (in || (f & (NF | WindowManager.LayoutParams.FLAG_NOT_TOUCH_MODAL)) == 0) return w;
            if ((f & WindowManager.LayoutParams.FLAG_WATCH_OUTSIDE_TOUCH) != 0) { long now = SystemClock.uptimeMillis(); motion(w, MotionEvent.ACTION_OUTSIDE, x, y, now, now); }
        }
        return null;
    }
    private static void home(int action) { if (action != 1) return; if (Pm.get().home()) Atm.get().home(); else Atm.get().leave("home"); }
    /** With the key Meta held down, Enter goes home and Backspace goes back; the key comes up as what it went down. */
    private int shortcut, shortcutFor;
    private int shortcut(int action, int key, int meta) {
        if (action == KeyEvent.ACTION_DOWN && (meta & KeyEvent.META_META_ON) != 0 && (key == KeyEvent.KEYCODE_ENTER || key == KeyEvent.KEYCODE_DEL)) { shortcutFor = key; return shortcut = key == KeyEvent.KEYCODE_ENTER ? KeyEvent.KEYCODE_HOME : KeyEvent.KEYCODE_BACK; }
        if (action != KeyEvent.ACTION_UP || key != shortcutFor) return key;
        shortcutFor = 0;
        return shortcut;
    }
    /** What keys stand for that went down and that no window wanted: a key pad without Num Lock is arrows. */
    private android.util.SparseArray<KeyCharacterMap.FallbackAction> other;
    /** No window wanted this key. Called by the runtime. */
    static void refused(KeyEvent e) {
        if ((e.getFlags() & KeyEvent.FLAG_FALLBACK) != 0) return;
        Wm w = get();
        int k = e.getKeyCode();
        KeyCharacterMap.FallbackAction f;
        if (e.getAction() == KeyEvent.ACTION_DOWN && e.getRepeatCount() == 0) {
            f = e.getKeyCharacterMap().getFallbackAction(k, e.getMetaState());
            if (f != null) { if (w.other == null) w.other = new android.util.SparseArray<>(); w.other.put(k, f); }
        } else {
            f = w.other == null ? null : w.other.get(k);
            if (f != null && e.getAction() == KeyEvent.ACTION_UP) w.other.remove(k);
        }
        if (f == null) return;
        if (f.keyCode == KeyEvent.KEYCODE_HOME) { home(e.getAction()); return; }
        if (w.focus != null) Sys.send(w.focus.in, KeyEvent.obtain(e.getDownTime(), e.getEventTime(), e.getAction(), f.keyCode, e.getRepeatCount(), f.metaState, e.getDeviceId(), e.getScanCode(), e.getFlags() | KeyEvent.FLAG_FALLBACK, e.getSource(), e.getDisplayId(), null));
    }
    /** The strokes that write a text, for the class of keyboards: up or down, the key, what is held with it. Called by the runtime. */
    static KeyEvent[] strokes(int[] v, int device) {
        long now = SystemClock.uptimeMillis();
        KeyEvent[] r = new KeyEvent[v.length / 3];
        for (int i = 0; i < r.length; i++) r[i] = new KeyEvent(now, now, v[i * 3], v[i * 3 + 1], 0, v[i * 3 + 2], device, 0, 0, InputDevice.SOURCE_KEYBOARD);
        return r;
    }
    /** Keys that are held down: since when, and how often they came again */
    private final android.util.SparseArray<long[]> held = new android.util.SparseArray<>();
    /** So long a key is down at least in a game: many only look what is down when they draw, and would miss a short one. */
    private static final int SEEN = 50;
    private void key(int action, int key, long down, long time, int meta) {
        long[] h = held.get(key);
        if (action == 1 && Setelan.playing && h != null && key != KeyEvent.KEYCODE_BACK && time - h[0] < SEEN) { new Handler(Looper.getMainLooper()).postDelayed(() -> key(1, key, down, h[0] + SEEN, meta), h[0] + SEEN - time); return; }
        press(action, key, down, time, meta);
    }
    /** Keys wait for the window of the activity in front, as on a phone: one that has just begun has none yet, and what lies below must not get them. */
    private final java.util.ArrayDeque<Runnable> early = new java.util.ArrayDeque<>();
    private long since;
    /** The window with the focus has not heard of it yet. */
    private boolean unaware;
    private boolean coming() {
        if (unaware) return true;
        Atm.Act t = Atm.get().top();
        if (t == null) return false;
        if (focus == null) return true;
        IBinder o = owner(focus);
        return focus.a.type < 2000 && o != t.token && Atm.get().level(o) < Atm.get().level(t.token);
    }
    private final Runnable turn = this::late;
    private void late() {
        while (!early.isEmpty()) {
            if (coming() && SystemClock.uptimeMillis() < since + 5000) { new Handler(Looper.getMainLooper()).postDelayed(turn, 20); return; }
            early.poll().run();
        }
    }
    private void press(int action, int key, long down, long time, int meta) {
        if (early.isEmpty() && !coming()) { pressed(action, key, down, time, meta); return; }
        if (early.isEmpty()) { since = SystemClock.uptimeMillis(); new Handler(Looper.getMainLooper()).postDelayed(turn, 20); }
        early.add(() -> pressed(action, key, down, time, meta));
    }
    private void pressed(int action, int key, long down, long time, int meta) {
        long[] h = held.get(key);
        if (action == 0) { if (h == null) held.put(key, h = new long[] { down, 0 }); else h[1]++; } else held.remove(key);
        if (h != null) down = h[0];
        if (focus == null) { if (key == KeyEvent.KEYCODE_BACK && action == 1) Atm.get().backFallback(); return; }
        KeyEvent e = new KeyEvent(down, time, action, key, action == 0 ? (int) h[1] : 0, meta, KeyCharacterMap.VIRTUAL_KEYBOARD, 0, KeyEvent.FLAG_FROM_SYSTEM, InputDevice.SOURCE_KEYBOARD);
        Sys.send(focus.in, e);
    }
    /** An event that somebody has made: a test. It goes where one from the machine would, as it is. Mode 0: nobody waits for what comes of it. */
    boolean inject(InputEvent e, int mode) {
        Handler h = new Handler(Looper.getMainLooper());
        if (h.getLooper().isCurrentThread()) return pass(e);
        if (mode == 0) { InputEvent c = e.copy(); h.post(() -> pass(c)); return true; }
        boolean[] r = { false };
        java.util.concurrent.CountDownLatch l = new java.util.concurrent.CountDownLatch(1);
        h.post(() -> { try { r[0] = pass(e); } finally { l.countDown(); } });
        try { if (!l.await(30, java.util.concurrent.TimeUnit.SECONDS)) return false; } catch (InterruptedException x) { return false; }
        return r[0];
    }
    private boolean pass(InputEvent e) {
        if (e instanceof KeyEvent) {
            KeyEvent k = (KeyEvent) e;
            int c = shortcut(k.getAction(), k.getKeyCode(), k.getMetaState());
            if (c == KeyEvent.KEYCODE_HOME) return true;
            if (focus == null) return false;
            int meta = c == k.getKeyCode() ? k.getMetaState() : k.getMetaState() & ~KeyEvent.META_META_MASK;
            // whatever it says of itself, it comes from no real keyboard
            return Sys.send(focus.in, KeyEvent.obtain(k.getDownTime(), k.getEventTime(), k.getAction(), c, k.getRepeatCount(), meta, KeyCharacterMap.VIRTUAL_KEYBOARD, k.getScanCode(), k.getFlags(), k.getSource(), k.getDisplayId(), k.getCharacters()));
        }
        MotionEvent m = (MotionEvent) e;
        int a = m.getActionMasked();
        if (!m.isFromSource(InputDevice.SOURCE_CLASS_POINTER)) return focus != null && Sys.send(focus.in, e.copy());
        if (drag != null && a != MotionEvent.ACTION_DOWN) { draw(a, m.getX(), m.getY()); return true; }
        Win t = touch;
        // a finger stays with the window that it came down on; without one it is about the window below it
        if (a == MotionEvent.ACTION_DOWN || t == null) t = hit((int) m.getX(), (int) m.getY());
        if (a == MotionEvent.ACTION_DOWN) touch = t;
        if (a == MotionEvent.ACTION_UP || a == MotionEvent.ACTION_CANCEL) touch = null;
        if (t == null) return false;
        MotionEvent c = MotionEvent.obtain(m);
        c.offsetLocation(-t.frame.left, -t.frame.top);
        return Sys.send(t.in, c);
    }
    public boolean injectInputAfterTransactionsApplied(InputEvent e, int mode) { if (Probe.now != null) Probe.robot(); return inject(e, mode); }
    /** Does whoever sits there use fingers, or keys? What has the focus is only shown for the latter. */
    boolean fingers = true;
    public void setInTouchMode(boolean on) { fingers = on; }
    private boolean frozen;
    public void freezeRotation(int r) { frozen = true; int k = r < 0 ? Sys.display()[4] : r; new Handler(Looper.getMainLooper()).post(() -> { user = k; Atm.get().follow(); }); }
    public void thawRotation() { frozen = false; }
    public boolean isRotationFrozen() { return frozen; }
    /** Text typed on the host's keyboard. */
    static void type(String s) {
        Wm w = get();
        if (Misc.Ime.commit(s)) return;
        if (w.focus != null) Sys.send(w.focus.in, new KeyEvent(SystemClock.uptimeMillis(), s, KeyCharacterMap.VIRTUAL_KEYBOARD, 0));
    }

    /** The host's input method works on this; "" when it has given up or begins. Its list of words opens beside the caret, so the host hears where that is. */
    static void compose(String s) { Misc.Ime.compose(s); new Handler(Looper.getMainLooper()).post(Wm::caret); }
    private static void caret() {
        Win w = get().focus;
        if (w == null) return;
        for (View r : WindowManagerGlobal.getInstance().getWindowViews()) {
            View v = r.hasWindowFocus() ? r.findFocus() : null;
            if (v == null) continue;
            Rect f = new Rect(); int[] at = new int[2];
            // for a field with text that is the line where the caret stands
            v.getFocusedRect(f); v.getLocationOnScreen(at);
            // which is where the letters begin, on whichever side
            Sys.host("caret " + (at[0] + f.left - v.getScrollX()) + " " + (at[1] + f.top - v.getScrollY()) + " " + (at[0] + f.right - v.getScrollX()) + " " + (at[1] + f.bottom - v.getScrollY()));
            return;
        }
    }

    // ---- IWindowManager ----
    public IWindowSession openSession(IWindowSessionCallback cb) { if (session == null) { session = Sys.implement(Session.class); session.wm = this; } return session; }
    public float getAnimationScale(int w) { return 1f; }
    public float[] getAnimationScales() { return new float[] { 1f, 1f, 1f }; }
    public float getCurrentAnimatorScale() { return 1f; }
    public void getInitialDisplaySize(int d, Point p) { int[] s = Sys.display(); p.set(s[0], s[1]); }
    public void getBaseDisplaySize(int d, Point p) { getInitialDisplaySize(d, p); }
    public int getInitialDisplayDensity(int d) { return Sys.display()[2]; }
    public int getBaseDisplayDensity(int d) { return Sys.display()[2]; }
    public boolean hasNavigationBar(int d) { return false; }
    public int getDockedStackSide() { return -1; }
    public int getPreferredOptionsPanelGravity(int d) { return Gravity.CENTER_HORIZONTAL | Gravity.BOTTOM; }
    public void getStableInsets(int d, Rect r) { r.set(0, d == 0 ? barHeight() : 0, 0, 0); }
    public boolean getWindowInsets(WindowManager.LayoutParams a, int d, Rect c, Rect s, DisplayCutout.ParcelableWrapper cut, InsetsState out) {
        if (d != 0) { out.set(new InsetsState(), true); c.setEmpty(); s.setEmpty(); return false; }
        out.set(insets(null), true); c.set(0, barHidden ? 0 : barHeight(), 0, 0); s.set(0, barHeight(), 0, 0); return false;
    }
    public Region getCurrentImeTouchRegion() { return new Region(); }

    abstract static class Session extends IWindowSession.Stub {
        Wm wm;
        public IWindowId getWindowId(IBinder t) { Win w = wm.of(t); if (w == null) return null; if (w.id == null) w.id = new Id(w); return w.id; }
        public int addToDisplayAsUser(IWindow c, int seq, WindowManager.LayoutParams a, int vis, int disp, int user, Rect frame, Rect ci, Rect si, DisplayCutout.ParcelableWrapper cut, InputChannel ch, InsetsState st, InsetsSourceControl[] ctl) {
            Win w = new Win();
            w.client = c;
            w.a = new WindowManager.LayoutParams();
            w.a.copyFrom(a);
            w.order = ++wm.orders;
            w.on = Boards.of(disp);
            if (disp != 0 && w.on == null) return WindowManagerGlobal.ADD_INVALID_DISPLAY;
            if (a.type >= 1000 && a.type < 2000) { w.parent = wm.of(a.token); if (w.parent == null) return WindowManagerGlobal.ADD_BAD_SUBWINDOW_TOKEN; w.on = w.parent.on; }
            if (ch != null) { InputChannel[] p = InputChannel.openInputChannelPair("w"); w.in = p[0]; p[1].transferTo(ch); }
            if (w.on == null) { wm.wins.add(w); wm.restack(); } else { w.rank = w.order; Boards.wins.add(w); }
            wm.layout(w);
            frame.set(w.frame);
            st.set(wm.insets(w), true);
            int b = w.on != null || w.frame.top > 0 ? 0 : barHeight();
            ci.set(0, wm.barHidden ? 0 : b, 0, 0);
            si.set(0, b, 0, 0);
            return WindowManagerGlobal.ADD_FLAG_APP_VISIBLE | (wm.fingers ? WindowManagerGlobal.ADD_FLAG_IN_TOUCH_MODE : 0);
        }
        public int addToDisplay(IWindow c, int seq, WindowManager.LayoutParams a, int vis, int disp, Rect f, Rect ci, Rect si, DisplayCutout.ParcelableWrapper cut, InputChannel ch, InsetsState st, InsetsSourceControl[] ctl) { return addToDisplayAsUser(c, seq, a, vis, disp, 0, f, ci, si, cut, ch, st, ctl); }
        public void remove(IWindow c) {
            Win w = wm.of(c);
            if (w == null) return;
            java.util.List<Win> l = w.on == null ? wm.wins : Boards.wins;
            for (Win k : new ArrayList<>(l)) if (k.parent == w) remove(k.client);
            l.remove(w);
            if (w.splash != null) w.splash.end();
            try (SurfaceControl.Transaction t = new SurfaceControl.Transaction()) { if (w.sc != null) t.remove(w.sc); wm.dim(t); t.apply(); }
            w.sc = null;
            if (wm.touch == w) wm.touch = null;
            if (wm.focus == w) wm.focus = null;
            if (wm.holder == w) wm.holder = null;
            wm.restack();
            wm.refocus();
        }
        public int relayout(IWindow c, int seq, WindowManager.LayoutParams a, int rw, int rh, int vis, int flags, long fn, Rect frame, Rect ci, Rect vi, Rect si, Rect back, DisplayCutout.ParcelableWrapper cut, MergedConfiguration mc, SurfaceControl out, InsetsState st, InsetsSourceControl[] ctl, Point size, SurfaceControl blast) {
            Win w = wm.of(c);
            if (w == null) return 0;
            // (the display that it lay on has gone before it)
            if (w.on != null && w.on.sc == null) { out.release(); return 0; }
            int res = wm.fingers ? WindowManagerGlobal.RELAYOUT_RES_IN_TOUCH_MODE : 0;
            if (a != null) w.a.copyFrom(a);
            w.reqW = rw; w.reqH = rh;
            w.vis = vis;
            if (w.a.type < 1000 && w.on == null) {
                int v = w.a.systemUiVisibility | w.a.subtreeSystemUiVisibility;
                boolean hide = (w.a.flags & WindowManager.LayoutParams.FLAG_FULLSCREEN) != 0 || (v & View.SYSTEM_UI_FLAG_FULLSCREEN) != 0 || w.wants != null && !w.wants.getSourceOrDefaultVisibility(InsetsState.ITYPE_STATUS_BAR);
                if (vis == View.VISIBLE && w.a.width == -1 && w.a.height == -1) wm.hideBar(hide);
            }
            wm.layout(w);
            if (vis == View.VISIBLE) {
                if (w.sc == null) {
                    w.sc = new SurfaceControl.Builder(wm.ss).setName(String.valueOf(w.a.getTitle())).setBufferSize(Math.max(1, w.frame.width()), Math.max(1, w.frame.height())).setParent(w.on == null ? null : w.on.sc).build();
                    res |= WindowManagerGlobal.RELAYOUT_RES_FIRST_TIME | WindowManagerGlobal.RELAYOUT_RES_SURFACE_CHANGED;
                // without this word the window keeps the edges that it had for what lies in it
                } else if (w.told.x != w.frame.width() || w.told.y != w.frame.height()) res |= WindowManagerGlobal.RELAYOUT_RES_SURFACE_RESIZED;
                w.told.set(w.frame.width(), w.frame.height());
                out.copyFrom(w.sc, "relayout");
            } else {
                if (w.splash != null) w.splash.end();
                if (w.sc != null) { bare(w); res |= WindowManagerGlobal.RELAYOUT_RES_SURFACE_CHANGED; }
                out.release();
            }
            wm.place(w);
            if (vis == View.VISIBLE && !w.drawn && w.splash == null && w.a.type == WindowManager.LayoutParams.TYPE_BASE_APPLICATION) Splash.begin(w);
            frame.set(w.frame);
            ci.setEmpty(); vi.setEmpty(); si.setEmpty();
            back.set(w.frame);
            size.set(w.frame.width(), w.frame.height());
            st.set(wm.insets(w), true);
            // one that lies below hears about the way the device is held when it is in front again
            android.content.res.Configuration g = Atm.get().config(owner(w));
            mc.setConfiguration(g, g);
            wm.refocus();
            if (ctl != null && w == wm.holder) ctl[0] = wm.bar;
            if (w == wm.focus) wm.appearance(w);
            return res;
        }
        public void finishDrawing(IWindow c, SurfaceControl.Transaction t) { Win w = wm.of(c); if (w == null || w.on != null) return; if (Atm.get().front(owner(w))) Sys.host("seen"); Atm.get().drawn(owner(w)); if (!w.drawn) { w.drawn = true; if (w.splash != null) w.splash.end(); Sys.host("drawn " + w.a.getTitle()); } }
        public void insetsModified(IWindow c, InsetsState s) { Win w = wm.of(c); if (w == null) return; w.wants = new InsetsState(s, true); if (w == wm.holder) wm.hideBar(!s.getSourceOrDefaultVisibility(InsetsState.ITYPE_STATUS_BAR)); }
        public void getDisplayFrame(IWindow c, Rect r) { r.set(wm.screen(wm.of(c))); }
        public boolean getInTouchMode() { return wm.fingers; }
        public void setInTouchMode(boolean on) { wm.fingers = on; }
        public boolean performHapticFeedback(int e, boolean a) { return false; }
        public IBinder performDrag(IWindow c, int f, SurfaceControl s, int src, float x, float y, float tx, float ty, android.content.ClipData d) { return wm.drag(wm.of(c), s, x, y, tx, ty, d); }
        public void reportDropResult(IWindow c, boolean ok) { if (wm.drag != null && wm.drag.dropped) wm.dragged(ok); }
        public void cancelDragAndDrop(IBinder t, boolean skip) { if (wm.drag != null && wm.drag.token == t) wm.dragged(false); }
        public boolean outOfMemory(IWindow c) { Log.w("tinydroid", "window out of memory"); return false; }
    }
}
