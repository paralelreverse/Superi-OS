package tinydroid;

import android.accounts.Account;
import android.app.IServiceConnection;
import android.content.*;
import android.content.pm.*;
import android.content.res.*;
import android.os.*;
import android.util.Log;
import com.android.internal.R;
import java.io.File;
import java.util.*;

/**
 * Keeps accounts up to date: wakes the SyncAdapter of the app when it is asked to, when an account is new, when something has changed and every
 * now and then. Like jobs, that happens while the app is open. What it wants, and what is still to be done, is written down for the next time.
 * There is none of this in an app that has nothing to do with it: `me` is null then.
 */
final class Sync {
    private static final File DIR = new File("/data/system/sync"), OFF = new File(DIR, ".off");
    private static final int FORMAT = 1, MOST = 3;
    private static final long HOUR = 3600_000, FIRST = 30_000;
    private static Sync me;
    private static File file() { return new File(DIR, Pm.get().app.packageName); }
    static synchronized Sync get() { if (me == null) { me = new Sync(); me.load(); } return me; }
    /** The app is on its way: does something wait since the last time? */
    static void begin() { if (file().exists()) get(); }
    static void gone(String pkg) { new File(DIR, pkg).delete(); }

    /** An account and what there is of it: calendars, contacts, ... */
    private static final class Place {
        final Account a; final String auth; int able = -1; boolean auto;
        long fails, until, won, lost; String why;
        Place(Account a, String auth) { this.a = a; this.auth = auth; }
    }
    private static final class Every { Place p; Bundle x; long ms, next; }
    private final class Op extends IServiceConnection.Stub {
        final Place p; final Bundle x; final long id = ++last; long from, began; Every of; ISyncAdapter s; boolean runs, over;
        final ISyncContext.Stub back = new ISyncContext.Stub() {
            public void sendHeartbeat() { }
            public void onFinished(SyncResult r) { SyncResult k = r == null ? new SyncResult() : r; h.post(() -> end(Op.this, k)); }
        };
        Op(Place p, Bundle x) { this.p = p; this.x = x; }
        public void connected(ComponentName n, IBinder b, boolean dead) {
            if (dead || b == null) { h.post(() -> end(Op.this, null)); return; }
            if (s != null || over) return;
            s = ISyncAdapter.Stub.asInterface(b);
            try { s.startSync(back, p.auth, p.a, new Bundle(x)); } catch (RemoteException | RuntimeException e) { Log.w("tinydroid", "sync of " + p.auth + ": " + e); h.post(() -> end(Op.this, null)); }
        }
    }
    private static final class Who { SyncAdapterType t; ComponentName n; }
    private final ArrayList<Place> places = new ArrayList<>();
    private final ArrayList<Every> every = new ArrayList<>();
    private final ArrayList<Op> ops = new ArrayList<>();
    private final RemoteCallbackList<ISyncStatusObserver> heard = new RemoteCallbackList<>();
    private final Handler h = new Handler(Looper.getMainLooper());
    private boolean master = !OFF.exists();
    private long last;
    private static long now() { return System.currentTimeMillis(); }

