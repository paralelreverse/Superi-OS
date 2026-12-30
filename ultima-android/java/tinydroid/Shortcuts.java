// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.*;
import android.content.pm.*;
import android.text.format.DateUtils;
import java.util.*;

/** Shortcuts that an app makes for its icon: it finds them again as long as it runs. No home screen shows them, so their pictures are not kept. */
public abstract class Shortcuts extends IShortcutService.Stub {
    private static final int MOST = 15;
    private final LinkedHashMap<String, ShortcutInfo> all = new LinkedHashMap<>();

    private static ShortcutInfo kept(ShortcutInfo s) {
        if (!s.isEnabled()) throw new IllegalArgumentException("Shortcut ID=" + s.getId() + ": disabled shortcuts cannot be published");
        ShortcutInfo r = s.clone(ShortcutInfo.CLONE_REMOVE_FOR_CREATOR);
        if (r.getActivity() == null) for (ResolveInfo i : Pm.get().activities(new Intent(Intent.ACTION_MAIN).addCategory(Intent.CATEGORY_LAUNCHER).setPackage(Pm.get().app.packageName), null, 0)) { r.setActivity(new ComponentName(i.activityInfo.packageName, i.activityInfo.name)); break; }
        r.enforceMandatoryFields(false);
        r.addFlags(ShortcutInfo.FLAG_DYNAMIC);
        r.setTimestamp(System.currentTimeMillis());
        return r;
    }
    private static List<ShortcutInfo> list(ParceledListSlice l) { ArrayList<ShortcutInfo> r = new ArrayList<>(); for (Object o : l.getList()) r.add(kept((ShortcutInfo) o)); return r; }
    private void room(int more) { if (more > MOST) throw new IllegalArgumentException("Max number of dynamic shortcuts exceeded"); }

    // (the lists belong to the app: they are read before the lock is taken)
    public boolean setDynamicShortcuts(String pkg, ParceledListSlice l, int user) { List<ShortcutInfo> n = list(l); room(n.size()); synchronized (this) { all.clear(); for (ShortcutInfo s : n) all.put(s.getId(), s); return true; } }
    public boolean addDynamicShortcuts(String pkg, ParceledListSlice l, int user) { return add(list(l)); }
    private synchronized boolean add(List<ShortcutInfo> n) {
        HashSet<String> ids = new HashSet<>(all.keySet());
        for (ShortcutInfo s : n) ids.add(s.getId());
        room(ids.size());
        for (ShortcutInfo s : n) all.put(s.getId(), s);
        return true;
    }
    /** Makes room for itself: the one of the lowest rank goes. */
    public synchronized void pushDynamicShortcut(String pkg, ShortcutInfo s, int user) {
        ShortcutInfo n = kept(s), last = null;
        if (!all.containsKey(n.getId()) && all.size() >= MOST) { for (ShortcutInfo x : all.values()) if (last == null || x.getRank() >= last.getRank()) last = x; all.remove(last.getId()); }
        all.put(n.getId(), n);
    }
    public boolean updateShortcuts(String pkg, ParceledListSlice l, int user) { return update(new ArrayList<Object>(l.getList())); }
    private synchronized boolean update(List<Object> l) {
        for (Object o : l) { ShortcutInfo s = (ShortcutInfo) o, old = all.get(s.getId()); if (old == null) continue; old.copyNonNullFieldsFrom(s); old.clearIcon(); old.setTimestamp(System.currentTimeMillis()); }
        return true;
    }
    private synchronized void away(Object[] ids) { for (Object i : ids) all.remove(i); }
    public void removeDynamicShortcuts(String pkg, List ids, int user) { away(ids.toArray()); }
    public void removeLongLivedShortcuts(String pkg, List ids, int user) { away(ids.toArray()); }
    public synchronized void removeAllDynamicShortcuts(String pkg, int user) { all.clear(); }
    /** Only a pinned one would stay to say that it is off. */
    public void disableShortcuts(String pkg, List ids, CharSequence why, int res, int user) { away(ids.toArray()); }
    public synchronized ParceledListSlice getShortcuts(String pkg, int which, int user) {
        ArrayList<ShortcutInfo> l = new ArrayList<>();
        if ((which & ShortcutManager.FLAG_MATCH_DYNAMIC) != 0) for (ShortcutInfo s : all.values()) l.add(s.clone(ShortcutInfo.CLONE_REMOVE_FOR_CREATOR));
        return new ParceledListSlice<>(l);
    }
    public int getMaxShortcutCountPerActivity(String pkg, int user) { return MOST; }
    public int getRemainingCallCount(String pkg, int user) { return 10; }
    public long getRateLimitResetTime(String pkg, int user) { return System.currentTimeMillis() + DateUtils.DAY_IN_MILLIS; }
    /** 48 dp, as on other devices with little memory */
    public int getIconMaxDimensions(String pkg, int user) { return 48 * Sys.display()[2] / 160; }
}
