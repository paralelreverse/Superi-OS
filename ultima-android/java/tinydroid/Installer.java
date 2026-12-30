// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.Intent;
import android.content.IntentSender;
import android.content.pm.*;
import android.os.*;
import android.util.ArrayMap;
import java.io.*;
import java.util.ArrayList;
import java.util.List;

/**
 * Brings in and removes apps for other apps: sessions, as stores use them, and files that somebody opens. The user is asked
 * every time (`Install`), because an app must not bring in others on its own.
 */
public abstract class Installer extends IPackageInstaller.Stub {
    private static Installer me;
    /** Sessions do not outlive the process of their store. */
    static final File DIR = new File("/data/system/install");
    static Installer get() {
        if (me == null) {
            Installer i = Sys.implement(Installer.class);
            synchronized (DIR) { if (me == null) { Apps.rm(DIR); me = i; } }
        }
        return me;
    }
    final java.util.concurrent.ConcurrentSkipListMap<Integer, Session> all = new java.util.concurrent.ConcurrentSkipListMap<>();
    private final List<IPackageInstallerCallback> calls = new java.util.concurrent.CopyOnWriteArrayList<>();
    private int last = (int) (System.currentTimeMillis() / 1000 & 0xfffffff);
    interface Call { void to(IPackageInstallerCallback c) throws RemoteException; }
    private void each(Call c) { for (IPackageInstallerCallback k : calls) try { c.to(k); } catch (RemoteException e) { } }

    public abstract static class Session extends IPackageInstallerSession.Stub {
        int id, open; PackageInstaller.SessionParams p; String owner, pkg; File dir; float told; boolean sealed; /* somebody has said yes: it goes to its place, and nobody takes it back any more */ boolean placing; IntentSender to; final long made = System.currentTimeMillis();
        /** What it brings, once it is complete: an APK, or a folder with the parts of an app */
        File apk;
        private File file(String n) { if (sealed) throw new SecurityException("Session is sealed"); if (!FileUtils.isValidExtFilename(n)) throw new IllegalArgumentException("Invalid name: " + n); return new File(dir, n); }
        public String[] getNames() { String[] l = dir.list(); return l == null ? new String[0] : l; }
        public ParcelFileDescriptor openWrite(String n, long at, long len) {
            try {
                dir.mkdirs();
                ParcelFileDescriptor d = ParcelFileDescriptor.open(file(n), ParcelFileDescriptor.MODE_CREATE | ParcelFileDescriptor.MODE_READ_WRITE);
                if (at > 0) android.system.Os.lseek(d.getFileDescriptor(), at, android.system.OsConstants.SEEK_SET);
                return d;
            } catch (IOException e) { throw new ParcelableException(e); } catch (android.system.ErrnoException e) { throw new ParcelableException(new IOException(e)); }
        }
        public void write(String n, long at, long len, ParcelFileDescriptor in) { try (InputStream i = new ParcelFileDescriptor.AutoCloseInputStream(in); OutputStream o = new ParcelFileDescriptor.AutoCloseOutputStream(openWrite(n, at, len))) { Store.copy(i, o); } catch (IOException e) { throw new ParcelableException(e); } }
        public ParcelFileDescriptor openRead(String n) { try { return ParcelFileDescriptor.open(file(n), ParcelFileDescriptor.MODE_READ_ONLY); } catch (IOException e) { throw new ParcelableException(e); } }
        public void removeFile(int where, String n) { file(n).delete(); }
        public void setClientProgress(float v) { told = v; float s = progress(); get().each(c -> c.onSessionProgressChanged(id, s)); }
        public void addClientProgress(float v) { setClientProgress(told + v); }
        float progress() { return sealed ? 1 : Math.max(0, Math.min(1, told)) * 0.8f; }
        public void close() { if (open > 0 && --open == 0) get().each(c -> c.onSessionActiveChanged(id, false)); }
        public void commit(IntentSender to, boolean transferred) {
            if (to == null) throw new NullPointerException();
            this.to = to; sealed = true;
            get().each(c -> c.onSessionProgressChanged(id, 1));
            new Thread(() -> get().check(this), "install").start();
        }
        public void abandon() { if (!placing) get().end(this, false); }
        public boolean isMultiPackage() { return p.isMultiPackage; }
        public int[] getChildSessionIds() { return new int[0]; }
        public int getParentSessionId() { return -1; }
        PackageInstaller.SessionInfo info() {
            PackageInstaller.SessionInfo i = new PackageInstaller.SessionInfo();
            i.sessionId = id; i.userId = 0; i.installerPackageName = owner; i.progress = progress(); i.sealed = i.isCommitted = sealed; i.active = open > 0; i.mode = p.mode; i.installReason = p.installReason; i.sizeBytes = p.sizeBytes;
            i.appPackageName = pkg != null ? pkg : p.appPackageName; i.appIcon = p.appIcon; i.appLabel = p.appLabel; i.installLocation = p.installLocation; i.originatingUri = p.originatingUri; i.originatingUid = p.originatingUid; i.referrerUri = p.referrerUri;
            i.installFlags = p.installFlags; i.parentSessionId = -1; i.childSessionIds = new int[0]; i.createdMillis = i.updatedMillis = made;
            if (sealed && apk != null) i.resolvedBaseCodePath = Bundles.base(apk.getPath());
            return i;
        }
    }
    private Session of(int id) { Session s = all.get(id); if (s == null) throw new SecurityException("Caller has no access to session " + id); return s; }
    public int createSession(PackageInstaller.SessionParams p, String owner, int user) {
        // who brings an app is written down with it, so nobody may say that he is somebody else
        if (!Pm.get().app.packageName.equals(owner)) throw new SecurityException("Package " + owner + " does not belong to " + Pm.UID);
        Session s = Sys.implement(Session.class);
        synchronized (all) { s.id = ++last; } s.p = p; s.owner = Pm.get().app.packageName; s.dir = new File(DIR, "" + s.id);
        all.put(s.id, s);
        each(c -> c.onSessionCreated(s.id));
        return s.id;
    }
    public IPackageInstallerSession openSession(int id) { Session s = of(id); if (s.open++ == 0) each(c -> c.onSessionActiveChanged(id, true)); return s; }
    public void updateSessionAppIcon(int id, android.graphics.Bitmap b) { of(id).p.appIcon = b; each(c -> c.onSessionBadgingChanged(id)); }
    public void updateSessionAppLabel(int id, String l) { of(id).p.appLabel = l; each(c -> c.onSessionBadgingChanged(id)); }
    public void abandonSession(int id) { of(id).abandon(); }
    public PackageInstaller.SessionInfo getSessionInfo(int id) { Session s = all.get(id); return s == null ? null : s.info(); }
    private ParceledListSlice list(String owner) { ArrayList<PackageInstaller.SessionInfo> l = new ArrayList<>(); for (Session s : all.values()) if (owner == null || owner.equals(s.owner)) l.add(s.info()); return new ParceledListSlice<>(l); }
    public ParceledListSlice getAllSessions(int user) { return list(null); }
    public ParceledListSlice getMySessions(String owner, int user) { return list(owner); }
    public ParceledListSlice getStagedSessions() { return new ParceledListSlice<>(new ArrayList<PackageInstaller.SessionInfo>()); }
    public void registerCallback(IPackageInstallerCallback c, int user) { calls.add(c); }
    public void unregisterCallback(IPackageInstallerCallback c) { calls.removeIf(k -> k.asBinder() == c.asBinder()); }

