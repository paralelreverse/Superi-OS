// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.app.AppOpsManager;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageParser;
import android.os.*;
import com.android.internal.app.*;
import java.io.File;
import java.nio.file.Files;
import java.util.*;

/** What an app may do beyond its permissions. The platform says what holds for everybody; `appops set` says otherwise about one app, and that stays. */
public abstract class Ops extends IAppOpsService.Stub {
    static Ops get() { return (Ops) Services.get("appops"); }
    private static final File FILE = new File("/data/system/appops");
    /** "<package> <number>" to what somebody has chosen */
    private TreeMap<String, Integer> set;
    /** How often "<package> <number>" is going on right now */
    private final HashMap<String, Integer> busy = new HashMap<>();
    /** Who wants to hear about which operations (null: all) of which app (null: any) */
    private static final class Ear { final int[] ops; final String pkg; final IInterface to; Ear(int[] o, String p, IInterface t) { ops = o; pkg = p; to = t; } boolean hears(int op, String p) { if (pkg != null && !pkg.equals(p)) return false; if (ops == null) return true; for (int x : ops) if (x == op) return true; return false; } }
    private final ArrayList<Ear> ears = new ArrayList<>();
    private Handler h;

    private synchronized TreeMap<String, Integer> set() {
        if (set != null) return set;
        set = new TreeMap<>();
        if (FILE.exists()) try { for (String l : Files.readAllLines(FILE.toPath())) { String[] w = l.split(" "); if (w.length == 3) set.put(w[0] + " " + w[1], Integer.parseInt(w[2])); } } catch (java.io.IOException | NumberFormatException e) { }
        return set;
    }
    private void save() { StringBuilder s = new StringBuilder(); for (Map.Entry<String, Integer> e : set.entrySet()) s.append(e.getKey()).append(' ').append(e.getValue()).append('\n'); if (s.length() == 0) FILE.delete(); else Apps.write(FILE, s.toString().getBytes()); }
    /** Neither the one who asks nor this thread may stand in each other's way. */
    private interface Tell { void now(IInterface to) throws RemoteException; }
    private void tell(Class<?> kind, int op, String pkg, Tell t) {
        ArrayList<Ear> l = new ArrayList<>();
        synchronized (this) { for (Ear e : ears) if (kind.isInstance(e.to) && e.hears(op, pkg)) l.add(e); if (l.isEmpty()) return; if (h == null) { HandlerThread x = new HandlerThread("appops"); x.start(); h = new Handler(x.getLooper()); } }
        h.post(() -> { for (Ear e : l) try { t.now(e.to); } catch (RemoteException x) { } });
    }
    private synchronized void ear(int[] ops, String pkg, IInterface to) { if (to != null) ears.add(new Ear(ops, pkg, to)); }
    private synchronized void deaf(IInterface to) { ears.removeIf(e -> to != null && e.to.asBinder() == to.asBinder()); }
    /** For the system and for the shell only */
    private static void may() { if (Binder.getCallingUid() != 1000 && !Probe.may("android.permission.MANAGE_APP_OPS_MODES")) throw new SecurityException("Neither user " + Binder.getCallingUid() + " nor current process has android.permission.MANAGE_APP_OPS_MODES."); }

    /** What holds as long as nobody says otherwise */
    private int plain(int op, String p) {
        Pm m = Pm.get();
        PackageParser.Package a = p == null ? null : m.pkg(p);
        if (a == null || "android".equals(p)) return AppOpsManager.MODE_ALLOWED;
        if (op == AppOpsManager.OP_LEGACY_STORAGE) {
            ApplicationInfo i = a.applicationInfo;
            return i.targetSdkVersion < 29 || i.targetSdkVersion < 30 && i.hasRequestedLegacyExternalStorage() ? AppOpsManager.MODE_ALLOWED : AppOpsManager.MODE_IGNORED;
        }
        // the app that somebody has chosen for messages, and no other
        if (op == AppOpsManager.OP_WRITE_SMS && p.equals(Roles.holder(Roles.SMS))) return AppOpsManager.MODE_ALLOWED;
        String s = AppOpsManager.opToPermission(op);
        // whoever may not use the camera at all may not do so here either; all the rest is up to who asks
        if (s != null && Pm.dangerous(s) && a.requestedPermissions.contains(s) && m.perm(s, p) != 0) return AppOpsManager.MODE_IGNORED;
        int d = AppOpsManager.opToDefaultMode(op);
        return op == AppOpsManager.OP_MANAGE_EXTERNAL_STORAGE && d == AppOpsManager.MODE_DEFAULT ? m.perm(s, p) == 0 ? AppOpsManager.MODE_ALLOWED : AppOpsManager.MODE_ERRORED : d;
    }
    synchronized int mode(int op, String p) {
        if (op < 0 || op >= AppOpsManager._NUM_OP) throw new IllegalArgumentException("Bad operation #" + op);
        Integer m = set().get(p + " " + AppOpsManager.opToSwitch(op));
        return m != null ? m : plain(op, p);
    }
    /** @param mode -1: as if nobody had ever said anything */
    void mode(int op, String p, int mode) {
        int s = AppOpsManager.opToSwitch(op);
        synchronized (this) {
            int old = mode(op, p);
            if (mode < 0) set().remove(p + " " + s); else set().put(p + " " + s, mode);
            save();
            if (old == mode(op, p)) return;
        }
        int uid = uid(p);
        for (int i = 0; i < AppOpsManager._NUM_OP; i++) if (AppOpsManager.opToSwitch(i) == s) { int o = i; tell(IAppOpsCallback.class, i, p, e -> ((IAppOpsCallback) e).opChanged(o, uid, p)); }
    }
    static int uid(String p) { PackageParser.Package a = Pm.get().pkg(p); return a == null ? -1 : a.applicationInfo.uid; }
    /** What somebody has said about an app: number and mode */
    synchronized TreeMap<Integer, Integer> said(String p) { TreeMap<Integer, Integer> r = new TreeMap<>(); for (Map.Entry<String, Integer> e : set().entrySet()) if (e.getKey().startsWith(p + " ")) r.put(Integer.parseInt(e.getKey().substring(p.length() + 1)), e.getValue()); return r; }

