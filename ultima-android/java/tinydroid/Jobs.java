// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.app.IServiceConnection;
import android.app.job.*;
import android.content.*;
import android.content.pm.ParceledListSlice;
import android.os.*;
import android.util.Log;
import java.io.File;
import java.util.ArrayList;

/**
 * Work for later. It is done while its app is open: anything else would need a process of its own. What is still to be done
 * when somebody leaves the app is written down, and what is due by then begins when the app is opened again.
 */
public abstract class Jobs extends IJobScheduler.Stub {
    private static final File DIR = new File("/data/system/jobs");
    /** So many at a time */
    private static final int MOST = 3;
    /** No job begins at once on a phone: apps hand over several pieces of work one after the other, and all of them belong to one round. */
    private static final int SOON = 30;
    static final class Job {
        JobInfo i; long from, until; int fails;
        final ArrayList<JobWorkItem> work = new ArrayList<>(), given = new ArrayList<>();
        /** while it runs */
        Run run;
        /** For one that waits until something changes: who looks, what has changed, since when and when last */
        android.database.ContentObserver eye; final java.util.LinkedHashSet<android.net.Uri> seen = new java.util.LinkedHashSet<>(); long first, last;
        boolean ripe(long t) { long wait = i.getTriggerContentUpdateDelay(), most = i.getTriggerContentMaxDelay(); synchronized (seen) { return !seen.isEmpty() && (t >= last + (wait < 0 ? 10_000 : Math.max(wait, 500)) || t >= first + (most < 0 ? 120_000 : Math.max(most, 1000))); } }
    }
    private void look(Job j) {
        if (j.i.getTriggerContentUris() == null) return;
        j.eye = new android.database.ContentObserver(h) {
            @Override public void onChange(boolean self, android.net.Uri u) { long t = now(); synchronized (j.seen) { if (j.seen.isEmpty()) j.first = t; j.last = t; if (u != null && j.seen.size() < 50) j.seen.add(u); } wake(500); }
        };
        for (JobInfo.TriggerContentUri u : j.i.getTriggerContentUris()) Boot.thread.getApplication().getContentResolver().registerContentObserver(u.getUri(), (u.getFlags() & JobInfo.TriggerContentUri.FLAG_NOTIFY_FOR_DESCENDANTS) != 0, j.eye);
    }
    private static void blind(Job j) { if (j.eye != null) { Boot.thread.getApplication().getContentResolver().unregisterContentObserver(j.eye); j.eye = null; } }
    private static Jobs me;
    static Jobs get() { if (me == null) { Jobs j = Sys.implement(Jobs.class); j.load(); if (me == null) { me = j; /* the app has other things to do first */ if (!j.l.isEmpty()) j.h.postDelayed(j::pump, 4000); } } return me; }
    private ArrayList<Job> l;
    private Handler h;

    /** One round of a job: the service is bound as long as it takes. */
    private final class Run extends IServiceConnection.Stub {
        final Job j; IJobService s; JobParameters p; boolean over;
        Run(Job j) { this.j = j; }
        final IJobCallback.Stub back = new IJobCallback.Stub() {
            public void acknowledgeStartMessage(int id, boolean goes) { if (!goes) h.post(() -> end(Run.this, false)); }
            public void acknowledgeStopMessage(int id, boolean again) { h.post(() -> end(Run.this, again)); }
            public void jobFinished(int id, boolean again) { h.post(() -> end(Run.this, again)); }
            public JobWorkItem dequeueWork(int id) {
                synchronized (j) {
                    if (over) return null;
                    if (j.work.isEmpty()) { if (j.given.isEmpty()) h.post(() -> end(Run.this, false)); return null; }
                    JobWorkItem w = j.work.remove(0);
                    j.given.add(w);
                    return w;
                }
            }
            public boolean completeWork(int id, int n) { synchronized (j) { return j.given.removeIf(w -> w.getWorkId() == n); } }
        };
        public void connected(ComponentName n, IBinder b, boolean dead) {
            if (dead || b == null) { h.post(() -> end(this, true)); return; }
            if (s != null || over) return;
            s = IJobService.Stub.asInterface(b);
            JobInfo i = j.i;
            android.net.Uri[] uris = null; String[] auths = null;
            synchronized (j.seen) { if (!j.seen.isEmpty()) { uris = j.seen.toArray(new android.net.Uri[0]); java.util.LinkedHashSet<String> a = new java.util.LinkedHashSet<>(); for (android.net.Uri u : uris) a.add(u.getAuthority()); auths = a.toArray(new String[0]); j.seen.clear(); } }
            p = new JobParameters(back, i.getId(), i.getExtras(), i.getTransientExtras(), i.getClipData(), i.getClipGrantFlags(), !i.isPeriodic() && now() >= j.until, uris, auths, null);
            try { s.startJob(p); } catch (RemoteException e) { h.post(() -> end(this, true)); }
        }
    }
    private static long now() { return System.currentTimeMillis(); }

