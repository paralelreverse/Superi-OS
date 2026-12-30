// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.app.*;
import android.content.pm.ParceledListSlice;
import android.os.*;
import android.service.notification.StatusBarNotification;
import android.util.ArrayMap;
import java.io.File;
import java.nio.file.Files;
import java.util.*;

/** Channels for notifications stay with an app, as Android keeps them. The notifications themselves are there while the app is: a dot in the status bar, and a list below it (Shade). */
public abstract class Notes extends INotificationManager.Stub {
    private ArrayMap<String, NotificationChannel> chans; private ArrayMap<String, NotificationChannelGroup> groups;

    private static File file() { return new File("/data/user_de/0/" + Pm.get().app.packageName, "channels"); }
    private void load() {
        if (chans != null) return;
        chans = new ArrayMap<>(); groups = new ArrayMap<>();
        File f = file();
        if (!f.exists()) return;
        Parcel p = Parcel.obtain();
        try {
            byte[] b = Files.readAllBytes(f.toPath());
            p.unmarshall(b, 0, b.length); p.setDataPosition(0);
            for (NotificationChannelGroup g : p.createTypedArrayList(NotificationChannelGroup.CREATOR)) groups.put(g.getId(), g);
            for (NotificationChannel c : p.createTypedArrayList(NotificationChannel.CREATOR)) chans.put(c.getId(), c);
        } catch (java.io.IOException | RuntimeException e) { chans.clear(); groups.clear(); } finally { p.recycle(); }
    }
    private void save() {
        Parcel p = Parcel.obtain();
        p.writeTypedList(new ArrayList<>(groups.values())); p.writeTypedList(new ArrayList<>(chans.values()));
        Apps.write(file(), p.marshall());
        p.recycle();
    }
    private NotificationChannel find(String id) { load(); NotificationChannel c = chans.get(id); return c == null || c.isDeleted() ? null : c; }
    private ArrayList<NotificationChannel> list() { load(); ArrayList<NotificationChannel> l = new ArrayList<>(); for (NotificationChannel c : chans.values()) if (!c.isDeleted()) l.add(c); return l; }
    private NotificationChannelGroup full(NotificationChannelGroup g) { NotificationChannelGroup r = g.clone(); ArrayList<NotificationChannel> l = new ArrayList<>(); for (NotificationChannel c : list()) if (g.getId().equals(c.getGroup())) l.add(c); r.setChannels(l); return r; }

    public synchronized void createNotificationChannels(String p, ParceledListSlice l) {
        load();
        for (Object o : l.getList()) {
            NotificationChannel c = (NotificationChannel) o, old = chans.get(c.getId());
            if (c.getName() == null || c.getName().length() == 0) throw new IllegalArgumentException();
            if (c.getGroup() != null && !groups.containsKey(c.getGroup())) throw new IllegalArgumentException("NotificationChannelGroup doesn't exist");
            if (c.getImportance() < NotificationManager.IMPORTANCE_NONE || c.getImportance() > NotificationManager.IMPORTANCE_MAX) throw new IllegalArgumentException("Invalid importance level");
            if (old != null) {
                // what the user could have changed stays, even if it had been deleted; the app may only make it quieter
                old.setDeleted(false); old.setName(c.getName().toString()); old.setDescription(c.getDescription());
                if (old.getGroup() == null) old.setGroup(c.getGroup());
                if (old.getUserLockedFields() == 0 && c.getImportance() < old.getImportance()) old.setImportance(c.getImportance());
                continue;
            }
            // a copy: the app may go on changing its own
            Parcel q = Parcel.obtain();
            c.writeToParcel(q, 0); q.setDataPosition(0); c = NotificationChannel.CREATOR.createFromParcel(q); q.recycle();
            c.setBlockable(false); c.unlockFields(c.getUserLockedFields()); c.setOriginalImportance(c.getImportance());
            if (c.getLockscreenVisibility() == Notification.VISIBILITY_PUBLIC) c.setLockscreenVisibility(android.service.notification.NotificationListenerService.Ranking.VISIBILITY_NO_OVERRIDE);
            chans.put(c.getId(), c);
        }
        save();
    }
    public synchronized void createNotificationChannelGroups(String p, ParceledListSlice l) { load(); for (Object o : l.getList()) { NotificationChannelGroup g = (NotificationChannelGroup) o; groups.put(g.getId(), g.clone()); } save(); }
    public synchronized NotificationChannel getNotificationChannel(String p, int user, String q, String id) { return find(id); }
    public synchronized ParceledListSlice getNotificationChannels(String p, String q, int user) { return new ParceledListSlice<>(list()); }
    public synchronized NotificationChannel getConversationNotificationChannel(String p, int user, String q, String id, boolean parent, String talk) { for (NotificationChannel c : list()) if (id.equals(c.getParentChannelId()) && talk != null && talk.equals(c.getConversationId())) return c; return parent ? find(id) : null; }
    public synchronized void deleteNotificationChannel(String p, String id) { NotificationChannel c = find(id); if (c != null) { c.setDeleted(true); save(); } }
    public synchronized NotificationChannelGroup getNotificationChannelGroup(String p, String id) { load(); NotificationChannelGroup g = groups.get(id); return g == null ? null : full(g); }
    public synchronized ParceledListSlice getNotificationChannelGroups(String p) { load(); ArrayList<NotificationChannelGroup> l = new ArrayList<>(); for (NotificationChannelGroup g : groups.values()) l.add(full(g)); return new ParceledListSlice<>(l); }
    public synchronized void deleteNotificationChannelGroup(String p, String id) { load(); if (groups.remove(id) == null) return; for (NotificationChannel c : chans.values()) if (id.equals(c.getGroup())) c.setDeleted(true); save(); }