    // ---- who can do it ----
    private ArrayList<Who> who;
    private synchronized ArrayList<Who> who() {
        if (who != null) return who;
        ArrayList<Who> l = new ArrayList<>();
        PackageManager pm = ((Context) Boot.thread.getSystemContext()).getPackageManager();
        for (ResolveInfo r : Pm.get().services(new Intent("android.content.SyncAdapter"), null, PackageManager.GET_META_DATA)) {
            ServiceInfo s = r.serviceInfo;
            try (XmlResourceParser p = s.loadXmlMetaData(pm, "android.content.SyncAdapter")) {
                if (p == null) continue;
                int t;
                while ((t = p.next()) != XmlResourceParser.START_TAG && t != XmlResourceParser.END_DOCUMENT) { }
                if (!"sync-adapter".equals(p.getName())) continue;
                TypedArray a = pm.getResourcesForApplication(s.applicationInfo).obtainAttributes(android.util.Xml.asAttributeSet(p), R.styleable.SyncAdapter);
                String auth = a.getString(R.styleable.SyncAdapter_contentAuthority), type = a.getString(R.styleable.SyncAdapter_accountType);
                Who w = new Who();
                w.n = new ComponentName(s.packageName, s.name);
                if (auth != null && !auth.isEmpty() && type != null && !type.isEmpty()) w.t = new SyncAdapterType(auth, type, a.getBoolean(R.styleable.SyncAdapter_userVisible, true), a.getBoolean(R.styleable.SyncAdapter_supportsUploading, true),
                    a.getBoolean(R.styleable.SyncAdapter_isAlwaysSyncable, false), a.getBoolean(R.styleable.SyncAdapter_allowParallelSyncs, false), a.getString(R.styleable.SyncAdapter_settingsActivity), s.packageName);
                a.recycle();
                if (w.t != null) l.add(w);
            } catch (Exception e) { Log.w("tinydroid", "sync adapter " + s.name + ": " + e); }
        }
        return who = l;
    }
    private Who who(Account a, String auth) { for (Who w : who()) if (w.t.accountType.equals(a.type) && w.t.authority.equals(auth)) return w; return null; }
    SyncAdapterType[] types() { ArrayList<SyncAdapterType> l = new ArrayList<>(); for (Who w : who()) l.add(w.t); return l.toArray(new SyncAdapterType[0]); }
    String[] packages(String auth) { TreeSet<String> l = new TreeSet<>(); for (Who w : who()) if (w.t.authority.equals(auth)) l.add(w.n.getPackageName()); return l.toArray(new String[0]); }

    // ---- what the app wants ----
    private synchronized Place find(Account a, String auth, boolean make) {
        for (Place p : places) if (p.a.equals(a) && p.auth.equals(auth)) return p;
        if (!make) return null;
        Place p = new Place(a, auth);
        places.add(p);
        return p;
    }
    /** What listeners are told: 1 settings, 2 something waits, 4 something runs, 8 how it went */
    private void tell(int what) {
        h.post(() -> { synchronized (heard) { for (int i = heard.beginBroadcast() - 1; i >= 0; i--) if (((Integer) heard.getBroadcastCookie(i) & what) != 0) try { heard.getBroadcastItem(i).onStatusChanged(what); } catch (RemoteException e) { } heard.finishBroadcast(); } });
    }
    void listen(int mask, ISyncStatusObserver o) { if (o != null) heard.register(o, mask); }
    void unlisten(ISyncStatusObserver o) { if (o != null) heard.unregister(o); }
    boolean master() { return master; }
    void master(boolean on) {
        if (master == on) return;
        master = on;
        if (on) OFF.delete(); else Apps.write(OFF, new byte[0]);
        if (on) ask(null, null, new Bundle());
        tell(1);
        Am.get().broadcastIntentWithFeature(null, null, new Intent("com.android.sync.SYNC_CONN_STATUS_CHANGED"), null, null, 0, null, null, null, 0, null, false, false, 0);
    }
    /** Whoever has nobody for it cannot be kept up to date. */
    int able(Account a, String auth) { Place p = find(a, auth, false); if (p != null && p.able == 0 || who(a, auth) == null) return 0; return p == null ? -1 : p.able; }
    void able(Account a, String auth, int n) {
        n = Math.max(-1, Math.min(n, 1));
        Place p = find(a, auth, true);
        if (p.able == n) return;
        p.able = n;
        save();
        if (n > 0) ask(a, auth, new Bundle());
        tell(1);
    }
    boolean auto(Account a, String auth) { Place p = find(a, auth, false); return p != null && p.auto; }
    void auto(Account a, String auth, boolean on) {
        Place p = find(a, auth, true);
        if (p.auto == on) return;
        p.auto = on;
        save();
        if (on) ask(a, auth, new Bundle());
        tell(1);
    }
    List<PeriodicSync> every(Account a, String auth) { ArrayList<PeriodicSync> l = new ArrayList<>(); synchronized (this) { for (Every e : every) if (e.p.a.equals(a) && e.p.auth.equals(auth)) l.add(new PeriodicSync(a, auth, new Bundle(e.x), e.ms / 1000, 0)); } return l; }
    void every(Account a, String auth, Bundle x, long s) {
        Place p = find(a, auth, true);
        long ms = Math.max(s * 1000, HOUR);
        synchronized (this) {
            Every e = null;
            for (Every o : every) if (o.p == p && PeriodicSync.syncExtrasEquals(o.x, x)) e = o;
            if (e == null) { e = new Every(); e.p = p; e.x = new Bundle(x); every.add(e); } else if (e.ms == ms) return;
            e.ms = ms; e.next = now() + ms;
        }
        save(); wake(0); tell(1);
    }
    void never(Account a, String auth, Bundle x) {
        boolean any;
        synchronized (this) { any = every.removeIf(e -> e.p.a.equals(a) && e.p.auth.equals(auth) && PeriodicSync.syncExtrasEquals(e.x, x)); }
        if (any) { save(); tell(1); }
    }

