// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.app.*;
import android.app.usage.*;
import android.content.*;
import android.content.pm.*;
import android.graphics.Point;
import android.hardware.display.*;
import android.hardware.input.*;
import android.media.*;
import android.net.*;
import android.os.*;
import android.os.storage.*;
import android.view.*;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodInfo;
import com.android.internal.view.*;
import java.io.File;
import java.util.ArrayList;
import java.util.List;

import static tinydroid.Sys.tr;

/** Small services; everything not written here answers with a default. */
public final class Misc {
    static boolean online() { return SystemProperties.getBoolean("tinydroid.net", true); }

    public abstract static class Display extends IDisplayManager.Stub {
        private static final List<IDisplayManagerCallback> ears = new java.util.concurrent.CopyOnWriteArrayList<>();
        public void registerCallback(IDisplayManagerCallback c) { ears.add(c); }
        /** It has other sizes now, or stands another way. */
        static void changed() { tell(0, DisplayManagerGlobal.EVENT_DISPLAY_CHANGED); }
        static void tell(int id, int what) { for (IDisplayManagerCallback c : ears) try { c.onDisplayEvent(id, what); } catch (RemoteException e) { } }
        public int[] getDisplayIds() { return Boards.ids(); }
        static DisplayInfo sized(int id, int w, int h, int dpi) {
            DisplayInfo i = new DisplayInfo();
            i.displayId = i.layerStack = id;
            i.logicalWidth = i.appWidth = w; i.logicalHeight = i.appHeight = h; i.smallestNominalAppWidth = i.smallestNominalAppHeight = Math.min(w, h); i.largestNominalAppWidth = i.largestNominalAppHeight = Math.max(w, h);
            i.logicalDensityDpi = dpi; i.physicalXDpi = i.physicalYDpi = dpi;
            i.modeId = i.defaultModeId = 1; i.supportedColorModes = new int[] { 0 };
            return i;
        }
        public DisplayInfo getDisplayInfo(int id) {
            if (id != 0) return Boards.info(id);
            int[] d = Sys.display();
            DisplayInfo i = sized(0, d[0], d[1], d[2]);
            i.type = android.view.Display.TYPE_INTERNAL; i.name = "Tinydroid"; i.uniqueId = "local:0"; i.address = DisplayAddress.fromPhysicalDisplayId(0);
            i.flags = android.view.Display.FLAG_SECURE | android.view.Display.FLAG_SUPPORTS_PROTECTED_BUFFERS;
            i.rotation = d[4]; i.state = android.view.Display.STATE_ON;
            i.supportedModes = new android.view.Display.Mode[] { new android.view.Display.Mode(1, d[d[4] & 1], d[1 - (d[4] & 1)], Setelan.hz()) };
            i.appVsyncOffsetNanos = 1000000; i.presentationDeadlineNanos = 1000000000 / d[3];
            return i;
        }
        public Point getStableDisplaySize() { int[] d = Sys.display(); return new Point(d[d[4] & 1], d[1 - (d[4] & 1)]); }
        public WifiDisplayStatus getWifiDisplayStatus() { return new WifiDisplayStatus(); }
        public int createVirtualDisplay(VirtualDisplayConfig c, IVirtualDisplayCallback cb, android.media.projection.IMediaProjection p, String pkg) { return Boards.make(c, cb); }
        public void resizeVirtualDisplay(IVirtualDisplayCallback cb, int w, int h, int dpi) { Boards.resize(cb, w, h, dpi); }
        public void setVirtualDisplaySurface(IVirtualDisplayCallback cb, Surface s) { Boards.surface(cb, s); }
        public void releaseVirtualDisplay(IVirtualDisplayCallback cb) { Boards.release(cb); }
    }
    public abstract static class Input extends IInputManager.Stub {
        public int[] getInputDeviceIds() { return new int[] { -1, 1 }; }
        public void requestPointerCapture(IBinder window, boolean on) { Wm.get().capture(window, on); }
        /** An app may send something to its own windows. Tests that run in it are not the app. */
        public boolean injectInputEvent(InputEvent e, int mode) { if (Probe.now != null) Probe.robot(); return Wm.get().inject(e, mode); }
        public InputDevice getInputDevice(int id) {
            try {
                java.lang.reflect.Constructor<?> c = null;
                for (java.lang.reflect.Constructor<?> k : InputDevice.class.getDeclaredConstructors()) if (k.getParameterCount() > 5) c = k;
                c.setAccessible(true);
                java.lang.reflect.Constructor<KeyCharacterMap> kc = null;
                for (java.lang.reflect.Constructor<?> k : KeyCharacterMap.class.getDeclaredConstructors()) if (k.getParameterCount() == 2 || k.getParameterCount() == 1) { @SuppressWarnings("unchecked") java.lang.reflect.Constructor<KeyCharacterMap> q = (java.lang.reflect.Constructor<KeyCharacterMap>) k; if (q.getParameterTypes()[0] == long.class || q.getParameterTypes()[0] == int.class) kc = q; }
                kc.setAccessible(true);
                KeyCharacterMap m = kc.newInstance((long) (id + 2));
                boolean kb = id == -1;
                InputDevice d = (InputDevice) c.newInstance(id, 1, 0, kb ? "Virtual" : "Touch", 0, 0, kb ? "kbd" : "touch", false, kb ? InputDevice.SOURCE_KEYBOARD : InputDevice.SOURCE_TOUCHSCREEN, kb ? 2 : 0, m, false, false, false);
                return d;
            } catch (Exception e) { android.util.Log.w("tinydroid", "input device", e); return null; }
        }
    }
    public abstract static class User extends IUserManager.Stub {
        static UserInfo me() { return new UserInfo(0, "Owner", UserInfo.FLAG_PRIMARY | UserInfo.FLAG_ADMIN); }
        public UserInfo getUserInfo(int u) { return u == 0 ? me() : null; }
        public UserInfo getPrimaryUser() { return me(); }
        public List<UserInfo> getUsers(boolean a, boolean b, boolean c) { ArrayList<UserInfo> l = new ArrayList<>(); l.add(me()); return l; }
        public List<UserInfo> getProfiles(int u, boolean e) { return getUsers(false, false, false); }
        public int[] getProfileIds(int u, boolean e) { return new int[] { 0 }; }
        public boolean isUserRunning(int u) { return true; }
        public boolean isUserUnlocked(int u) { return true; }
        public boolean isUserUnlockingOrUnlocked(int u) { return true; }
        public Bundle getUserRestrictions(int u) { return new Bundle(); }
        public Bundle getApplicationRestrictions(String p) { return new Bundle(); }
        public Bundle getApplicationRestrictionsForUser(String p, int u) { return new Bundle(); }
    }
    public abstract static class Power extends IPowerManager.Stub {
        public boolean isInteractive() { return true; }
        public boolean isWakeLockLevelSupported(int l) { return true; }
        public PowerSaveState getPowerSaveState(int t) { return new PowerSaveState.Builder().setBatterySaverEnabled(false).setGlobalBatterySaverEnabled(false).build(); }
        public float getBrightnessConstraint(int c) { return c == 0 ? 0f : c == 1 ? 1f : 0.5f; }
    }
    public abstract static class Net extends IConnectivityManager.Stub {
        static final Network N = new Network(100);
        @SuppressWarnings("deprecation") static NetworkInfo wifi() { NetworkInfo i = new NetworkInfo(1, 0, "WIFI", ""); i.setDetailedState(online() ? NetworkInfo.DetailedState.CONNECTED : NetworkInfo.DetailedState.DISCONNECTED, null, null); i.setIsAvailable(true); return i; }
        public NetworkInfo getActiveNetworkInfo() { return online() ? wifi() : null; }
        public NetworkInfo getActiveNetworkInfoForUid(int uid, boolean b) { return getActiveNetworkInfo(); }
        public NetworkInfo getNetworkInfo(int t) { return t == 1 ? wifi() : new NetworkInfo(t, 0, t == 0 ? "MOBILE" : "OTHER", ""); }
        public NetworkInfo getNetworkInfoForUid(Network n, int uid, boolean b) { return online() ? wifi() : null; }
        public NetworkInfo[] getAllNetworkInfo() { return new NetworkInfo[] { wifi() }; }
        public Network getActiveNetwork() { return online() ? N : null; }
        public Network getActiveNetworkForUid(int uid, boolean b) { return getActiveNetwork(); }
        public Network getNetworkForType(int t) { return t == 1 ? getActiveNetwork() : null; }
        public Network[] getAllNetworks() { boolean v = Vpn.config() != null; return online() ? v ? new Network[] { N, Vpn.N } : new Network[] { N } : v ? new Network[] { Vpn.N } : new Network[0]; }
        static NetworkCapabilities caps() { NetworkCapabilities c = new NetworkCapabilities(); c.addTransportType(NetworkCapabilities.TRANSPORT_WIFI); for (int k : new int[] { 12, 13, 14, 15, 11, 16, 18, 19, 20, 21 }) c.addCapability(k); c.setLinkDownstreamBandwidthKbps(50000); c.setLinkUpstreamBandwidthKbps(20000); return c; }
        public NetworkCapabilities getNetworkCapabilities(Network n, String pkg) { return Vpn.N.equals(n) ? Vpn.config() != null ? Vpn.caps() : null : online() ? caps() : null; }
        public LinkProperties getLinkProperties(Network n) { return Vpn.N.equals(n) ? Vpn.config() != null ? Vpn.link() : null : Radio.link(); }
        /** Without `now` the question is whether the app `was` may already, otherwise who it is to be from now on. */
        public boolean prepareVpn(String was, String now, int user) { if (was != null && now == null) return was.equals(Vpn.holder()); return now == null || now.equals(Vpn.holder()); }
        public ParcelFileDescriptor establishVpn(com.android.internal.net.VpnConfig c) { return Vpn.establish(c); }
        public com.android.internal.net.VpnConfig getVpnConfig(int user) { return Vpn.config(); }
        public boolean addVpnAddress(String a, int len) { return Vpn.config() != null; }
        public boolean removeVpnAddress(String a, int len) { return Vpn.config() != null; }
        public boolean setUnderlyingNetworksForVpn(Network[] n) { return Vpn.config() != null; }
        public LinkProperties getActiveLinkProperties() { return getLinkProperties(N); }
        int req = 1;
        /** Tell the callback right away about the only network. */
        private NetworkRequest ask(NetworkCapabilities c, Messenger m, NetworkRequest.Type t) {
            NetworkRequest r = new NetworkRequest(c == null ? caps() : c, -1, req++, t);
            if (online() && m != null) try {
                Bundle b = new Bundle();
                b.putParcelable("NetworkRequest", r); b.putParcelable("Network", N); b.putParcelable("NetworkCapabilities", caps()); b.putParcelable("LinkProperties", getLinkProperties(N));
                Message x = Message.obtain(); x.what = ConnectivityManager.CALLBACK_AVAILABLE; x.arg1 = 0; x.setData(b);
                m.send(x);
            } catch (RemoteException e) { }
            return r;
        }
        public NetworkRequest requestNetwork(NetworkCapabilities c, Messenger m, int to, IBinder b, int legacy, String pkg) { return ask(c, m, c == null ? NetworkRequest.Type.TRACK_DEFAULT : NetworkRequest.Type.REQUEST); }
        public NetworkRequest listenForNetwork(NetworkCapabilities c, Messenger m, IBinder b, String pkg) { return ask(c, m, NetworkRequest.Type.LISTEN); }
    }
    /** Nobody saves data here, so an app may load what it likes in the background, too */
    public abstract static class Policy extends INetworkPolicyManager.Stub { public int getRestrictBackgroundByCaller() { return ConnectivityManager.RESTRICT_BACKGROUND_STATUS_DISABLED; } }
    /** Is the radio awake? Then this is a good moment to load something. */
    public abstract static class Wires extends INetworkManagementService.Stub { public boolean isNetworkActive() { return online(); } }
    public abstract static class Clip extends IClipboard.Stub {
        /** Text goes into a file too: the app where it is pasted runs in another process. */
        private static final File F = new File("/data/system/clip");
        private ClipData d; private boolean known;
        private final List<IOnPrimaryClipChangedListener> ears = new java.util.concurrent.CopyOnWriteArrayList<>();
        private synchronized ClipData clip() { if (!known) { if (F.exists()) try { d = ClipData.newPlainText("", Apps.read(F)); } catch (java.io.IOException e) { } known = true; } return d; }
        private static CharSequence text(ClipData c) { return c == null || c.getItemCount() == 0 ? null : c.getItemAt(0).getText(); }
        /** Another one like it, as if it had gone to another process and back: whoever changes his text afterwards does not change this */
        private static ClipData copy(ClipData c) {
            if (c == null) return null;
            Parcel p = Parcel.obtain();
            try { c.writeToParcel(p, 0); p.setDataPosition(0); return ClipData.CREATOR.createFromParcel(p); } finally { p.recycle(); }
        }
        private void set(ClipData c) { ClipData n = copy(c); CharSequence t = text(n); byte[] b = t == null ? null : t.toString().getBytes(); synchronized (this) { d = n; known = true; if (b == null) F.delete(); else Apps.write(F, b); } for (IOnPrimaryClipChangedListener l : ears) try { l.dispatchPrimaryClipChanged(); } catch (RemoteException e) { } }
        /** Text that was copied elsewhere on the computer, and text that goes there (ProtOS) */
        static void outside(String s) { try { Clip c = (Clip) Services.get("clipboard"); if (s.contentEquals(String.valueOf(text(c.clip())))) return; c.set(ClipData.newPlainText("", s)); } catch (Throwable e) { } }
        public void setPrimaryClip(ClipData c, String p, int u) { set(c); CharSequence t = text(c); if (t != null && t.length() > 0) Sys.host("clip " + t); }
        public void clearPrimaryClip(String p, int u) { set(null); }
        public ClipData getPrimaryClip(String p, int u) { return copy(clip()); }
        public ClipDescription getPrimaryClipDescription(String p, int u) { ClipData c = clip(); return c == null ? null : c.getDescription(); }
        public boolean hasPrimaryClip(String p, int u) { return clip() != null; }
        public boolean hasClipboardText(String p, int u) { CharSequence t = text(clip()); return t != null && t.length() > 0; }
        public void addPrimaryClipChangedListener(IOnPrimaryClipChangedListener l, String p, int u) { ears.add(l); }
        public void removePrimaryClipChangedListener(IOnPrimaryClipChangedListener l, String p, int u) { ears.removeIf(x -> x.asBinder() == l.asBinder()); }
    }
    public abstract static class Phone extends com.android.internal.telephony.ITelephony.Stub {
        public int getActivePhoneTypeForSlot(int s) { return 1; }
        /** No cell around: one without numbers. Nothing at all would throw in the app. */
        public android.telephony.CellIdentity getCellLocation(String pkg, String feat) { return new android.telephony.CellIdentityGsm(); }
        public String getNetworkCountryIsoForPhone(int s) { return SystemProperties.get("gsm.operator.iso-country"); }
        private static final int LTE = android.telephony.TelephonyManager.NETWORK_TYPE_LTE;
        public int getNetworkTypeForSubscriber(int sub, String pkg, String feat) { return Radio.Card.in() ? LTE : 0; }
        public int getDataNetworkTypeForSubscriber(int sub, String pkg, String feat) { return Radio.Card.in() ? LTE : 0; }
        public int getVoiceNetworkTypeForSubscriber(int sub, String pkg, String feat) { return Radio.Card.in() ? LTE : 0; }
        public boolean hasIccCard() { return Radio.Card.in(); }
        public boolean hasIccCardUsingSlotIndex(int s) { return s == 0 && Radio.Card.in(); }
        public boolean isUserDataEnabled(int sub) { return Radio.Card.in(); }
        public boolean isDataEnabled(int sub) { return Radio.Card.in(); }
        public android.telephony.ServiceState getServiceStateForSubscriber(int sub, String pkg, String feat) {
            android.telephony.ServiceState s = new android.telephony.ServiceState();
            if (!Radio.Card.in()) { s.setStateOutOfService(); return s; }
            String n = SystemProperties.get("gsm.operator.alpha");
            s.setVoiceRegState(0); s.setDataRegState(0); s.setOperatorName(n, n, SystemProperties.get("gsm.operator.numeric"));
            return s;
        }
    }
    public abstract static class Ime extends IInputMethodManager.Stub {
        static IInputContext ic;
        static EditorInfo ei;
        static IBinder client;
        /** Somebody writes text, into a field for it or because the app has asked for a keyboard. Otherwise the keys of the computer are those of a keyboard for games. */
        private static boolean typing, field, shown;
        private static void typing() { boolean t = field || shown; if (t != typing) { typing = t; Sys.host("typing " + (t ? 1 : 0)); } }
        public List<InputMethodInfo> getInputMethodList(int u) { return new ArrayList<>(); }
        public List<InputMethodInfo> getEnabledInputMethodList(int u) { return new ArrayList<>(); }
        public InputBindResult startInputOrWindowGainedFocus(int reason, IInputMethodClient c, IBinder w, int f, int soft, int wf, EditorInfo a, IInputContext x, int miss, int sdk) {
            // who takes no text gets keys. Views of games often say that they take some, but not that they are a field for it (2: IS_TEXT_EDITOR)
            // an input method that works on something for another field has to forget it
            if (a != null && half) { half = false; Sys.host("typing 1"); }
            if (a != null) { ic = x; ei = a; field = x != null && a.inputType != 0 && (f & 2) != 0; shown &= x != null && a.inputType != 0; typing(); }
            if (c != null && client != c.asBinder()) { client = c.asBinder(); try { c.setActive(true, false); } catch (RemoteException e) { } }
            if (a == null || a.inputType == 0) Sys.host("ime 0");
            return new InputBindResult(InputBindResult.ResultCode.SUCCESS_WAITING_IME_SESSION, null, null, "tinydroid/.Ime", 1, null);
        }
        public boolean showSoftInput(IInputMethodClient c, IBinder w, int f, ResultReceiver r) { Sys.host("ime 1"); shown = true; typing(); if (r != null) r.send(2, null); return true; }
        public boolean hideSoftInput(IInputMethodClient c, IBinder w, int f, ResultReceiver r) { Sys.host("ime 0"); shown = false; typing(); if (r != null) r.send(3, null); return true; }
        static boolean commit(String s) { half = false; if (ic == null) return false; try { ic.commitText(s, 1); return true; } catch (RemoteException e) { return false; } }
        private static boolean half;
        static void compose(String s) { if (ic == null || s.isEmpty() && !half) return; half = !s.isEmpty(); try { ic.setComposingText(s, 1); if (!half) ic.finishComposingText(); } catch (RemoteException e) { } }
        static boolean action() { if (ic == null || ei == null) return false; int k = ei.imeOptions & EditorInfo.IME_MASK_ACTION; if (k == 0 || k == 1 || (ei.imeOptions & EditorInfo.IME_FLAG_NO_ENTER_ACTION) != 0) return false; try { ic.performEditorAction(k); return true; } catch (RemoteException e) { return false; } }
    }
    /** There is no wallpaper, but apps cut a picture to the size that one would have: as wide and as high as the longer side of the display */
    abstract static class Wall extends android.app.IWallpaperManager.Stub {
        private static int side() { int[] s = Sys.display(); return Math.max(s[0], s[1]); }
        public int getWidthHint(int d) { return side(); }
        public int getHeightHint(int d) { return side(); }
        public boolean isWallpaperSupported(String p) { return true; }
        public boolean isSetWallpaperAllowed(String p) { return true; }
    }
    public abstract static class Storage extends IStorageManager.Stub {
        public StorageVolume[] getVolumeList(int uid, String pkg, int flags) {
            File f = new File("/storage/emulated/0");
            f.mkdirs();
            return new StorageVolume[] { new StorageVolume("emulated;0", f, f, tr("Internal shared storage"), true, false, true, false, 0L, UserHandle.of(0), null, Environment.MEDIA_MOUNTED) };
        }
        public VolumeInfo[] getVolumes(int flags) {
            VolumeInfo v = new VolumeInfo(VolumeInfo.ID_EMULATED_INTERNAL + ";0", VolumeInfo.TYPE_EMULATED, null, null), p = new VolumeInfo(VolumeInfo.ID_PRIVATE_INTERNAL, VolumeInfo.TYPE_PRIVATE, null, null);
            v.state = p.state = VolumeInfo.STATE_MOUNTED; v.path = v.internalPath = "/storage/emulated"; v.mountUserId = 0; v.mountFlags = VolumeInfo.MOUNT_FLAG_PRIMARY | VolumeInfo.MOUNT_FLAG_VISIBLE; p.path = p.internalPath = "/data";
            return new VolumeInfo[] { p, v };
        }
        public long lastMaintenance() { return 0; }
        // files whose contents an app makes while they are read
        public com.android.internal.os.AppFuseMount mountProxyFileDescriptorBridge() { int n = Sys.lane(); return new com.android.internal.os.AppFuseMount(n, new ParcelFileDescriptor(Sys.laneEnd(n))); }
        public ParcelFileDescriptor openProxyFileDescriptor(int mount, int file, int mode) { try { java.io.FileDescriptor f = Sys.laneFile(mount, file, mode >> 28 == 1 ? 0 : mode >> 28 == 2 ? 1 : 2); return f == null ? null : new ParcelFileDescriptor(f); } catch (android.system.ErrnoException e) { return null; } }
        public void mkdirs(String pkg, String path) { new File(path).mkdirs(); }
        public boolean isUserKeyUnlocked(int u) { return true; }
        public long getCacheQuotaBytes(String v, int uid) { return 64L << 20; }
        public long getCacheSizeBytes(String v, int uid) { return 0; }
        public long getAllocatableBytes(String v, int f, String p) { return new File("/data").getUsableSpace() * 9 / 10; }
    }
    public abstract static class Sizes extends IStorageStatsManager.Stub {
        public boolean isQuotaSupported(String v, String p) { return true; }
        public long getTotalBytes(String v, String p) { return new File("/data").getTotalSpace(); }
        public long getFreeBytes(String v, String p) { return new File("/data").getUsableSpace(); }
        public long getCacheBytes(String v, String p) { return 0; }
        public long getCacheQuotaBytes(String v, int uid, String p) { return 64L << 20; }
        private static long sum(File f) { if (!f.isDirectory()) return f.length(); long n = 0; File[] l = f.listFiles(); if (l != null) for (File x : l) n += sum(x); return n; }
        /** What an app takes up: counted when somebody asks. */
        public StorageStats queryStatsForPackage(String v, String pkg, int user, String p) { StorageStats s = new StorageStats(); File d = new File("/data/user/0/" + pkg); s.dataBytes = sum(d); s.cacheBytes = sum(new File(d, "cache")); Apps.App a = Apps.find(pkg); s.codeBytes = a == null ? 0 : a.size; return s; }
        public StorageStats queryStatsForUid(String v, int uid, String p) { return queryStatsForPackage(v, Pm.get().app.packageName, 0, p); }
        public StorageStats queryStatsForUser(String v, int user, String p) { return queryStatsForUid(v, 0, p); }
        public ExternalStorageStats queryExternalStatsForUser(String v, int user, String p) { return new ExternalStorageStats(); }
    }
    /** Which documents an app may open again the next time: a text file for each app. */
    public abstract static class Grants extends IUriGrantsManager.Stub {
        private static File file(String pkg) { return new File("/data/user_de/0/" + pkg, "grants"); }
        private static ArrayList<String> read() { ArrayList<String> l = new ArrayList<>(); try { for (String s : Apps.read(file(Pm.get().app.packageName)).split("\n")) if (!s.isEmpty()) l.add(s); } catch (java.io.IOException e) { } return l; }
        private static synchronized void change(Uri u, int flags, boolean add) {
            ArrayList<String> l = read();
            for (int i = l.size() - 1; i >= 0; i--) if (l.get(i).endsWith(" " + u)) l.remove(i);
            if (add) l.add((flags & 3) + " " + System.currentTimeMillis() + " " + u);
            Apps.write(file(Pm.get().app.packageName), String.join("\n", l).getBytes());
        }
        public void takePersistableUriPermission(Uri u, int flags, String to, int user) { change(u, flags, true); }
        public void releasePersistableUriPermission(Uri u, int flags, String to, int user) { change(u, flags, false); }
        public ParceledListSlice getUriPermissions(String pkg, boolean in, boolean kept) { ArrayList<UriPermission> l = new ArrayList<>(); if (in) for (String s : read()) { String[] w = s.split(" ", 3); l.add(new UriPermission(Uri.parse(w[2]), Integer.parseInt(w[0]), Long.parseLong(w[1]))); } return new ParceledListSlice<>(l); }
    }
    public abstract static class Perm extends android.permission.IPermissionManager.Stub {
        public int checkPermission(String p, String pkg, int u) { return Pm.get().perm(p, pkg); }
        public boolean shouldShowRequestPermissionRationale(String p, String pkg, int user) { return Pm.get().app != null && pkg.equals(Pm.get().app.packageName) && Ask.explain(p); }
        public int checkUidPermission(String p, int uid) { return Pm.get().checkUidPermission(p, uid); }
        private static final String[][] GROUPS = { { "CONTACTS", "READ_CONTACTS", "WRITE_CONTACTS", "GET_ACCOUNTS" }, { "CALENDAR", "READ_CALENDAR", "WRITE_CALENDAR" }, { "SMS", "SEND_SMS", "RECEIVE_SMS", "READ_SMS", "RECEIVE_MMS", "RECEIVE_WAP_PUSH" }, { "STORAGE", "READ_EXTERNAL_STORAGE", "WRITE_EXTERNAL_STORAGE", "ACCESS_MEDIA_LOCATION" }, { "LOCATION", "ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION", "ACCESS_BACKGROUND_LOCATION" },
            { "CALL_LOG", "READ_CALL_LOG", "WRITE_CALL_LOG", "PROCESS_OUTGOING_CALLS" }, { "PHONE", "READ_PHONE_STATE", "READ_PHONE_NUMBERS", "CALL_PHONE", "ANSWER_PHONE_CALLS" }, { "MICROPHONE", "RECORD_AUDIO" }, { "CAMERA", "CAMERA" }, { "SENSORS", "BODY_SENSORS" }, { "ACTIVITY_RECOGNITION", "ACTIVITY_RECOGNITION" } };
        /** The same groups as in Android, and those of the app */
        public PermissionGroupInfo getPermissionGroupInfo(String n, int f) {
            for (PackageParser.Package p : new PackageParser.Package[] { Pm.get().app, n.startsWith("android.") ? Pm.get().pkg("android") : null }) if (p != null) for (PackageParser.PermissionGroup g : p.permissionGroups) if (g.info.name.equals(n)) return g.info;
            return null;
        }
        public ParceledListSlice getAllPermissionGroups(int f) { ArrayList<PermissionGroupInfo> l = new ArrayList<>(); for (PackageParser.Package p : new PackageParser.Package[] { Pm.get().pkg("android"), Pm.get().app }) if (p != null) for (PackageParser.PermissionGroup g : p.permissionGroups) l.add(g.info); return new ParceledListSlice<>(l); }
        public PermissionInfo getPermissionInfo(String n, String pkg, int f) {
            // of the app itself; of the platform, with its name for people. One that nobody has made is not there: that is how apps find out whether another app is installed
            PermissionInfo x = Pm.permission(Pm.get().app, n);
            if (x == null && n.startsWith("android.permission.")) x = Pm.permission(Pm.get().pkg("android"), n);
            if (x == null) return null;
            x = new PermissionInfo(x);
            // the platform itself says of all of them that they belong to none
            if ("android".equals(x.packageName)) for (String[] g : GROUPS) for (int i = 1; i < g.length; i++) if (n.equals("android.permission." + g[i])) x.group = "android.permission-group." + g[0];
            return x;
        }
    }
    public abstract static class Batt extends IBatteryPropertiesRegistrar.Stub {
        public int getProperty(int id, BatteryProperty p) { p.setLong(id == BatteryManager.BATTERY_PROPERTY_CAPACITY ? 80 : id == BatteryManager.BATTERY_PROPERTY_STATUS ? BatteryManager.BATTERY_STATUS_DISCHARGING : 0); return 0; }
    }
    public abstract static class Idle extends IDeviceIdleController.Stub {
        public boolean isPowerSaveWhitelistApp(String p) { return Setelan.stays(p); }
        public boolean isPowerSaveWhitelistExceptIdleApp(String p) { return Setelan.stays(p); }
    }
    /** Alarms are delayed messages: there is no other process to wake. */
    public abstract static class Alarm extends IAlarmManager.Stub {
        private class One implements Runnable {
            long at, every; boolean clock; PendingIntent op; IAlarmListener l; AlarmManager.AlarmClockInfo info;
            void later() { h.postDelayed(this, Math.max(0, at - (clock ? System.currentTimeMillis() : SystemClock.elapsedRealtime()))); }
            public void run() {
                synchronized (all) { if (!all.contains(this)) return; if (every > 0) { at += every; later(); } else all.remove(this); }
                try { if (l != null) l.doAlarm(new IAlarmCompleteListener.Stub() { public void alarmComplete(IBinder b) { } }); else if (op != null) op.send(); } catch (Exception e) { }
            }
        }
        private final ArrayList<One> all = new ArrayList<>();
        private final Handler h = new Handler(Looper.getMainLooper());
        /** One that is set again takes the place of the one before. */
        public void set(String pkg, int type, long at, long win, long every, int flags, PendingIntent op, IAlarmListener l, String tag, WorkSource ws, AlarmManager.AlarmClockInfo info) {
            One o = new One();
            o.at = at; o.every = every; o.clock = type == AlarmManager.RTC || type == AlarmManager.RTC_WAKEUP; o.op = op; o.l = l; o.info = info;
            synchronized (all) { remove(op, l); all.add(o); o.later(); }
        }
        public void remove(PendingIntent op, IAlarmListener l) {
            synchronized (all) {
                for (int i = all.size() - 1; i >= 0; i--) { One o = all.get(i); if (op != null && op.equals(o.op) || l != null && o.l != null && l.asBinder() == o.l.asBinder()) { h.removeCallbacks(o); all.remove(i); } }
            }
        }
        public AlarmManager.AlarmClockInfo getNextAlarmClock(int user) { synchronized (all) { AlarmManager.AlarmClockInfo n = null; for (One o : all) if (o.info != null && (n == null || o.info.getTriggerTime() < n.getTriggerTime())) n = o.info; return n; } }
        public long currentNetworkTimeMillis() { return System.currentTimeMillis(); }
    }
    /** How many listen to the media store */
    static int gallery;
    public abstract static class Content extends IContentService.Stub {
        // keeping accounts up to date: Sync
        public boolean getMasterSyncAutomatically() { return Sync.get().master(); }
        public boolean getMasterSyncAutomaticallyAsUser(int user) { return Sync.get().master(); }
        public void setMasterSyncAutomatically(boolean on) { Sync.get().master(on); }
        public void setMasterSyncAutomaticallyAsUser(boolean on, int user) { Sync.get().master(on); }
        private static void both(android.accounts.Account a, String auth) { if (a == null) throw new IllegalArgumentException("Account must not be null"); if (android.text.TextUtils.isEmpty(auth)) throw new IllegalArgumentException("Authority must not be empty"); }
        public int getIsSyncable(android.accounts.Account a, String auth) { both(a, auth); return Sync.get().able(a, auth); }
        public int getIsSyncableAsUser(android.accounts.Account a, String auth, int user) { return getIsSyncable(a, auth); }
        public void setIsSyncable(android.accounts.Account a, String auth, int n) { both(a, auth); Sync.get().able(a, auth, n); }
        public void setIsSyncableAsUser(android.accounts.Account a, String auth, int n, int user) { setIsSyncable(a, auth, n); }
        public boolean getSyncAutomatically(android.accounts.Account a, String auth) { both(a, auth); return Sync.get().auto(a, auth); }
        public boolean getSyncAutomaticallyAsUser(android.accounts.Account a, String auth, int user) { return getSyncAutomatically(a, auth); }
        public void setSyncAutomatically(android.accounts.Account a, String auth, boolean on) { both(a, auth); Sync.get().auto(a, auth, on); }
        public void setSyncAutomaticallyAsUser(android.accounts.Account a, String auth, boolean on, int user) { setSyncAutomatically(a, auth, on); }
        public SyncAdapterType[] getSyncAdapterTypes() { return Sync.get().types(); }
        public SyncAdapterType[] getSyncAdapterTypesAsUser(int user) { return Sync.get().types(); }
        public String[] getSyncAdapterPackagesForAuthorityAsUser(String auth, int user) { return Sync.get().packages(auth); }
        public void requestSync(android.accounts.Account a, String auth, Bundle x, String pkg) { ContentResolver.validateSyncExtrasBundle(x); Sync.get().ask(a, auth, x); }
        public void sync(SyncRequest r, String pkg) { if (r.isPeriodic()) { both(r.getAccount(), r.getProvider()); Sync.get().every(r.getAccount(), r.getProvider(), r.getBundle(), r.getSyncRunTime()); } else Sync.get().ask(r.getAccount(), r.getProvider(), r.getBundle()); }
        public void syncAsUser(SyncRequest r, int user, String pkg) { sync(r, pkg); }
        public void cancelSync(android.accounts.Account a, String auth, ComponentName n) { if (auth != null && auth.isEmpty()) throw new IllegalArgumentException("Authority must be non-empty"); Sync.get().cancel(a, auth, null); }
        public void cancelSyncAsUser(android.accounts.Account a, String auth, ComponentName n, int user) { cancelSync(a, auth, n); }
        public void cancelRequest(SyncRequest r) { if (r == null) return; if (r.isPeriodic()) Sync.get().never(r.getAccount(), r.getProvider(), r.getBundle()); Sync.get().cancel(r.getAccount(), r.getProvider(), new Bundle(r.getBundle())); }
        public void addPeriodicSync(android.accounts.Account a, String auth, Bundle x, long s) { both(a, auth); Sync.get().every(a, auth, x, s); }
        public void removePeriodicSync(android.accounts.Account a, String auth, Bundle x) { both(a, auth); Sync.get().never(a, auth, x); }
        public List<PeriodicSync> getPeriodicSyncs(android.accounts.Account a, String auth, ComponentName n) { both(a, auth); return Sync.get().every(a, auth); }
        public boolean isSyncActive(android.accounts.Account a, String auth, ComponentName n) { return Sync.get().runs(a, auth); }
        public boolean isSyncPending(android.accounts.Account a, String auth, ComponentName n) { return Sync.get().waits(a, auth); }
        public boolean isSyncPendingAsUser(android.accounts.Account a, String auth, ComponentName n, int user) { return Sync.get().waits(a, auth); }
        public List<SyncInfo> getCurrentSyncs() { return Sync.get().current(); }
        public List<SyncInfo> getCurrentSyncsAsUser(int user) { return Sync.get().current(); }
        public SyncStatusInfo getSyncStatus(android.accounts.Account a, String auth, ComponentName n) { return Sync.get().status(a, auth); }
        public SyncStatusInfo getSyncStatusAsUser(android.accounts.Account a, String auth, ComponentName n, int user) { return Sync.get().status(a, auth); }
        public void addStatusChangeListener(int mask, ISyncStatusObserver o) { Sync.get().listen(mask, o); }
        public void removeStatusChangeListener(ISyncStatusObserver o) { Sync.get().unlisten(o); }
        /** Who changes this or copies it has its lock: threads of the app come and go here all the time, and nobody is alone in a service for ever. */
        final ArrayList<Object[]> obs = new ArrayList<>();
        public void registerContentObserver(Uri u, boolean desc, android.database.IContentObserver o, int user, int sdk) { boolean media = Store.MEDIA.equals(u.getAuthority()); synchronized (obs) { obs.add(new Object[] { u, desc, o }); if (media && gallery++ == 0) Sys.eager(true); } }
        public void unregisterContentObserver(android.database.IContentObserver o) { synchronized (obs) { for (int i = obs.size() - 1; i >= 0; i--) if (((android.database.IContentObserver) obs.get(i)[2]).asBinder() == o.asBinder()) if (Store.MEDIA.equals(((Uri) obs.remove(i)[0]).getAuthority()) && --gallery == 0) Sys.eager(false); } }
        public void notifyChange(Uri[] us, android.database.IContentObserver from, boolean self, int flags, int user, int sdk, String pkg) {
            if ((flags & ContentResolver.NOTIFY_SYNC_TO_NETWORK) != 0) Sync.local(us);
            Object[][] l;
            synchronized (obs) { l = obs.toArray(new Object[0][]); }
            for (Object[] o : l) for (Uri u : us) {
                String a = String.valueOf(o[0]), b = u.toString();
                if (!(a.equals(b) || a.startsWith(b) || (Boolean) o[1] && b.startsWith(a))) continue;
                android.database.IContentObserver c = (android.database.IContentObserver) o[2];
                if (from != null && c.asBinder() == from.asBinder() && !self) continue;
                try { c.onChangeEtc(false, new Uri[] { u }, flags, user); } catch (RemoteException e) { }
            }
        }
    }
}