    private void end(Session s, boolean ok) { if (all.remove(s.id) == null) return; Apps.rm(s.dir); each(c -> c.onSessionFinished(s.id, ok)); }
    /** `old`: the number that this had before Android 5 */
    private static void tell(IntentSender to, int id, String pkg, int status, int old, String msg, Intent ask) {
        Intent i = new Intent().putExtra(PackageInstaller.EXTRA_STATUS, status).putExtra(PackageInstaller.EXTRA_STATUS_MESSAGE, msg).putExtra("android.content.pm.extra.LEGACY_STATUS", old);
        if (id != 0) i.putExtra(PackageInstaller.EXTRA_SESSION_ID, id);
        if (pkg != null) i.putExtra(PackageInstaller.EXTRA_PACKAGE_NAME, pkg);
        if (ask != null) i.putExtra(Intent.EXTRA_INTENT, ask);
        if (to != null) try { to.sendIntent(Boot.thread.getApplication(), 0, i, null, null); } catch (IntentSender.SendIntentException e) { android.util.Log.w("tinydroid", "nobody hears what became of an installation: " + e); }
    }
    /** It is gone before anybody hears of it: who asks for his sessions then does not find it. */
    private void fail(Session s, int status, int old, String msg) { android.util.Log.w("tinydroid", "not installed: " + s.pkg + ": " + msg); end(s, false); tell(s.to, s.id, s.pkg, status, old, msg, null); }
    /** Everything is there: may it come in? */
    private void check(Session s) {
        PackageParser.Package p;
        File f;
        try {
            if (s.p.mode == PackageInstaller.SessionParams.MODE_INHERIT_EXISTING) inherit(s.dir, s.p.appPackageName);
            f = Bundles.order(s.dir);
            p = new PackageParser().parsePackage(f, 0);
        } catch (IOException e) { boolean some = String.valueOf(e.getMessage()).contains("MISSING_SPLIT"); fail(s, some ? PackageInstaller.STATUS_FAILURE_INCOMPATIBLE : PackageInstaller.STATUS_FAILURE_INVALID, some ? -28 : -2, e.getMessage()); return; }
        catch (PackageParser.PackageParserException e) { fail(s, PackageInstaller.STATUS_FAILURE_INVALID, e.error, "INSTALL_PARSE_FAILED: " + e.getMessage()); return; }
        s.pkg = p.packageName; s.apk = f;
        if (s.p.appPackageName != null && !s.p.appPackageName.equals(s.pkg)) { fail(s, PackageInstaller.STATUS_FAILURE_INVALID, -2, "INSTALL_FAILED_INVALID_APK: Package " + s.pkg + " inconsistent with " + s.p.appPackageName); return; }
        if (!Bundles.fits(f.getPath())) { fail(s, PackageInstaller.STATUS_FAILURE_INCOMPATIBLE, -113, "INSTALL_FAILED_NO_MATCHING_ABIS: no native code for arm64-v8a"); return; }
        Apps.App a = Apps.find(s.pkg);
        if (a != null && Apps.other(f.getPath(), a)) { fail(s, PackageInstaller.STATUS_FAILURE_CONFLICT, -7, "INSTALL_FAILED_UPDATE_INCOMPATIBLE: Package " + s.pkg + " signatures do not match previously installed version; ignoring!"); return; }
        if (a != null && p.mVersionCode < a.code && (s.p.installFlags & (PackageManager.INSTALL_REQUEST_DOWNGRADE | PackageManager.INSTALL_ALLOW_DOWNGRADE)) == 0) { fail(s, PackageInstaller.STATUS_FAILURE_INVALID, -25, "INSTALL_FAILED_VERSION_DOWNGRADE"); return; }
        tell(s.to, s.id, s.pkg, PackageInstaller.STATUS_PENDING_USER_ACTION, 0, "", new Intent(PackageInstaller.ACTION_CONFIRM_INSTALL).putExtra(PackageInstaller.EXTRA_SESSION_ID, s.id));
    }
    /** Parts of the app that is there stay, unless this folder brings them anew. */
    static void inherit(File dir, String pkg) throws IOException {
        Apps.App a = pkg == null ? null : Apps.find(pkg);
        if (a == null) throw new IOException("INSTALL_FAILED_INVALID_APK: Missing existing base package");
        java.util.HashSet<String> has = new java.util.HashSet<>();
        File[] l = dir.listFiles();
        if (l != null) for (File f : l) try { has.add(String.valueOf(PackageParser.parseApkLite(f, 0).splitName)); } catch (PackageParser.PackageParserException e) { }
        int n = 0;
        for (String o : Bundles.parts(a.file)) { String k; try { k = String.valueOf(PackageParser.parseApkLite(new File(o), 0).splitName); } catch (PackageParser.PackageParserException e) { continue; } if (!has.contains(k)) Store.copy(new File(o), new File(dir, ".old" + n++)); }
    }
    /** What the user said about a session */
    public void setPermissionsResult(int id, boolean yes) {
        Session s = all.get(id);
        if (s == null || s.apk == null || s.placing) return;
        s.placing = yes;
        if (!yes) { fail(s, PackageInstaller.STATUS_FAILURE_ABORTED, -115, "INSTALL_FAILED_ABORTED: User rejected permissions"); return; }
        new Thread(() -> {
            Apps.App a = Apps.place(s.apk, s.pkg, s.owner);
            if (a == null) { fail(s, PackageInstaller.STATUS_FAILURE_STORAGE, -4, "INSTALL_FAILED_INSUFFICIENT_STORAGE"); return; }
            end(s, true);
            tell(s.to, s.id, s.pkg, PackageInstaller.STATUS_SUCCESS, 1, "INSTALL_SUCCEEDED", null);
        }, "install").start();
    }

    // ---- away with it ----
    private final ArrayMap<String, IntentSender> leaving = new ArrayMap<>();
    public void uninstall(VersionedPackage v, String caller, int flags, IntentSender to, int user) {
        String n = v.getPackageName();
        if (Apps.find(n) == null) { tell(to, 0, n, PackageInstaller.STATUS_FAILURE, -1, "DELETE_FAILED_INTERNAL_ERROR", null); return; }
        leaving.put(n, to);
        tell(to, 0, n, PackageInstaller.STATUS_PENDING_USER_ACTION, 0, "", new Intent(Intent.ACTION_UNINSTALL_PACKAGE, android.net.Uri.fromParts("package", n, null)));
    }
    /** The user has been asked whether this app should go. */
    void gone(String n, boolean yes) {
        IntentSender to = leaving.remove(n);
        Apps.App a = Apps.find(n);
        if (yes && a != null && !a.system) Apps.remove(a); else yes = false;
        if (to != null) tell(to, 0, n, yes ? PackageInstaller.STATUS_SUCCESS : PackageInstaller.STATUS_FAILURE_ABORTED, yes ? 1 : -5, yes ? "DELETE_SUCCEEDED" : "DELETE_FAILED_ABORTED", null);
    }
}