    private void load() {
        l = new ArrayList<>();
        h = new Handler(Looper.getMainLooper());
        String pkg = Pm.get().app.packageName;
        File f = new File(DIR, pkg);
        if (!f.exists()) return;
        Parcel p = Parcel.obtain();
        try {
            byte[] b = java.nio.file.Files.readAllBytes(f.toPath());
            p.unmarshall(b, 0, b.length); p.setDataPosition(0);
            if (p.readInt() != Pm.get().app.mVersionCode) return;
            for (int n = p.readInt(); n > 0; n--) { Job j = new Job(); j.i = JobInfo.CREATOR.createFromParcel(p); j.from = p.readLong(); j.until = p.readLong(); j.fails = p.readInt(); if (Pm.get().getServiceInfo(j.i.getService(), 0, 0) != null) l.add(j); }
        } catch (Exception e) { Log.w("tinydroid", "jobs of " + pkg + ": " + e); l.clear(); } finally { p.recycle(); }
    }
    /** The app is left. */
    static void save() {
        if (me == null || Pm.get().home()) return;
        File f = new File(DIR, Pm.get().app.packageName);
        ArrayList<Job> k = new ArrayList<>(), l;
        synchronized (me) { l = new ArrayList<>(me.l); }
        // what holds something alive ends with this process, and so does work that was handed over piece by piece
        for (Job j : l) if (j.i.getClipData() == null && j.i.getTransientExtras().isEmpty() && j.i.getTriggerContentUris() == null && j.work.isEmpty() && j.given.isEmpty()) k.add(j);
        if (k.isEmpty()) { f.delete(); return; }
        Parcel p = Parcel.obtain();
        p.writeInt(Pm.get().app.mVersionCode); p.writeInt(k.size());
        for (Job j : k) { j.i.writeToParcel(p, 0); p.writeLong(j.from); p.writeLong(j.until); p.writeInt(j.fails); }
        Apps.write(f, p.marshall());
        p.recycle();
    }

