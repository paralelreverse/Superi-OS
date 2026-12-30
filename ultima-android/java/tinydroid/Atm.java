package tinydroid;

import android.app.*;
import android.app.servertransaction.*;
import android.content.ComponentName;
import android.content.Intent;
import android.content.pm.*;
import android.content.res.Configuration;
import android.os.*;
import android.util.Log;
import com.android.internal.content.ReferrerIntent;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.List;

import static tinydroid.Sys.tr;

/** The back stack. */
public abstract class Atm extends IActivityTaskManager.Stub {
    private static Atm me;
    static Atm get() { if (me == null) me = Sys.implement(Atm.class); return me; }

    static final int NEW = 0, RESUMED = 1, PAUSING = 2, PAUSED = 3, STOPPED = 4;
    static class Act {
        final Binder token = new Binder();
        ActivityInfo info; Intent intent; Act to; int req; /* the fragment of `to` that asked, or null */ String who; int state = NEW; boolean finishing, visible, /* brought back, and not seen since */ back; Bundle icicle; int code; Intent data; ArrayList<ResultInfo> results;
        /** How it wants the device to be held; what it knows about how it is held; can one see through it? */
        int orient; Configuration cfg; Boolean clear;
        /** It comes to the front, and its picture is not there yet. */
        boolean enters;
        /** What the one that starts it has told: pictures that go from one screen to the next. And who waits until this one is seen again below him */
        Bundle options; Act waits;
    }
    /** It changes behind the lock of this object, but whoever starts or asks something may walk through it at any time: he sees it as it was when he began. */
    final java.util.concurrent.CopyOnWriteArrayList<Act> stack = new java.util.concurrent.CopyOnWriteArrayList<>();
    Act resumed, pausing;

    /** A window of an activity has drawn itself. Nothing moves here when activities change: with its first picture it has arrived. */
    synchronized void drawn(IBinder t) {
        Act a = of(t);
        if (a != null && a.waits != null) seen(a);
        if (a == null || !a.enters) return;
        a.enters = false;
        try { IApplicationThread x = Boot.thread.getApplicationThread(); x.scheduleEnterAnimationComplete(a.token); } catch (RemoteException e) { }
    }
    /** Does this belong to the activity in front? */
    boolean front(IBinder t) { return resumed != null && resumed.token == t; }
    synchronized ActivityInfo info(IBinder t) { Act a = of(t); return a == null ? null : a.info; }
    /** Place in the stack; windows of nobody go in front. */
    int level(IBinder t) { int i = 0; for (Act a : stack) { if (a.token == t) return i; i++; } return Integer.MAX_VALUE; }
    private Act of(IBinder t) { for (Act a : stack) if (a.token == t) return a; return null; }
    Act top() { Act t = null; for (Act a : stack) if (!a.finishing) t = a; return t; }
    private ArrayList<ClientTransaction> held;
    /** What is sent waits until the app itself is on its way. */
    void hold() { held = new ArrayList<>(); }
    void go() { ArrayList<ClientTransaction> l = held; held = null; for (ClientTransaction t : l) send(t); }
    private void send(ClientTransaction t) { if (held != null) { held.add(t); return; } try { Am.get().app.scheduleTransaction(t); } catch (RemoteException e) { throw new RuntimeException(e); } }
    private ClientTransaction tx(Act a) { return ClientTransaction.obtain(Am.get().app, a.token); }

    // ---- which way up ----
    /** Quarters of a turn, as the activity in front wants it, or as it was chosen where it does not mind; then one sees through it to others that may. */
    private int wanted() {
        int o = asked(), u = Wm.user;
        boolean lies = (u & 1) != 0;
        switch (o) {
            case ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE: case ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE: case ActivityInfo.SCREEN_ORIENTATION_USER_LANDSCAPE: return lies ? u : 1;
            case ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE: return lies ? u : 3;
            case ActivityInfo.SCREEN_ORIENTATION_PORTRAIT: case ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT: case ActivityInfo.SCREEN_ORIENTATION_USER_PORTRAIT: return lies ? 0 : u;
            case ActivityInfo.SCREEN_ORIENTATION_REVERSE_PORTRAIT: return lies || u == 0 ? 2 : u;
            case ActivityInfo.SCREEN_ORIENTATION_NOSENSOR: return 0;
            case ActivityInfo.SCREEN_ORIENTATION_LOCKED: return Sys.display()[4];
            default: return u;
        }
    }
    /** A window of the desktop does not turn. It only gets another shape if the app works in one alone: 1 upright, 2 lying, 0 as it comes. (ProtOS) */
    static final boolean WINDOW = Box.ON;
    private int shaped;
    private void shape() {
        int s;
        switch (asked()) {
            case ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE: case ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE: case ActivityInfo.SCREEN_ORIENTATION_USER_LANDSCAPE: case ActivityInfo.SCREEN_ORIENTATION_REVERSE_LANDSCAPE: s = 2; break;
            case ActivityInfo.SCREEN_ORIENTATION_PORTRAIT: case ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT: case ActivityInfo.SCREEN_ORIENTATION_USER_PORTRAIT: case ActivityInfo.SCREEN_ORIENTATION_REVERSE_PORTRAIT: s = 1; break;
            default: s = 0;
        }
        if (s != shaped) { shaped = s; Sys.host("shape " + s); }
    }
    /** The window has another size. */
    synchronized void resized() {
        Misc.Display.changed();
        follow(true);
        Wm.get().turned(null);
    }
    private int asked() {
        int o = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED;
        for (int i = stack.size() - 1; i >= 0; i--) {
            Act a = stack.get(i);
            if (a.finishing) continue;
            o = a.orient;
            if (o == ActivityInfo.SCREEN_ORIENTATION_BEHIND) continue;
            if (o >= 0 || i == 0 || !clear(a)) break;
        }
        return o;
    }
    private boolean clear(Act a) { if (held != null) return false; if (a.clear == null) a.clear = translucent(a); return a.clear; }
    /** Holds the device as it is wanted. True if that changed something. */
    private boolean turn() {
        if (WINDOW) { shape(); return false; }
        int r = wanted();
        if (r == Sys.display()[4]) return false;
        Sys.turn(r);
        Boot.turned();
        Misc.Display.changed();
        if (held == null) { ClientTransaction x = ClientTransaction.obtain(Am.get().app, null); x.addCallback(ConfigurationChangeItem.obtain(new Configuration(Boot.config()))); send(x); }
        Wm.get().turned(null);
        return true;
    }
    /** An activity hears how the device is held now: it says that it can deal with it, or it begins anew. True if it does the latter. */
    private boolean adapt(Act a, ClientTransaction x) {
        Configuration n = Boot.config(), o = a.cfg;
        if (o == n) return false;
        a.cfg = n;
        // it was turned while this one was away, and back
        if (o != null && o.diff(n) == 0) return false;
        // other sizes alone are no reason: a phone would look whether the app has something for just those
        int d = o == null ? 0 : o.diff(n) & ~(ActivityInfo.CONFIG_WINDOW_CONFIGURATION | ActivityInfo.CONFIG_SCREEN_SIZE | ActivityInfo.CONFIG_SMALLEST_SCREEN_SIZE);
        if ((d & ~a.info.getRealConfigChanged()) == 0) { x.addCallback(ActivityConfigurationChangeItem.obtain(new Configuration(n))); return false; }
        x.addCallback(ActivityRelaunchItem.obtain(a.results, null, d, new android.util.MergedConfiguration(n, n), false));
        a.results = null;
        return true;
    }
    /** What the activity in front or somebody before the device wants is something else now. */
    void follow() { follow(false); }
    /** `other`: something else than the way it is held has changed, such as the language */
    synchronized void follow(boolean other) {
        if (other) { Boot.turned(); if (held == null && Am.get().app != null) { ClientTransaction x = ClientTransaction.obtain(Am.get().app, null); x.addCallback(ConfigurationChangeItem.obtain(new Configuration(Boot.config()))); send(x); } }
        if (leaving != null || resumed == null || !turn() && !other) return;
        ArrayList<Act> l = new ArrayList<>(stack);
        // the one in front, and those that one sees through it; the others hear of it when they are in front again
        for (int i = l.size() - 1; i >= 0; i--) {
            Act a = l.get(i);
            if (a.finishing || a.state != RESUMED && a.state != PAUSED) continue;
            ClientTransaction x = tx(a);
            boolean anew = adapt(a, x);
            if (anew) x.setLifecycleStateRequest(a == resumed ? ResumeActivityItem.obtain(Am.PROC_TOP, true) : PauseActivityItem.obtain());
            send(x);
            if (!anew) Wm.get().turned(a.token);
            if (i > 0 && !clear(a)) break;
        }
    }
    /** What the activity with these windows knows about the device */
    Configuration config(IBinder t) { Act a = of(t); return a == null || a.cfg == null ? Boot.config() : a.cfg; }