    public boolean areNotificationsEnabled(String p) { return true; }
    public boolean areNotificationsEnabledForPackage(String p, int uid) { return true; }
    /** 0 would mean that the user has switched them off. */
    public int getPackageImportance(String p) { return NotificationManager.IMPORTANCE_UNSPECIFIED; }
    public NotificationManager.Policy getNotificationPolicy(String p) { return new NotificationManager.Policy(0, 0, 0); }
    public NotificationManager.Policy getConsolidatedNotificationPolicy() { return new NotificationManager.Policy(0, 0, 0); }

    // ---- what is shown ----
    private static final int MOST = 25;
    private static final ArrayList<StatusBarNotification> shown = new ArrayList<>();
    static List<StatusBarNotification> shown() { synchronized (shown) { return new ArrayList<>(shown); } }
    private static int find(int id, String tag) { for (int i = 0; i < shown.size(); i++) if (shown.get(i).getId() == id && Objects.equals(shown.get(i).getTag(), tag)) return i; return -1; }
    private static void changed() { Sys.host("notes " + shown.size()); new Handler(Looper.getMainLooper()).post(Shade::changed); }
    static void gone(StatusBarNotification s) { synchronized (shown) { if (!shown.remove(s)) return; } changed(); }
    /** From the runtime: somebody has pulled at the status bar */
    static void open(String s) { Shade.open(); }
    /** `flags`: what the notification is besides, one of a service in the foreground */
    static void put(String pkg, String op, String tag, int id, Notification n, int flags) {
        NotificationChannel c = ((Notes) Services.get("notification")).channel(n.getChannelId());
        int target = Pm.get().app.applicationInfo.targetSdkVersion;
        if (c == null && target >= 26 && (flags & Notification.FLAG_FOREGROUND_SERVICE) == 0) { android.util.Log.e("NotificationService", "No Channel found for pkg=" + pkg + ", channelId=" + n.getChannelId() + ", id=" + id + ", tag=" + tag + ", opPkg=" + op); return; }
        if (c != null && c.getImportance() == NotificationManager.IMPORTANCE_NONE) return;
        n.flags = n.flags & ~Notification.FLAG_FOREGROUND_SERVICE | flags;
        StatusBarNotification s = new StatusBarNotification(pkg, op, id, tag, Pm.UID, android.os.Process.myPid(), n.clone(), new UserHandle(0), null, System.currentTimeMillis());
        boolean again;
        synchronized (shown) {
            int i = find(id, tag);
            again = i >= 0;
            // an update of the one for a service still belongs to it
            if (i >= 0) { n = s.getNotification(); n.flags |= shown.get(i).getNotification().flags & Notification.FLAG_FOREGROUND_SERVICE; shown.set(i, s); }
            else if (shown.size() >= MOST) { android.util.Log.e("NotificationService", "Package has already posted " + MOST + " notifications.  Not showing more.  package=" + pkg); return; }
            else shown.add(s);
        }
        Box.note(s.getNotification(), again);
        changed();
        if (n.getTimeoutAfter() > 0) new Handler(Looper.getMainLooper()).postDelayed(() -> gone(s), n.getTimeoutAfter());
    }
    /** `all`: also one that belongs to a service in the foreground, which the app itself cannot take away */
    static void remove(String tag, int id, boolean all) { synchronized (shown) { int i = find(id, tag); if (i < 0 || !all && (shown.get(i).getNotification().flags & Notification.FLAG_FOREGROUND_SERVICE) != 0) return; shown.remove(i); } changed(); }
    /** The service is no longer in the foreground, and its notification stays */
    static void release(int id) { synchronized (shown) { int i = find(id, null); if (i >= 0) shown.get(i).getNotification().flags &= ~Notification.FLAG_FOREGROUND_SERVICE; } }
    private synchronized NotificationChannel channel(String id) { return id == null ? null : find(id); }
    public void enqueueNotificationWithTag(String pkg, String op, String tag, int id, Notification n, int user) { put(pkg, op, tag, id, n, 0); }
    public void cancelNotificationWithTag(String pkg, String op, String tag, int id, int user) { remove(tag, id, false); }
    public void cancelAllNotifications(String pkg, int user) { synchronized (shown) { if (!shown.removeIf(s -> (s.getNotification().flags & Notification.FLAG_FOREGROUND_SERVICE) == 0)) return; } changed(); }
    public ParceledListSlice getAppActiveNotifications(String pkg, int user) { ArrayList<StatusBarNotification> l = new ArrayList<>(); for (StatusBarNotification s : shown()) l.add(s.clone()); return new ParceledListSlice<>(l); }