    // ---- to do ----
    private static boolean is(Bundle x, String k) { return x.getBoolean(k, false); }
    private static boolean there(Account a) { return Arrays.asList(Accounts.get().getAccountsAsUser(a.type, 0, null)).contains(a); }
    private void add(Place p, Bundle x, long in) {
        synchronized (this) {
            long at = now() + in;
            for (Op o : ops) if (!o.runs && o.p == p && o.of == null && PeriodicSync.syncExtrasEquals(o.x, x)) { o.from = Math.min(o.from, at); wake(0); return; }
            Op o = new Op(p, x);
            o.from = at;
            ops.add(o);
        }
        tell(2); wake(0);
    }
    /** `a`, `auth`: null for all of them */
    void ask(Account a, String auth, Bundle x) { ask(a, auth, x, 0); }
    private void ask(Account a, String auth, Bundle more, long in) {
        Bundle x = new Bundle(more);
        boolean manual = is(x, ContentResolver.SYNC_EXTRAS_MANUAL);
        if (manual) { x.putBoolean(ContentResolver.SYNC_EXTRAS_IGNORE_BACKOFF, true); x.putBoolean(ContentResolver.SYNC_EXTRAS_IGNORE_SETTINGS, true); }
        for (Who w : who()) {
            if (auth != null && !w.t.authority.equals(auth) || a != null && !w.t.accountType.equals(a.type)) continue;
            if (is(x, ContentResolver.SYNC_EXTRAS_UPLOAD) && !w.t.supportsUploading()) continue;
            for (Account b : a != null ? new Account[] { a } : Accounts.get().getAccountsAsUser(w.t.accountType, 0, null)) {
                Place p = find(b, w.t.authority, true);
                if (p.able < 0 && w.t.isAlwaysSyncable()) p.able = 1;
                if (p.able == 0) continue;
                // a new one is prepared first
                if (p.able < 0) { Bundle i = new Bundle(); i.putBoolean(ContentResolver.SYNC_EXTRAS_INITIALIZE, true); add(p, i, in); continue; }
                if (is(x, ContentResolver.SYNC_EXTRAS_IGNORE_SETTINGS) || master && p.auto) add(p, x, in);
            }
        }
    }
    /** Accounts of the app have come, or gone. */
    static void changed(Account came, Account went) {
        if (went != null && me != null) me.forget(went);
        if (came != null && (me != null || !Pm.get().services(new Intent("android.content.SyncAdapter"), null, 0).isEmpty())) get().ask(came, null, new Bundle());
    }
    private void forget(Account a) {
        cancel(a, null, null);
        synchronized (this) { every.removeIf(e -> e.p.a.equals(a)); places.removeIf(p -> p.a.equals(a)); }
        save();
    }
    /** Something of the app's has changed and wants to go up: not at once, since more will follow. */
    static void local(android.net.Uri[] us) { if (me != null) for (android.net.Uri u : us) if (u.getAuthority() != null) { Bundle x = new Bundle(); x.putBoolean(ContentResolver.SYNC_EXTRAS_UPLOAD, true); me.ask(null, u.getAuthority(), x, FIRST); } }
    /** `x`: only those with exactly that, or null */
    void cancel(Account a, String auth, Bundle x) {
        ArrayList<Op> l = new ArrayList<>();
        synchronized (this) { for (Op o : ops) if ((a == null || o.p.a.equals(a)) && (auth == null || o.p.auth.equals(auth)) && (x == null || PeriodicSync.syncExtrasEquals(o.x, x))) l.add(o); }
        for (Op o : l) { if (o.runs && o.s != null) try { o.s.cancelSync(o.back); } catch (RemoteException | RuntimeException e) { } drop(o); }
        if (!l.isEmpty()) { tell(2); wake(0); }
    }
    synchronized boolean runs(Account a, String auth) { for (Op o : ops) if (o.runs && o.p.a.equals(a) && o.p.auth.equals(auth)) return true; return false; }
    synchronized boolean waits(Account a, String auth) { for (Op o : ops) if (!o.runs && o.p.a.equals(a) && o.p.auth.equals(auth)) return true; return false; }
    synchronized List<SyncInfo> current() { ArrayList<SyncInfo> l = new ArrayList<>(); for (Op o : ops) if (o.runs) l.add(new SyncInfo(places.indexOf(o.p), o.p.a, o.p.auth, o.began)); return l; }
    synchronized SyncStatusInfo status(Account a, String auth) {
        Place p = find(a, auth, false);
        if (p == null) return null;
        SyncStatusInfo s = new SyncStatusInfo(places.indexOf(p));
        s.pending = waits(a, auth); s.lastSuccessTime = p.won; s.lastFailureTime = p.lost; s.lastFailureMesg = p.why; s.initialize = p.able < 0;
        return s;
    }