    // ---- one app at a time: what is not on screen is on disk ----
    private String leaving;
    /** Only while tests run: the app is still there, but one does not see it. */
    private boolean away;
    /** Let the app save itself, then hand the screen to somebody else. */
    void leave(String cmd) {
        if (leaving != null) return;
        // tests go on when nothing is on the screen, or the home screen would be
        if (Probe.now != null) { if (!away && top() != null) { away = true; if (pausing == null) next(); } return; }
        synchronized (this) {
            if (leaving != null) return;
            leaving = cmd;
            Act t = top();
            if (t != null && t.state != NEW) {
                new Handler(Looper.getMainLooper()).postDelayed(this::gone, 1200);
                if (pausing == null) next();
                return;
            }
        }
        gone();
    }
    boolean going() { return leaving != null; }
    /** The app is being put away already: something else comes in its place now. False: it is not. */
    synchronized boolean rather(String cmd) { if (leaving == null || leaving.isEmpty()) return false; leaving = cmd; return true; }
    private void gone() {
        if (leaving == null) return;
        String c = leaving;
        leaving = "";
        if (c.isEmpty()) return;
        String pkg = Pm.get().app.packageName;
        long[] m = Sys.memory();
        Apps.write(new java.io.File(Apps.DIR, Apps.key(Boot.file) + ".ram"), String.valueOf(m[1] != 0 ? m[1] : m[0]).getBytes());
        save(Apps.state(pkg));
        Jobs.save();
        Sync.leave();
        Sys.host(c);
    }
    private static final Object LOST = new Object();
    private static final java.util.HashMap<Class<?>, Boolean> read = new java.util.HashMap<>();
    /**
     * The same without what could be written and not read again: a Parcelable whose CREATOR, or an enum whose values(), is not
     * there, because whoever made the app smaller took it for unused.
     * A phone keeps the process when somebody goes home, so there nobody sees that; here the app would fall each time it is opened again. The value that has it goes, and
     * all others stay. LOST: nothing of it can be read.
     */
    private static Object fit(Object o) {
        if (o instanceof Bundle) {
            Bundle b = (Bundle) o, n = null;
            if (b.isParcelled()) return b; // as it came, and nobody has looked into it
            for (String k : new ArrayList<>(b.keySet())) {
                Object v = b.get(k), w = fit(v);
                if (w == v) continue;
                if (n == null) n = new Bundle(b);
                if (w == LOST) n.remove(k); else if (w instanceof Bundle) n.putBundle(k, (Bundle) w); else if (w instanceof android.util.SparseArray) n.putSparseParcelableArray(k, (android.util.SparseArray) w); else n.putSerializable(k, (java.io.Serializable) w);
            }
            return n == null ? b : n;
        }
        if (o instanceof java.util.Map) {
            java.util.HashMap<Object, Object> n = null;
            for (java.util.Map.Entry<?, ?> e : ((java.util.Map<?, ?>) o).entrySet()) {
                Object w = fit(e.getValue());
                if (w == e.getValue()) continue;
                if (n == null) n = new java.util.HashMap<>((java.util.Map<?, ?>) o);
                if (w == LOST) n.remove(e.getKey()); else n.put(e.getKey(), w);
            }
            return n == null ? o : n;
        }
        if (o instanceof List) {
            ArrayList<Object> n = null;
            List<?> l = (List<?>) o;
            for (int i = 0; i < l.size(); i++) {
                Object v = l.get(i), w = fit(v);
                if (w == LOST) return LOST; // the others would not be in their places
                if (w == v) continue;
                if (n == null) n = new ArrayList<>(l);
                n.set(i, w);
            }
            return n == null ? o : n;
        }
        if (o instanceof android.util.SparseArray) {
            android.util.SparseArray<Object> l = (android.util.SparseArray<Object>) o, n = null;
            for (int i = 0; i < l.size(); i++) { Object v = l.valueAt(i), w = fit(v); if (w == v) continue; if (n == null) n = l.clone(); if (w == LOST) n.remove(l.keyAt(i)); else n.put(l.keyAt(i), w); }
            return n == null ? o : n;
        }
        if (o instanceof android.os.Parcelable[]) { for (Object v : (Object[]) o) if (fit(v) == LOST) return LOST; return o; }
        if (!(o instanceof android.os.Parcelable || o instanceof Enum)) return o;
        Class<?> c = o instanceof android.os.Parcelable ? o.getClass() : ((Enum<?>) o).getDeclaringClass();
        synchronized (read) {
            Boolean y = read.get(c);
            // (as Parcel.readParcelableCreator and Enum.valueOf look for it)
            if (y == null) {
                try {
                    if (o instanceof android.os.Parcelable) { java.lang.reflect.Field f = c.getField("CREATOR"); y = java.lang.reflect.Modifier.isStatic(f.getModifiers()) && android.os.Parcelable.Creator.class.isAssignableFrom(f.getType()); } else { c.getDeclaredMethod("values"); y = true; }
                } catch (NoSuchFieldException | NoSuchMethodException e) { y = false; }
                read.put(c, y);
                if (!y) Log.w("tinydroid", "not kept, it could not be read again: " + c.getName());
            }
            return y ? o : LOST;
        }
    }
    /**
     * Writes something that outlives this process. Of the live objects in it only pending intents can be made again and
     * are written, too; with any other one there is nothing to write.
     */
    private static boolean put(Parcel p, Bundle b) {
        Parcel q = Parcel.obtain();
        try {
            q.writeBundle((Bundle) fit(b));
            Object[] live = b == null ? null : Sys.seal(q);
            boolean ok = live != null;
            if (ok) for (Object o : live) ok &= o instanceof Am.Pending;
            p.writeByteArray(ok ? q.marshall() : null);
            if (!ok) return false;
            p.writeInt(live.length);
            for (Object o : live) { Am.Pending x = (Am.Pending) o; p.writeInt(x.type); p.writeInt(x.code); p.writeInt(x.flags); p.writeString(x.pkg); p.writeInt(x.is.length); for (Intent i : x.is) put(p, i); }
            return true;
        } finally { q.recycle(); }
    }
    /** An intent loses those extras that end with this process. */
    private static void put(Parcel p, Intent i) {
        Intent j = new Intent(i);
        Bundle b = i.getExtras();
        j.replaceExtras((Bundle) null);
        j.writeToParcel(p, 0);
        int at = p.dataPosition();
        if (b == null || put(p, b)) { if (b == null) p.writeByteArray(null); return; }
        for (String k : new ArrayList<>(b.keySet())) { Bundle one = new Bundle(b); for (String o : b.keySet()) if (!o.equals(k)) one.remove(o); Parcel t = Parcel.obtain(); if (!put(t, one)) b.remove(k); t.recycle(); }
        p.setDataPosition(at);
        put(p, b);
    }
    private static Bundle bundle(Parcel p) {
        byte[] b = p.createByteArray();
        if (b == null) return null;
        Object[] live = new Object[p.readInt()];
        for (int k = 0; k < live.length; k++) {
            int type = p.readInt(), code = p.readInt(), flags = p.readInt() & ~(PendingIntent.FLAG_NO_CREATE | PendingIntent.FLAG_CANCEL_CURRENT | PendingIntent.FLAG_UPDATE_CURRENT); String pkg = p.readString(); Intent[] is = new Intent[p.readInt()];
            for (int i = 0; i < is.length; i++) is[i] = intent(p);
            live[k] = Am.get().getIntentSender(type, pkg, null, null, code, is, null, flags, null, 0);
        }
        Parcel q = Parcel.obtain();
        q.unmarshall(b, 0, b.length); Sys.unseal(q, live); q.setDataPosition(0);
        Bundle r = q.readBundle();
        q.recycle();
        return r;
    }
    private static Intent intent(Parcel p) { Intent i = Intent.CREATOR.createFromParcel(p); i.replaceExtras(bundle(p)); return i; }
    private static final int FORMAT = 0x4d33;
    // how often the app has started itself again within a minute; its process was ended by an activity in another one; it has crashed
    private int again;
    private long since;
    private boolean dead;
    boolean crashed;
    /**
     * An app ends a process (kill: with a signal, maybe not its own). A phone then goes on with the activities that are left: those that have
     * only been started, those that have saved their state, those of other processes. This is how apps start themselves again, and here
     * a new process begins with them. False: nothing ends, what was meant is a process that does not exist here.
     */
    static boolean ending(boolean kill) {
        Atm t = get();
        String pkg = Pm.get().app == null ? null : Pm.get().app.packageName;
        if (pkg == null || t.leaving != null || t.crashed || Pm.get().home()) return true;
        // who is it? A component of another process means that one if it is done, and otherwise the main process
        boolean other = false, done = true;
        for (StackTraceElement e : new Throwable().getStackTrace()) if (Pm.get().apart(e.getClassName())) { other = true; for (Act a : t.stack) if (a.info.name.equals(e.getClassName()) && !a.finishing) done = false; }
        if (kill && other && !done) { t.dead = true; for (Act a : new ArrayList<>(t.stack)) if (Pm.main(a.info.processName)) t.stack.remove(a); return false; }
        if (kill && other && !t.dead) return false;
        ArrayList<Act> l = new ArrayList<>();
        for (Act a : t.stack) if (!a.finishing && (a.state == NEW || a.icicle != null || other || !Pm.main(a.info.processName))) l.add(a);
        long now = System.currentTimeMillis();
        if (now - t.since > 60_000) { t.since = now; t.again = 0; }
        if (l.isEmpty() || ++t.again > 3) return true;
        t.save(Apps.state(pkg), l);
        Sys.host("open " + Boot.file);
        return true;
    }
    private void save(java.io.File f) {
        ArrayList<Act> l = new ArrayList<>();
        for (Act a : stack) if (!a.finishing) l.add(a);
        again = 0;
        save(f, l);
    }
    private void save(java.io.File f, ArrayList<Act> l) {
        if (l.isEmpty() || Pm.get().home()) { f.delete(); return; }
        Parcel p = Parcel.obtain();
        try {
            p.writeLong(System.currentTimeMillis()); p.writeInt(FORMAT); p.writeInt(Pm.get().app.mVersionCode); p.writeInt(again); p.writeLong(since); p.writeInt(l.size());
            for (Act a : l) {
                p.writeString(a.info.name); put(p, a.intent); p.writeInt(a.to == null ? -1 : l.indexOf(a.to)); p.writeInt(a.req); p.writeString(a.who);
                // state that holds live objects cannot be written; the activity starts afresh then
                put(p, a.icicle);
            }
            Apps.write(f, p.marshall());
        } catch (RuntimeException e) { Log.w("tinydroid", "state not saved: " + e); f.delete(); } finally { p.recycle(); }
    }
    /** Bring back the activities as they were left. */
    private boolean restore(java.io.File f) {
        if (!f.exists()) return false;
        Parcel p = Parcel.obtain();
        try {
            byte[] b = java.nio.file.Files.readAllBytes(f.toPath());
            f.delete(); // if this goes wrong it goes wrong once
            p.unmarshall(b, 0, b.length); p.setDataPosition(0);
            long age = System.currentTimeMillis() - p.readLong();
            if (p.readInt() != FORMAT || p.readInt() != Pm.get().app.mVersionCode || age < 0 || age > 6 * 3600_000L) return false;
            again = p.readInt(); since = p.readLong();
            ArrayList<Act> l = new ArrayList<>();
            for (int n = p.readInt(); n > 0; n--) {
                Act a = new Act();
                a.info = Pm.get().getActivityInfo(new ComponentName(Pm.get().app.packageName, p.readString()), 0x80, 0);
                a.intent = intent(p);
                int to = p.readInt();
                a.req = p.readInt(); a.who = p.readString();
                if (to >= 0) a.to = l.get(to);
                a.icicle = bundle(p);
                a.back = true;
                if (a.info == null) return false;
                a.orient = a.info.screenOrientation;
                l.add(a);
            }
            if (l.isEmpty()) return false;
            stack.addAll(l);
            returning = true;
            next();
            return true;
        } catch (Exception e) { Log.w("tinydroid", "state not restored: " + e); stack.clear(); return false; } finally { p.recycle(); }
    }