    public int checkPackage(int uid, String p) { return uid(p) == uid ? 0 : AppOpsManager.MODE_ERRORED; }
    public int checkOperation(int op, int uid, String p) { int m = uid(p) >= 0 && uid(p) != uid ? AppOpsManager.MODE_ERRORED : mode(op, p); return m == AppOpsManager.MODE_FOREGROUND ? 0 : m; }
    public int checkOperationRaw(int op, int uid, String p) { return mode(op, p); }
    public int checkAudioOperation(int op, int usage, int uid, String p) { return checkOperation(op, uid, p); }
    public int noteOperation(int op, int uid, String p, String f, boolean async, String msg, boolean stack) {
        int m = checkOperation(op, uid, p);
        tell(IAppOpsNotedCallback.class, op, p, e -> ((IAppOpsNotedCallback) e).opNoted(op, uid, p, m));
        return m;
    }
    public int noteProxyOperation(int op, int uid, String p, String f, int proxy, String by, String byF, boolean async, String msg, boolean stack) { return /* the shell, which comes in the name of the app that runs */ uid < 10000 ? AppOpsManager.MODE_ALLOWED : checkOperation(op, uid, p); }
    public int startOperation(IBinder t, int op, int uid, String p, String f, boolean ifDefault, boolean async, String msg, boolean stack) {
        int m = checkOperation(op, uid, p);
        if (m == 0 || ifDefault && m == AppOpsManager.MODE_DEFAULT) {
            boolean first;
            synchronized (this) { first = busy.merge(p + " " + op, 1, Integer::sum) == 1; }
            if (first) tell(IAppOpsActiveCallback.class, op, p, e -> ((IAppOpsActiveCallback) e).opActiveChanged(op, uid, p, true));
        }
        return m;
    }
    public void finishOperation(IBinder t, int op, int uid, String p, String f) {
        boolean last;
        synchronized (this) { Integer n = busy.get(p + " " + op); if (n == null) return; last = n == 1; if (last) busy.remove(p + " " + op); else busy.put(p + " " + op, n - 1); }
        if (last) tell(IAppOpsActiveCallback.class, op, p, e -> ((IAppOpsActiveCallback) e).opActiveChanged(op, uid, p, false));
    }
    public synchronized boolean isOperationActive(int op, int uid, String p) { return busy.containsKey(p + " " + op); }
    public int permissionToOpCode(String s) { return AppOpsManager.permissionToOpCode(s); }
    public void setMode(int op, int uid, String p, int mode) { may(); mode(op, p, mode); }
    public void setUidMode(int op, int uid, int mode) { may(); String[] l = Pm.get().getPackagesForUid(uid); if (l != null) for (String p : l) mode(op, p, mode); }
    public void resetAllModes(int user, String p) { may(); reset(p); }
    void reset(String p) { ArrayList<String> l = new ArrayList<>(); synchronized (this) { for (String k : set().keySet()) if (p == null || k.startsWith(p + " ")) l.add(k); } for (String k : l) { int i = k.indexOf(' '); mode(Integer.parseInt(k.substring(i + 1)), k.substring(0, i), -1); } }
    public void startWatchingMode(int op, String p, IAppOpsCallback c) { ear(op < 0 ? null : new int[] { op }, p, c); }
    public void startWatchingModeWithFlags(int op, String p, int f, IAppOpsCallback c) { startWatchingMode(op, p, c); }
    public void stopWatchingMode(IAppOpsCallback c) { deaf(c); }
    public void startWatchingActive(int[] ops, IAppOpsActiveCallback c) { ear(ops, null, c); }
    public void stopWatchingActive(IAppOpsActiveCallback c) { deaf(c); }
    public void startWatchingNoted(int[] ops, IAppOpsNotedCallback c) { ear(ops, null, c); }
    public void stopWatchingNoted(IAppOpsNotedCallback c) { deaf(c); }
}