    // ---- toasts: one after the other, as on a phone ----
    private static class Bread { IBinder t; int dur; Runnable show, hide; }
    private final ArrayList<Bread> toasts = new ArrayList<>();
    private void toast(IBinder t, int dur, Runnable show, Runnable hide) {
        Bread b = new Bread();
        synchronized (toasts) {
            for (Bread x : toasts) if (x.t == t) { x.dur = dur; x.show = show; x.hide = hide; return; }
            if (toasts.size() >= 50) return;
            b.t = t; b.dur = dur; b.show = show; b.hide = hide;
            toasts.add(b);
            if (toasts.size() > 1) return;
        }
        rise(b);
    }
    private void rise(Bread b) { b.show.run(); new Handler(Looper.getMainLooper()).postDelayed(() -> over(b), b.dur == 1 ? 3500 : 2000); }
    private void over(Bread b) {
        Bread next = null;
        synchronized (toasts) {
            int i = toasts.indexOf(b);
            if (i < 0) return;
            toasts.remove(i);
            if (i > 0) return;
            if (!toasts.isEmpty()) next = toasts.get(0);
        }
        b.hide.run();
        if (next != null) rise(next);
    }
    public void cancelToast(String pkg, IBinder t) { Bread b = null; synchronized (toasts) { for (Bread x : toasts) if (x.t == t) b = x; } if (b != null) over(b); }
    public void enqueueToast(String pkg, IBinder t, ITransientNotification cb, int dur, int disp) {
        toast(t, dur, () -> { try { cb.show(new Binder()); } catch (RemoteException e) { } }, () -> { try { cb.hide(); } catch (RemoteException e) { } });
    }
    public void enqueueTextToast(String pkg, IBinder t, CharSequence text, int dur, int disp, ITransientNotificationCallback cb) {
        toast(t, dur, () -> { Sys.host("toast " + (dur == 1 ? 3500 : 2000) + " " + text); if (cb != null) try { cb.onToastShown(); } catch (RemoteException e) { } }, () -> { Sys.host("toast 0 "); if (cb != null) try { cb.onToastHidden(); } catch (RemoteException e) { } });
    }
}