    /**
     * The app is being brought back and has not been there for a second yet. If it falls now, it cannot live with what it has kept itself: some pages need objects that
     * their process had. On a phone the process is still there most of the time. So it opens anew (Boot), once: what was kept is gone by then.
     */
    volatile boolean returning;

    /** Start the installed app: where it was left, at its main activity, or with an intent from somebody else. */
    void begin(String uri) {
        Intent i = null;
        if (!uri.isEmpty()) try { i = Share.arrived(Intent.parseUri(uri, Intent.URI_INTENT_SCHEME)); } catch (java.net.URISyntaxException e) { }
        boolean plain = i == null || Intent.ACTION_MAIN.equals(i.getAction());
        // an answer from the browser is for somebody who waits for it: he is there again first
        boolean answer = i != null && i.hasCategory(Intent.CATEGORY_BROWSABLE);
        if ((plain || answer) && restore(Apps.state(Pm.get().app.packageName))) { if (answer) start(i, null, null, -1); return; }
        if (i != null && start(i, null, null, -1) >= 0) return;
        home();
    }
    /** Start the main activity of the installed app. */
    void home() {
        Intent i = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setPackage(Pm.get().app.packageName);
        List<ResolveInfo> l = Pm.get().activities(i, null, 0);
        if (l.isEmpty() && Pm.get().home()) l = Pm.get().activities(i = new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_HOME).setPackage(Pm.get().app.packageName), null, 0);
        if (l.isEmpty()) {
            // it is there for others (an icon pack, a plug-in, a service): nothing to show, and that is said on the home screen
            Log.e("tinydroid", "no launcher activity");
            // (the app itself is not on its way yet)
            Handler h = new Handler(Looper.getMainLooper());
            h.postDelayed(() -> { if (stack.isEmpty()) Sys.host("toast 5000 " + tr("{0} has no screen to open", Pm.get().app.applicationInfo.loadLabel(Boot.thread.getApplication().getPackageManager()))); }, 300);
            h.postDelayed(() -> { if (stack.isEmpty()) leave("home"); }, 2500);
            return;
        }
        ActivityInfo a = l.get(0).activityInfo;
        i.setComponent(new ComponentName(a.packageName, a.name)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_RESET_TASK_IF_NEEDED);
        start(i, null, null, -1);
    }

    int start(Intent i, String type, IBinder to, int req) { return start(i, type, to, req, null, null); }
    /** Any thread may start an activity, and several may do so at the same time. Finding out which one is meant takes long; the stack changes behind the lock of this object. */
    int start(Intent i, String type, IBinder to, int req, String who, Bundle wish) {
        Log.d("ActivityTaskManager", "START u0 " + i + (req >= 0 ? " for result " + req : ""));
        if (Ask.PERMS.equals(i.getAction()) && i.getComponent() == null) {
            if (of(to) == null || Ask.open(i.getStringArrayExtra(Ask.NAMES)).isEmpty()) { permissions(i, of(to), req, who); return 0; }
            return start(new Intent(i).setPackage(null).setComponent(new ComponentName("android", "tinydroid.Ask")), null, to, req, who == null ? "@android:requestPermissions:" : who, wish);
        }
        // the page has another name here, so the intent says what it is about
        if (i.getComponent() != null && Vpn.ASK.equals(i.getComponent().getClassName())) return start(new Intent(Vpn.ASK).setComponent(new ComponentName("android", "tinydroid.Ask")), null, to, req, who, wish);
        if (i.getComponent() != null && Ask.RECORD.equals(i.getComponent().getClassName())) return start(new Intent(Ask.RECORD).setComponent(new ComponentName("android", "tinydroid.Ask")), null, to, req, who, wish);
        // there is one app for everything here, so a choice between apps is a choice about what to do
        if (Intent.ACTION_CHOOSER.equals(i.getAction())) { Intent x = i.getParcelableExtra(Intent.EXTRA_INTENT); if (x != null && Share.takes(x) && (x.getAction().startsWith(Intent.ACTION_SEND) || Pm.get().someone(x, x.getType(), 0x10000) == null)) return start(Share.sheet(x), null, to, req, who, wish); if (x != null && Pm.get().someone(x, x.getType(), 0x10000) != null) return start(x, x.getType(), to, req, null, wish); }
        // an app that has made its own list of those who take it, and ours is the only one
        if (i.getComponent() != null && i.getComponent().getClassName().equals("tinydroid.Share") && !i.hasExtra(Intent.EXTRA_INTENT)) return start(Share.sheet(new Intent(i).setComponent(null)), null, to, req, who, wish);
        if (i.hasCategory(Intent.CATEGORY_HOME) && i.getComponent() == null && !Pm.get().home()) { leave("home"); return 0; }
        ResolveInfo r = Pm.get().someone(i, type, 0x10000);
        if (r != null && r.activityInfo.name.equals(Pm.WHICH)) return start(Share.which(i, type), null, to, req, who, wish);
        if (r == null && i.getComponent() != null) r = Pm.get().someone(i, type, 0);
        if (r != null && (r.activityInfo.name.equals(Pm.WEB) || r.activityInfo.name.equals(Pm.PAGE))) r = null;
        if (r == null || !r.activityInfo.packageName.equals(Pm.get().app.packageName)) {
            // somebody else's: that app takes over, this one is put away
            String n = i.getComponent() != null ? i.getComponent().getPackageName() : i.getPackage();
            Apps.App a = r != null ? Apps.find(r.activityInfo.packageName) : n == null || n.equals(Pm.get().app.packageName) ? null : Apps.find(n);
            if (a != null && !(r != null && Store.ours(r.activityInfo.name))) { i = new Intent(i); if (r != null) i.setComponent(new ComponentName(a.pkg, r.activityInfo.name)); leave("open " + a.file + " " + i.toUri(Intent.URI_INTENT_SCHEME)); return 0; }
        }
        if (r == null && i.getComponent() == null && i.getPackage() == null && Share.takes(i)) return start(Share.sheet(i), null, to, req, who, wish);
        android.net.Uri g = r == null || r.activityInfo.name.equals("tinydroid.Install") ? Install.play(i) : null;
        if (g != null) return start(new Intent(i).setComponent(new ComponentName("android", "tinydroid.Install")).putExtra(Install.PAGE, g), null, to, req, who, wish);
        if (r == null && system(i)) { if (req >= 0) { Act a = of(to); if (a != null) result(a, req, 0, null, who); } return 0; }
        if (r == null) { String what = i.toString(); Log.i("tinydroid", "nobody handles " + (what.length() > 300 ? what.substring(0, 300) + "..." : what)); if (req >= 0) { Act a = of(to); if (a != null) result(a, req, 0, null, who); } return -91; /* START_INTENT_NOT_RESOLVED */ }
        return push(i, r.activityInfo, to, req, who, scene(wish));
    }
    private synchronized int push(Intent i, ActivityInfo info, IBinder to, int req, String who, Bundle options) {
        away = false;
        Act t = top();
        int f = i.getFlags();
        i = new Intent(i);
        i.setComponent(new ComponentName(info.packageName, info.name));
        // everything goes, and it begins anew: also one of which there is only one, and that is there already
        boolean anew = (f & (Intent.FLAG_ACTIVITY_CLEAR_TASK | Intent.FLAG_ACTIVITY_NEW_TASK)) == (Intent.FLAG_ACTIVITY_CLEAR_TASK | Intent.FLAG_ACTIVITY_NEW_TASK);
        boolean single = info.launchMode != ActivityInfo.LAUNCH_MULTIPLE || (f & Intent.FLAG_ACTIVITY_SINGLE_TOP) != 0;
        Act old = null;
        if (!anew && (f & Intent.FLAG_ACTIVITY_REORDER_TO_FRONT) != 0 && (f & Intent.FLAG_ACTIVITY_CLEAR_TOP) == 0) for (Act a : stack) if (!a.finishing && a.info.name.equals(info.name)) old = a;
        if (old != null) { stack.remove(old); stack.add(old); Wm.get().restack(); single = true; t = old; }
        if (anew) { }
        else if (t != null && single && t.info.name.equals(info.name)) old = t;
        else if ((f & Intent.FLAG_ACTIVITY_CLEAR_TOP) != 0 || info.launchMode >= ActivityInfo.LAUNCH_SINGLE_TASK) for (Act a : stack) if (!a.finishing && a.info.name.equals(info.name)) old = a;
        if (old != null) {
            for (int k = stack.size() - 1; stack.get(k) != old; k--) { Act a = stack.get(k); if (!a.finishing) { a.finishing = true; if (a != resumed) destroy(a); } }
            if (!single && info.launchMode == ActivityInfo.LAUNCH_MULTIPLE && (f & Intent.FLAG_ACTIVITY_SINGLE_TOP) == 0) { old.finishing = true; if (old != resumed) destroy(old); }
            else {
                ClientTransaction x = tx(old);
                x.addCallback(NewIntentItem.obtain(Collections.singletonList(new ReferrerIntent(i, info.packageName)), old == resumed));
                old.intent = i;
                send(x);
                if (old != resumed) next();
                return 3; /* START_DELIVERED_TO_TOP */
            }
        }
        if (anew) for (Act a : new ArrayList<>(stack)) if (!a.finishing) { a.finishing = true; if (a != resumed) destroy(a); }
        Act a = new Act();
        a.info = info; a.intent = i; a.orient = info.screenOrientation; a.options = options;
        if (req >= 0) { a.to = of(to); a.req = req; a.who = who; }
        if ((f & Intent.FLAG_ACTIVITY_FORWARD_RESULT) != 0) { Act s = of(to); if (s != null) { a.to = s.to; a.req = s.req; a.who = s.who; s.to = null; } }
        stack.add(a);
        next();
        return 0;
    }
    /** From the browser of the computer: "<apk> <address>", an answer for that app, wherever it is now. The host has looked at the address. */
    static void back(String s) {
        int k = s.indexOf(' ');
        String f = s.substring(0, k);
        Intent i = new Intent(Intent.ACTION_VIEW, android.net.Uri.parse(s.substring(k + 1))).addCategory(Intent.CATEGORY_BROWSABLE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (f.equals(Boot.file)) get().start(i.setPackage(Pm.get().app.packageName), null, null, -1); else get().leave("open " + f + " " + i.toUri(Intent.URI_INTENT_SCHEME));
    }
    /** Things a phone always has an app for. */
    private boolean system(Intent i) {
        String a = String.valueOf(i.getAction()), s = String.valueOf(i.getScheme());
        if (Intent.ACTION_VIEW.equals(a) && (s.equals("http") || s.equals("https"))) { String b = Pm.get().names(); if (!b.isEmpty()) Sys.host("kembali " + Boot.file + b); Sys.host("url " + i.getDataString()); return true; }
        String t = null;
        if (a.startsWith("android.settings.") || Pm.settings(a) || a.equals("android.app.role.action.REQUEST_ROLE") || a.startsWith("android.app.action.")) t = tr("ProtOS has no settings page for this");
        else if (Intent.ACTION_CHOOSER.equals(a)) { t = tr("No apps can perform this action."); }
        else if (Intent.ACTION_DIAL.equals(a) || Intent.ACTION_CALL.equals(a) || s.equals("tel")) t = tr("This device can't make phone calls");
        else if (a.startsWith("android.media.action.") && (a.contains("IMAGE_CAPTURE") || a.contains("IMAGE_CAMERA") || a.contains("VIDEO_CA"))) t = tr("This device has no camera");
        else if (s.equals("sms") || s.equals("smsto") || s.equals("mms") || s.equals("mmsto")) t = tr("There is no SMS app yet");
        else if (s.equals("mailto")) t = tr("There is no email app yet");
        else if (a.startsWith("android.intent.action.") && (a.endsWith("_ALARM") || a.endsWith("_ALARMS") || a.endsWith("_TIMER") || a.endsWith("_TIMERS"))) t = tr("There is no clock app yet");
        else if (i.getData() != null && "com.android.calendar".equals(i.getData().getAuthority()) || "vnd.android.cursor.item/event".equals(i.getType())) t = tr("There is no calendar app yet");
        if (t == null) return false;
        Log.i("tinydroid", "absorbed " + i);
        Sys.host("toast 2500 " + t);
        return true;
    }
    private void permissions(Intent i, Act a, int req, String who) {
        // what the device has nothing of is refused; what is about the owner's own things is asked (Ask)
        String[] n = i.getStringArrayExtra(Ask.NAMES);
        if (a != null) result(a, req, -1, Ask.answer(n), who == null ? "@android:requestPermissions:" : who);
    }
    private synchronized void result(Act a, int req, int code, Intent data, String who) {
        ResultInfo r = new ResultInfo(who, req, code, data);
        if (a.state == RESUMED || a.state == PAUSED || a.state == STOPPED) { ClientTransaction t = tx(a); t.addCallback(ActivityResultItem.obtain(new ArrayList<>(Arrays.asList(r)))); send(t); }
        else { if (a.results == null) a.results = new ArrayList<>(); a.results.add(r); }
    }

    /** Move towards the state where the top of the stack is the only resumed activity. */
    private synchronized void next() {
        Act t = away ? null : top();
        if (pausing != null) return;
        if (leaving != null) {
            // pause, stop, save, go
            Act w = null;
            for (Act a : stack) if (!a.finishing && (a.state == RESUMED || a.state == PAUSED)) w = a;
            // (what is saved then asks objects of the app: not here, behind the lock)
            if (w == null) { new Handler(Looper.getMainLooper()).postAtFrontOfQueue(this::gone); return; }
            ClientTransaction x = tx(w);
            if (w.state == RESUMED) { pausing = w; w.state = PAUSING; if (resumed == w) resumed = null; x.setLifecycleStateRequest(PauseActivityItem.obtain(false, true, 0, false)); }
            else { w.state = STOPPED; pausing = w; x.setLifecycleStateRequest(StopActivityItem.obtain(0)); }
            send(x);
            return;
        }
        if (resumed != null && resumed != t) {
            pausing = resumed;
            resumed = null;
            pausing.state = PAUSING;
            ClientTransaction x = tx(pausing);
            x.setLifecycleStateRequest(PauseActivityItem.obtain(pausing.finishing, true, 0, false));
            send(x);
            return;
        }
        if (t == null && away) { for (Act a : stack) if (a.state == PAUSED && !a.finishing) { a.state = STOPPED; a.visible = false; ClientTransaction x = tx(a); x.setLifecycleStateRequest(StopActivityItem.obtain(0)); send(x); } return; }
        if (t == null) { leave("home"); return; }
        if (resumed == t) return;
        // (the first one comes together with the app)
        if (t.state == NEW && held == null && later && others()) return;
        later = true;
        resumed = t;
        turn();
        ClientTransaction x = tx(t);
        boolean stay = false;
        if (t.state == NEW) {
            t.cfg = Boot.config();
            Boot.beside(t.info.applicationInfo);
            x.addCallback(LaunchActivityItem.obtain(new Intent(t.intent), System.identityHashCode(t), t.info, new Configuration(Boot.config()), new Configuration(Boot.config()), Am.compat(), t.info.packageName, null, Am.PROC_TOP, t.icicle, null, t.results, null, true, null, t.token, null));
            t.results = null;
        } else {
            stay = t.cfg != Boot.config() && !adapt(t, x);
            if (t.results != null) { x.addCallback(ActivityResultItem.obtain(t.results)); t.results = null; }
        }
        if (t.state != PAUSED) t.enters = true;
        t.visible = true;
        t.state = RESUMED;
        x.setLifecycleStateRequest(ResumeActivityItem.obtain(Am.PROC_TOP, true));
        send(x);
        if (stay) Wm.get().turned(t.token);
        Wm.get().focusApp(t.token);
    }
    /**
     * On a phone an activity that is started by another one is a few messages between processes away, and other processors go on with what the app has begun.
     * Apps rely on that: they store something, start an activity, and it finds what has come of it. So the threads that have work come first here, for so long at most.
     * When the whole computer has stood still between two looks nobody had any of that time, so it hardly counts.
     */
    private static final int AWAY = 30, LOOK = 3;
    private long seen;
    private int left;
    private boolean asks, later;
    private boolean others() {
        long now = SystemClock.uptimeMillis();
        if (left == 0) { left = AWAY; seen = now; }
        left -= (int) Math.min(now - seen, LOOK);
        seen = now;
        if (left <= 0 || !Sys.busy()) { left = 0; return false; }
        if (!asks) { asks = true; new Handler(Looper.getMainLooper()).postDelayed(() -> { asks = false; if (leaving == null) next(); }, 1); }
        return true;
    }
    private void destroy(Act a) {
        if (a.state == NEW) { stack.remove(a); return; }
        ClientTransaction x = tx(a);
        x.setLifecycleStateRequest(DestroyActivityItem.obtain(true, 0));
        send(x);
    }

    public synchronized void activityPaused(IBinder t) {
        Act a = of(t);
        if (a == null) return;
        a.state = PAUSED;
        if (pausing == a) pausing = null;
        next();
        if (a.finishing) destroy(a);
    }
    public void activityResumed(IBinder t) { Act a = of(t); if (a != null) a.back = false; }
    public void activityTopResumedStateLost() { }
    public void activityIdle(IBinder t, Configuration c, boolean s) {
        // the new activity has drawn: whatever it covers can stop
        Act a = of(t);
        cover(a);
        below(a);
        if (returning && a == resumed) new Handler(Looper.getMainLooper()).postDelayed(() -> returning = false, 1000);
        Sys.host("idle " + (a == null ? "" : a.info.name));
    }
    /** One can see through an activity that was brought back: those that are seen behind it come back, too, as far as the first that hides the rest. They only pause. */
    private synchronized void below(Act a) {
        if (a == null || a != resumed || leaving != null || away) return;
        for (int i = stack.indexOf(a); i > 0 && (stack.get(i).finishing || clear(stack.get(i))); i--) {
            Act b = stack.get(i - 1);
            if (b.finishing || b.state != NEW || !b.back) continue;
            b.cfg = Boot.config();
            Boot.beside(b.info.applicationInfo);
            ClientTransaction x = tx(b);
            x.addCallback(LaunchActivityItem.obtain(new Intent(b.intent), System.identityHashCode(b), b.info, new Configuration(Boot.config()), new Configuration(Boot.config()), Am.compat(), b.info.packageName, null, Am.PROC_TOP, b.icicle, null, b.results, null, true, null, b.token, null));
            b.results = null;
            x.setLifecycleStateRequest(PauseActivityItem.obtain());
            b.visible = true; b.back = false; b.state = PAUSED;
            send(x);
        }
    }
    private synchronized void cover(Act a) {
        for (Act b : new ArrayList<>(stack)) if (b != a && b.state == PAUSED && !b.finishing && b != resumed) {
            if (a != null && clear(a)) continue;
            b.state = STOPPED; b.visible = false;
            ClientTransaction x = tx(b);
            x.setLifecycleStateRequest(StopActivityItem.obtain(0));
            send(x);
        }
    }
    static boolean translucent(Act a) {
        android.content.res.TypedArray ta = null;
        try {
            LoadedApk k = Boot.thread.getPackageInfoNoCheck(a.info.applicationInfo, Am.compat());
            android.content.res.Resources.Theme th = k.getResources().newTheme();
            th.applyStyle(a.info.getThemeResource(), true);
            ta = th.obtainStyledAttributes(com.android.internal.R.styleable.Window);
            return ActivityInfo.isTranslucentOrFloating(ta);
        } catch (Throwable e) { return false; } finally { if (ta != null) ta.recycle(); }
    }
    public synchronized void activityStopped(IBinder t, Bundle b, PersistableBundle p, CharSequence d) { Act a = of(t); if (a != null) a.icicle = b; if (leaving != null && pausing == a) { pausing = null; next(); } }
    public synchronized void activityDestroyed(IBinder t) { Act a = of(t); if (a != null) stack.remove(a); }
    public synchronized boolean finishActivity(IBinder t, int code, Intent data, int task) {
        Act a = of(t);
        if (a == null || a.finishing) return a != null;
        a.finishing = true;
        if (a.to != null) result(a.to, a.req, code, data, a.who);
        // a page of ours only brings an answer from another process
        if (a.back && a == resumed && !Store.ours(a.info.name) && anew()) return true;
        if (a == resumed || a == pausing) next(); else destroy(a);
        return true;
    }
    /**
     * An activity that was brought back ends before anybody has seen it: it cannot live without what its process knew. On a phone
     * that process would still be there. So the app begins anew, in a process without a past, instead of going on with what lay below.
     */
    private boolean anew() {
        for (Act b : stack) if (!b.finishing && (!b.back || b.state != NEW)) return false;
        Sys.host("open " + Boot.file);
        return true;
    }
    /** Ends this activity and those right below it that belong together; what it has just started stays. */
    public synchronized boolean finishActivityAffinity(IBinder t) {
        Act c = of(t);
        if (c == null) return false;
        for (int k = stack.indexOf(c); k >= 0; k--) { Act a = stack.get(k); if (!java.util.Objects.equals(a.info.taskAffinity, c.info.taskAffinity)) break; if (!a.finishing) { a.finishing = true; if (a != resumed && a != pausing) destroy(a); } }
        next();
        return true;
    }
    /** Whatever this one has started with that number ends. */
    public synchronized void finishSubActivity(IBinder t, String who, int req) { Act a = of(t); if (a != null) for (Act b : stack) if (b.to == a && b.req == req && java.util.Objects.equals(b.who, who)) finishActivity(b.token, 0, null, 0); }
    /** There is none, and whoever wants to know when it is away hears that. */
    public void dismissKeyguard(IBinder t, com.android.internal.policy.IKeyguardDismissCallback cb, CharSequence text) { if (cb != null) try { cb.onDismissError(); } catch (RemoteException e) { } }
    public void onBackPressedOnTaskRoot(IBinder t, IRequestFinishCallback cb) { try { cb.requestFinish(); } catch (RemoteException e) { } }

    public int startActivity(IApplicationThread c, String pkg, String feat, Intent i, String type, IBinder to, String who, int req, int flags, ProfilerInfo pi, Bundle o) { return start(i, type, to, req, who, o); }
    public int startActivityAsUser(IApplicationThread c, String pkg, String feat, Intent i, String type, IBinder to, String who, int req, int flags, ProfilerInfo pi, Bundle o, int u) { return start(i, type, to, req, who, o); }
    public int startActivityAsCaller(IApplicationThread c, String pkg, Intent i, String type, IBinder to, String who, int req, int flags, ProfilerInfo pi, Bundle o, IBinder pt, boolean ig, int u) { return start(i, type, to, req, who, o); }
    public int startActivityIntentSender(IApplicationThread c, android.content.IIntentSender s, IBinder wl, Intent fill, String type, IBinder to, String who, int req, int mask, int vals, Bundle o) { return ((Am.Pending) s).fire(0, fill, to, req, who, mask, vals, o); }
    public int startActivities(IApplicationThread c, String pkg, String feat, Intent[] is, String[] types, IBinder to, Bundle o, int u) { for (Intent i : is) start(i, null, to, -1); return 0; }
    public ComponentName getActivityClassForToken(IBinder t) { Act a = of(t); return a == null ? null : new ComponentName(a.info.packageName, a.info.name); }
    public String getPackageForToken(IBinder t) { Act a = of(t); return a == null ? null : a.info.packageName; }
    public ComponentName getCallingActivity(IBinder t) { Act a = of(t); return a == null || a.to == null ? null : new ComponentName(a.to.info.packageName, a.to.info.name); }
    public String getCallingPackage(IBinder t) { Act a = of(t); return a == null || a.to == null ? null : a.to.info.packageName; }
    public String getLaunchedFromPackage(IBinder t) { return Pm.get().app.packageName; }
    public int getLaunchedFromUid(IBinder t) { return Pm.UID; }
    public int getTaskForActivity(IBinder t, boolean root) { Act a = of(t); return a == null || root && level(t) > root() ? -1 : 1; }
    /** The root is the lowest one that stays: an activity that only showed a picture and ends does not count, nor one that does not want to be it. */
    private int root() {
        int r = 0;
        for (int i = 0; i < stack.size(); i++) { Act a = stack.get(i); if (a.finishing) continue; r = i; if ((a.info.flags & ActivityInfo.FLAG_RELINQUISH_TASK_IDENTITY) == 0) break; }
        return r;
    }
    public boolean isTopOfTask(IBinder t) { Act a = top(); return a != null && a.token == t; }
    public boolean willActivityBeVisible(IBinder t) { Act a = of(t); return a != null && !a.finishing; }
    /** The answer comes later, as on a phone: the activity is in the middle of something. */
    public void setRequestedOrientation(IBinder t, int o) { Act a = of(t); if (a == null || a.orient == o) return; a.orient = o; new Handler(Looper.getMainLooper()).post(this::follow); }
    public int getRequestedOrientation(IBinder t) { Act a = of(t); return a == null ? -1 : a.orient; }
    public boolean moveActivityTaskToBack(IBinder t, boolean non) { leave("home"); return true; }
    // ---- from one screen to the next: while pictures go from here to there both are seen, and the one in front can be seen through ----
    private static Bundle scene(Bundle o) { if (o == null) return null; ActivityOptions x = ActivityOptions.fromBundle(o); return x != null && x.getAnimationType() == ActivityOptions.ANIM_SCENE_TRANSITION ? o : null; }
    public Bundle getActivityOptions(IBinder t) { Act a = of(t); if (a == null) return null; Bundle o = a.options; a.options = null; return o; }
    public synchronized boolean convertToTranslucent(IBinder t, Bundle o) {
        Act a = of(t), under = null;
        if (a == null) return false;
        boolean was = clear(a);
        a.clear = true;
        for (int i = stack.indexOf(a) - 1; i >= 0 && under == null; i--) if (!stack.get(i).finishing) under = stack.get(i);
        IApplicationThread x = Boot.thread.getApplicationThread();
        try { if (under != null && under.state != NEW && scene(o) != null) x.scheduleOnNewActivityOptions(under.token, o); } catch (RemoteException e) { }
        if (under != null && under.state == STOPPED) {
            // it comes back, and whoever is above it hears when it has drawn itself
            under.state = PAUSED; under.visible = true;
            ClientTransaction k = tx(under);
            k.setLifecycleStateRequest(PauseActivityItem.obtain(false, false, 0, true));
            send(k);
            if (!was) { under.waits = a; Act u = under; new Handler(Looper.getMainLooper()).postDelayed(() -> { if (u.waits == a) seen(u); }, 1000); }
        } else if (!was) complete(a);
        return !was;
    }
    private synchronized void seen(Act under) { Act a = under.waits; under.waits = null; if (stack.contains(a)) complete(a); }
    private void complete(Act a) { IApplicationThread x = Boot.thread.getApplicationThread(); try { x.scheduleTranslucentConversionComplete(a.token, true); } catch (RemoteException e) { } }
    public synchronized boolean convertFromTranslucent(IBinder t) {
        Act a = of(t);
        if (a == null || !clear(a)) return false;
        a.clear = false;
        // what it covers now can stop
        if (a == resumed && !a.enters) new Handler(Looper.getMainLooper()).post(() -> { if (a == resumed && !clear(a)) cover(a); });
        return true;
    }
    public boolean navigateUpTo(IBinder t, Intent i, int code, Intent data) { return finishActivity(t, code, data, 0); }
    public ConfigurationInfo getDeviceConfigurationInfo() { ConfigurationInfo c = new ConfigurationInfo(); c.reqGlEsVersion = 0x30000; c.reqTouchScreen = 3; return c; }
    public List<ActivityManager.RunningTaskInfo> getTasks(int max) {
        ArrayList<ActivityManager.RunningTaskInfo> l = new ArrayList<>();
        Act a = top(), b = null;
        int n = 0;
        for (Act x : stack) { if (b == null) b = x; n++; }
        if (a != null && b != null) { ActivityManager.RunningTaskInfo t = new ActivityManager.RunningTaskInfo(); t.taskId = 1; t.id = 1; t.isRunning = true; t.numActivities = n; t.topActivity = new ComponentName(a.info.packageName, a.info.name); t.baseActivity = new ComponentName(b.info.packageName, b.info.name); t.baseIntent = b.intent; l.add(t); }
        return l;
    }
    /** The one task there is */
    public List<IBinder> getAppTasks(String pkg) { ArrayList<IBinder> l = new ArrayList<>(); if (top() != null) l.add(Sys.implement(Task.class)); return l; }
    public abstract static class Task extends IAppTask.Stub {
        public ActivityManager.RecentTaskInfo getTaskInfo() {
            ActivityManager.RecentTaskInfo r = new ActivityManager.RecentTaskInfo();
            for (ActivityManager.RunningTaskInfo t : me.getTasks(1)) { r.taskId = r.id = r.persistentId = t.taskId; r.isRunning = true; r.numActivities = t.numActivities; r.topActivity = t.topActivity; r.baseActivity = t.baseActivity; r.baseIntent = t.baseIntent; r.origActivity = t.baseActivity; }
            return r;
        }
        public void finishAndRemoveTask() { synchronized (me) { for (Act a : new ArrayList<>(me.stack)) if (!a.finishing) { a.finishing = true; if (a != me.resumed && a != me.pausing) me.destroy(a); } me.next(); } }
        public int startActivity(IBinder w, String pkg, String feat, Intent i, String type, Bundle o) { return me.start(i, type, null, -1, null, o); }
    }
    public ParceledListSlice getRecentTasks(int m, int f, int u) { return new ParceledListSlice<>(new ArrayList<ActivityManager.RecentTaskInfo>()); }
    public android.graphics.Point getAppTaskThumbnailSize() { return new android.graphics.Point(64, 64); }
    /** Host pressed back and no window took it. */
    void backFallback() { Act a = top(); if (a != null) finishActivity(a.token, 0, null, 0); }
}