    private final Runnable pump = this::pump;
    private void wake(long ms) { h.removeCallbacks(pump); h.postDelayed(pump, ms); }
    private void pump() {
        long t = now(), next = Long.MAX_VALUE;
        ArrayList<Op> go = new ArrayList<>(), gone = new ArrayList<>();
        synchronized (this) {
            for (Every e : every) {
                if (t >= e.next) { e.next = t + e.ms; Op o = new Op(e.p, e.x); o.of = e; o.from = t; boolean twice = false; for (Op q : ops) twice |= q.of == e; if (!twice) ops.add(o); }
                next = Math.min(next, e.next - t);
            }
            int n = 0;
            for (Op o : ops) if (o.runs) n++;
            for (Op o : ops) {
                if (o.runs) { if (t - o.began > HOUR / 2) gone.add(o); continue; }
                Who w = who(o.p.a, o.p.auth);
                boolean set = is(o.x, ContentResolver.SYNC_EXTRAS_IGNORE_SETTINGS) || is(o.x, ContentResolver.SYNC_EXTRAS_INITIALIZE) || master && o.p.auto;
                if (w == null || o.p.able == 0 || !set || !there(o.p.a)) { gone.add(o); continue; }
                long at = is(o.x, ContentResolver.SYNC_EXTRAS_IGNORE_BACKOFF) ? o.from : Math.max(o.from, o.p.until);
                if (t < at) { next = Math.min(next, at - t); continue; }
                if (!Misc.online() && !is(o.x, ContentResolver.SYNC_EXTRAS_INITIALIZE)) { next = Math.min(next, 15_000); continue; }
                boolean busy = n >= MOST;
                for (Op q : ops) busy |= q.runs && q.p.auth.equals(o.p.auth) && q.p.a.type.equals(o.p.a.type) && (q.p == o.p || !w.t.allowParallelSyncs());
                if (busy) continue;
                n++; o.runs = true; o.began = t;
                go.add(o);
            }
        }
        for (Op o : gone) { if (o.s != null) try { o.s.cancelSync(o.back); } catch (RemoteException | RuntimeException e) { } drop(o); }
        for (Op o : go) {
            Am am = Am.get();
            if (am.bindIsolatedService(am.app, null, new Intent("android.content.SyncAdapter").setComponent(who(o.p.a, o.p.auth).n), null, o, Context.BIND_AUTO_CREATE, null, Pm.get().app.packageName, 0) == 0) end(o, null);
        }
        if (!go.isEmpty() || !gone.isEmpty()) { tell(2); tell(4); }
        if (next != Long.MAX_VALUE) wake(Math.min(Math.max(next, 10), HOUR));
    }
    /** It is over, one way or another. */
    private boolean drop(Op o) {
        synchronized (this) { if (o.over) return false; o.over = true; ops.remove(o); }
        if (o.runs) { Am.get().unbindService(o); tell(4); }
        return true;
    }
    /** `r` null: nobody was there */
    private void end(Op o, SyncResult r) {
        if (!drop(o)) return;
        Place p = o.p;
        long t = now();
        boolean ok = r != null && !r.hasError() && !r.syncAlreadyInProgress;
        if (ok) { p.won = t; p.fails = p.until = 0; p.why = null; } else { p.lost = t; p.why = ContentResolver.syncErrorToString(r == null ? ContentResolver.SYNC_ERROR_INTERNAL : r.syncAlreadyInProgress ? 1 : r.stats.numAuthExceptions > 0 ? 2 : r.stats.numIoExceptions > 0 ? 3 : r.stats.numParseExceptions > 0 ? 4 : r.stats.numConflictDetectedExceptions > 0 ? 5 : r.tooManyDeletions ? 6 : r.tooManyRetries ? 7 : 8); }
        if (r != null && r.delayUntil > 0) p.until = Math.max(p.until, r.delayUntil * 1000);
        // once more, as a phone does it: at once if there is more to do, later and later if the other side does not answer
        Bundle x = new Bundle(o.x);
        x.remove(ContentResolver.SYNC_EXTRAS_IGNORE_BACKOFF);
        if (r == null || ok && !r.fullSyncRequested) { }
        else if (is(x, ContentResolver.SYNC_EXTRAS_DO_NOT_RETRY) && !r.syncAlreadyInProgress) { }
        else if (r.syncAlreadyInProgress) add(p, x, 10_000);
        else if (is(x, ContentResolver.SYNC_EXTRAS_UPLOAD)) { x.remove(ContentResolver.SYNC_EXTRAS_UPLOAD); add(p, x, 0); }
        else if (r.tooManyRetries) { }
        else if (r.fullSyncRequested || r.madeSomeProgress()) add(p, x, 0);
        else if (r.hasSoftError()) { p.fails = Math.min(p.fails == 0 ? FIRST : p.fails * 2, HOUR); p.until = Math.max(p.until, t + p.fails); add(p, x, 0); }
        save();
        tell(8); wake(0);
    }