    private Job find(int id) { for (Job j : l) if (j.i.getId() == id) return j; return null; }
    private synchronized int put(JobInfo i, JobWorkItem w) {
        ComponentName n = i.getService();
        android.content.pm.ServiceInfo s = Pm.get().getServiceInfo(n, 0, 0);
        if (s == null) throw new IllegalArgumentException("No such service " + n);
        if (!android.Manifest.permission.BIND_JOB_SERVICE.equals(s.permission)) throw new IllegalArgumentException("Scheduled service " + n + " does not require android.permission.BIND_JOB_SERVICE permission");
        Job old = find(i.getId());
        if (w != null && old != null) { synchronized (old) { w.setWorkId(++ids); old.work.add(w); } wake(SOON); return JobScheduler.RESULT_SUCCESS; }
        cancel(i.getId());
        Job j = new Job();
        j.i = i;
        long t = now();
        j.from = t + (i.isPeriodic() ? i.getIntervalMillis() - i.getFlexMillis() : i.hasEarlyConstraint() ? i.getMinLatencyMillis() : 0);
        j.until = !i.isPeriodic() && i.hasLateConstraint() ? t + i.getMaxExecutionDelayMillis() : Long.MAX_VALUE;
        if (w != null) { w.setWorkId(++ids); j.work.add(w); }
        l.add(j);
        look(j);
        wake(SOON);
        return JobScheduler.RESULT_SUCCESS;
    }
    private int ids;
    public int schedule(JobInfo i) { return put(i, null); }
    public int enqueue(JobInfo i, JobWorkItem w) { return put(i, w); }
    public int scheduleAsPackage(JobInfo i, String pkg, int user, String tag) { return put(i, null); }
    public synchronized void cancel(int id) { Job j = find(id); if (j != null) { l.remove(j); blind(j); if (j.run != null) stop(j.run); } }
    public synchronized void cancelAll() { for (Job j : new ArrayList<>(l)) cancel(j.i.getId()); }
    public synchronized ParceledListSlice getAllPendingJobs() { ArrayList<JobInfo> r = new ArrayList<>(); for (Job j : l) r.add(j.i); return new ParceledListSlice<>(r); }
    public synchronized JobInfo getPendingJob(int id) { Job j = find(id); return j == null ? null : j.i; }

    private final Runnable pump = this::pump;
    private void wake(long ms) { h.removeCallbacks(pump); h.postDelayed(pump, ms); }
    private boolean may(JobInfo i) { return (i.getRequiredNetwork() == null || Misc.online()) && !i.isRequireDeviceIdle(); }
    private synchronized void pump() {
        long t = now(), next = Long.MAX_VALUE;
        int n = 0;
        for (Job j : l) if (j.run != null) n++;
        for (Job j : new ArrayList<>(l)) {
            if (j.run != null) continue;
            boolean due = t >= j.until || t >= j.from && may(j.i) && (j.eye == null || j.ripe(t));
            if (!due) { long w = Math.min(j.from, j.until); next = Math.min(next, w > t ? w - t : j.eye != null ? j.seen.isEmpty() ? Long.MAX_VALUE : 250 : 15_000); continue; }
            if (n >= MOST) continue;
            n++;
            j.run = new Run(j);
            Am am = Am.get();
            if (am.bindIsolatedService(am.app, null, new Intent().setComponent(j.i.getService()), null, j.run, Context.BIND_AUTO_CREATE, null, Pm.get().app.packageName, 0) == 0) { j.run = null; l.remove(j); }
        }
        if (next != Long.MAX_VALUE) wake(Math.min(next, 3600_000));
    }
    private void stop(Run r) { if (r.over) return; if (r.s != null) try { r.s.stopJob(r.p); } catch (RemoteException e) { } end(r, false); }
    private synchronized void end(Run r, boolean again) {
        if (r.over) return;
        r.over = true;
        Am.get().unbindService(r);
        Job j = r.j;
        if (j.run == r) j.run = null;
        if (!l.contains(j)) { wake(0); return; }
        long t = now();
        synchronized (j) { j.work.addAll(0, j.given); j.given.clear(); }
        if (again) {
            JobInfo i = j.i;
            long d = i.getInitialBackoffMillis();
            d = i.getBackoffPolicy() == JobInfo.BACKOFF_POLICY_LINEAR ? d * (j.fails + 1) : d << Math.min(j.fails, 20);
            j.fails++;
            j.from = t + Math.min(Math.max(d, 10_000), 5 * 3600_000L); j.until = Long.MAX_VALUE;
        } else if (j.i.isPeriodic()) { j.fails = 0; j.from = t + j.i.getIntervalMillis(); }
        else if (j.work.isEmpty()) { l.remove(j); blind(j); }
        wake(0);
    }
}