    // ---- the file ----
    private void load() {
        File f = file();
        if (!f.exists()) return;
        Parcel p = Parcel.obtain();
        try {
            byte[] b = java.nio.file.Files.readAllBytes(f.toPath());
            p.unmarshall(b, 0, b.length); p.setDataPosition(0);
            if (p.readInt() != FORMAT) return;
            for (int n = p.readInt(); n > 0; n--) { Place x = new Place(new Account(p.readString(), p.readString()), p.readString()); x.able = p.readInt(); x.auto = p.readInt() != 0; x.fails = p.readLong(); x.until = p.readLong(); x.won = p.readLong(); x.lost = p.readLong(); x.why = p.readString(); places.add(x); }
            for (int n = p.readInt(); n > 0; n--) { Every e = new Every(); e.p = places.get(p.readInt()); e.ms = p.readLong(); e.next = p.readLong(); e.x = p.readBundle(); every.add(e); }
            for (int n = p.readInt(); n > 0; n--) { Place x = places.get(p.readInt()); long at = p.readLong(); Op o = new Op(x, p.readBundle()); o.from = at; ops.add(o); }
        } catch (Exception e) { Log.w("tinydroid", "sync: " + e); places.clear(); every.clear(); ops.clear(); } finally { p.recycle(); }
        // the app has other things to do first
        if (!every.isEmpty() || !ops.isEmpty()) wake(4000);
    }
    /** The app is left. */
    static void leave() { if (me != null) me.save(); }
    private synchronized void save() {
        if (Pm.get().home()) return;
        // what nobody has said anything about is as it would be without a line for it
        places.removeIf(x -> { if (x.able >= 0 || x.auto || x.won != 0 || x.lost != 0) return false; for (Every e : every) if (e.p == x) return false; for (Op o : ops) if (o.p == x) return false; return true; });
        if (places.isEmpty()) { file().delete(); return; }
        Parcel p = Parcel.obtain();
        p.writeInt(FORMAT); p.writeInt(places.size());
        for (Place x : places) { p.writeString(x.a.name); p.writeString(x.a.type); p.writeString(x.auth); p.writeInt(x.able); p.writeInt(x.auto ? 1 : 0); p.writeLong(x.fails); p.writeLong(x.until); p.writeLong(x.won); p.writeLong(x.lost); p.writeString(x.why); }
        p.writeInt(every.size());
        for (Every e : every) { p.writeInt(places.indexOf(e.p)); p.writeLong(e.ms); p.writeLong(e.next); p.writeBundle(e.x); }
        ArrayList<Op> l = new ArrayList<>();
        for (Op o : ops) if (o.of == null) l.add(o);
        p.writeInt(l.size());
        for (Op o : l) { p.writeInt(places.indexOf(o.p)); p.writeLong(o.from); p.writeBundle(o.x); }
        Apps.write(file(), p.marshall());
        p.recycle();
    }
}
