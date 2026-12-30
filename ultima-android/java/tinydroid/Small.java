// Some texts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.media.audiofx.AudioEffect;
import java.util.UUID;
import android.app.IUiModeManager;
import android.app.UiModeManager;
import android.app.usage.IUsageStatsManager;
import android.app.usage.UsageStatsManager;
import android.content.ComponentName;
import android.content.res.Configuration;
import android.content.res.Resources;
import android.graphics.Rect;
import android.hardware.biometrics.*;
import android.media.*;
import android.os.*;
import android.view.autofill.*;
import com.android.internal.os.IResultReceiver;
import java.lang.reflect.Constructor;
import java.util.*;

/** Services that have hardware behind them on some phones; here they say that there is none. */
final class Small {
    public abstract static class Auth extends IAuthService.Stub {
        public int canAuthenticate(String pkg, int user, int kinds) { return BiometricManager.BIOMETRIC_ERROR_NO_HARDWARE; }
        /** Whoever asks for a finger all the same hears it, too, instead of waiting for ever. */
        public void authenticate(IBinder token, long session, int user, IBiometricServiceReceiver r, String pkg, Bundle b) throws RemoteException { r.onError(0, BiometricConstants.BIOMETRIC_ERROR_HW_NOT_PRESENT, 0); }
    }

    /** Nobody manages this device, so nothing is laid down for an app; it gets an empty Bundle, never none */
    public abstract static class Rules extends android.content.IRestrictionsManager.Stub {
        public Bundle getApplicationRestrictions(String pkg) { return new Bundle(); }
        public boolean hasRestrictionsProvider() { return false; }
    }
    /** One person, and no part of the device that belongs to an employer */
    public abstract static class Profiles extends android.content.pm.ICrossProfileApps.Stub {
        public List<UserHandle> getTargetUserProfiles(String pkg) { return new ArrayList<>(); }
    }
    /** Files are not sealed by the kernel (fs-verity) */
    public abstract static class Whole extends android.security.IFileIntegrityService.Stub {
        public boolean isApkVeritySupported() { return false; }
        public boolean isAppSourceCertificateTrusted(byte[] c, String pkg) { return false; }
    }
    /** Nobody shows slices, and whoever offers some finds that none is pinned */
    public abstract static class Slices extends android.app.slice.ISliceManager.Stub {
        public android.app.slice.SliceSpec[] getPinnedSpecs(android.net.Uri u, String pkg) { throw new IllegalStateException("Slice " + u + " not pinned"); }
        public android.net.Uri[] getPinnedSlices(String pkg) { return new android.net.Uri[0]; }
        public int checkSlicePermission(android.net.Uri u, String pkg, String auth, int pid, int uid, String[] auto) { return uid == Pm.UID ? 0 : -1; }
    }
    /** Nothing here can shake: whoever asks about effects gets an answer for each */
    public abstract static class Shake extends IVibratorService.Stub {
        public boolean hasVibrator() { return false; }
        public int[] areEffectsSupported(int[] e) { int[] r = new int[e.length]; Arrays.fill(r, Vibrator.VIBRATION_EFFECT_SUPPORT_NO); return r; }
        public boolean[] arePrimitivesSupported(int[] p) { return new boolean[p.length]; }
    }
    /** It never gets too warm here. */
    public abstract static class Heat extends IThermalService.Stub {
        /** Whoever registers has a lock in his hand, so the app hears it a moment later. */
        public boolean registerThermalStatusListener(IThermalStatusListener l) { new Handler(Looper.getMainLooper()).post(() -> { try { l.onStatusChange(PowerManager.THERMAL_STATUS_NONE); } catch (RemoteException e) { } }); return true; }
        public boolean unregisterThermalStatusListener(IThermalStatusListener l) { return true; }
        public boolean registerThermalEventListener(IThermalEventListener l) { return true; }
        public boolean registerThermalEventListenerWithType(IThermalEventListener l, int type) { return true; }
        public boolean unregisterThermalEventListener(IThermalEventListener l) { return true; }
        public float getThermalHeadroom(int seconds) { return Float.NaN; }
    }
    /** The number of the device is for apps of the system. Old apps that may use the phone are told that it is not known, the others get an exception; never nothing. */
    public abstract static class Serial extends IDeviceIdentifiersPolicyService.Stub {
        public String getSerial() { return getSerialForPackage(Pm.get().app.packageName, null); }
        public String getSerialForPackage(String pkg, String feature) {
            if (Pm.get().app.applicationInfo.targetSdkVersion < Build.VERSION_CODES.Q && Pm.get().perm("android.permission.READ_PHONE_STATE", pkg) == 0) return Build.UNKNOWN;
            throw new SecurityException("getSerial: The user " + Binder.getCallingUid() + " does not meet the requirements to access device identifiers.");
        }
    }
    /** An ordinary device, dark or light as the app sees it. */
    public abstract static class Modes extends IUiModeManager.Stub {
        public int getCurrentModeType() { return Configuration.UI_MODE_TYPE_NORMAL; }
        public int getNightMode() { return Boot.config().isNightModeActive() ? UiModeManager.MODE_NIGHT_YES : UiModeManager.MODE_NIGHT_NO; }
    }
    /**
     * Forms are filled in by nobody, as on a phone whose owner has chosen no service for that. Views ask in the middle of being laid out and rely on it that there is
     * somebody to ask, and whoever asks waits for the answer: every question gets one.
     */
    public abstract static class Fill extends IAutoFillManager.Stub {
        /** Also no, nothing, and the list of nobody */
        private static void no(IResultReceiver r) throws RemoteException { if (r != null) r.send(0, null); }
        public void addClient(IAutoFillManagerClient c, ComponentName who, int user, IResultReceiver r) throws RemoteException { no(r); }
        public void startSession(IBinder activity, IBinder app, AutofillId id, Rect at, AutofillValue v, int user, boolean calls, int flags, ComponentName who, boolean compat, IResultReceiver r) throws RemoteException { r.send(AutofillManager.NO_SESSION, null); }
        public void restoreSession(int id, IBinder activity, IBinder app, IResultReceiver r) throws RemoteException { no(r); }
        public void isServiceSupported(int user, IResultReceiver r) throws RemoteException { no(r); }
        public void isServiceEnabled(int user, String pkg, IResultReceiver r) throws RemoteException { no(r); }
        public void isFieldClassificationEnabled(IResultReceiver r) throws RemoteException { no(r); }
        public void getFillEventHistory(IResultReceiver r) throws RemoteException { no(r); }
        public void getUserData(IResultReceiver r) throws RemoteException { no(r); }
        public void getUserDataId(IResultReceiver r) throws RemoteException { no(r); }
        public void getAutofillServiceComponentName(IResultReceiver r) throws RemoteException { no(r); }
        public void getAvailableFieldClassificationAlgorithms(IResultReceiver r) throws RemoteException { no(r); }
        public void getDefaultFieldClassificationAlgorithm(IResultReceiver r) throws RemoteException { no(r); }
        public void setAugmentedAutofillWhitelist(List<String> pkgs, List<ComponentName> activities, IResultReceiver r) throws RemoteException { r.send(AutofillManager.RESULT_CODE_NOT_SERVICE, null); }
    }
    /** The app that runs is in use. */
    public abstract static class Usage extends IUsageStatsManager.Stub {
        public int getAppStandbyBucket(String pkg, String who, int user) { return UsageStatsManager.STANDBY_BUCKET_ACTIVE; }
    }

    /** Where sound goes: the speaker of the device, and nowhere else. */
    public abstract static class Routes extends IMediaRouterService.Stub {
        private static final String ID = "DEFAULT_ROUTE", BY = "com.android.server.media/.SystemMediaRoute2Provider";
        public List<MediaRoute2Info> getSystemRoutes() {
            Resources r = Resources.getSystem();
            return new ArrayList<>(Collections.singletonList(new MediaRoute2Info.Builder(ID, r.getText(r.getIdentifier("default_audio_route_name", "string", "android")))
                .setSystemRoute(true).setProviderId(BY).setType(MediaRoute2Info.TYPE_BUILTIN_SPEAKER).setConnectionState(MediaRoute2Info.CONNECTION_STATE_CONNECTED)
                .setVolumeHandling(MediaRoute2Info.PLAYBACK_VOLUME_VARIABLE).setVolume(Loud.get().getStreamVolume(AudioManager.STREAM_MUSIC)).setVolumeMax(Loud.get().getStreamMaxVolume(AudioManager.STREAM_MUSIC))
                .addFeature(MediaRoute2Info.FEATURE_LIVE_AUDIO).addFeature(MediaRoute2Info.FEATURE_LIVE_VIDEO).addFeature(MediaRoute2Info.FEATURE_LOCAL_PLAYBACK).build()));
        }
        public RoutingSessionInfo getSystemSessionInfo() { return new RoutingSessionInfo.Builder("SYSTEM_SESSION", "").setSystemSession(true).setProviderId(BY).addSelectedRoute(ID).build(); }
        public void registerRouter2(IMediaRouter2 r, String pkg) { try { r.notifyRoutesAdded(getSystemRoutes()); } catch (RemoteException e) { } }
    }
    /** The effects of core/src/fw/effects.rs: kind, name */
    private static final Object[][] EFFECTS = { { AudioEffect.EFFECT_TYPE_EQUALIZER, "Equalizer" }, { AudioEffect.EFFECT_TYPE_BASS_BOOST, "Dynamic Bass Boost" }, { AudioEffect.EFFECT_TYPE_LOUDNESS_ENHANCER, "Loudness Enhancer" }, { AudioEffect.EFFECT_TYPE_DYNAMICS_PROCESSING, "Dynamics Processing" } };
    private static AudioEffect.Descriptor effect(UUID kind, String name) { return new AudioEffect.Descriptor(kind.toString(), new UUID(kind.getMostSignificantBits(), 1).toString(), AudioEffect.EFFECT_INSERT, name, "Tinydroid"); }
    static Object[] effects() { AudioEffect.Descriptor[] d = new AudioEffect.Descriptor[EFFECTS.length]; for (int i = 0; i < d.length; i++) d[i] = effect((UUID) EFFECTS[i][0], (String) EFFECTS[i][1]); return d; }
    static int effect(String kind, Object[] to) { UUID k = UUID.fromString(kind); String n = "Effect"; for (Object[] e : EFFECTS) if (e[0].equals(k)) n = (String) e[1]; to[0] = effect(k, n); return AudioEffect.SUCCESS; }
    /** The runtime asks for these in place of AudioSystem.listAudioPorts: a speaker and a microphone. */
    static int ports(ArrayList<AudioPort> l, int[] generation) throws Exception {
        Constructor<?> p = AudioDevicePort.class.getDeclaredConstructors()[0], h = p.getParameterTypes()[0].getDeclaredConstructor(int.class);
        h.setAccessible(true); p.setAccessible(true);
        for (int i = 0; i < 2; i++)
            l.add((AudioPort) p.newInstance(h.newInstance(i + 1), i == 0 ? "Speaker" : "Built-In Mic", new int[] { 48000 }, new int[] { i == 0 ? AudioFormat.CHANNEL_OUT_STEREO : AudioFormat.CHANNEL_IN_MONO },
                new int[0], new int[] { AudioFormat.ENCODING_PCM_16BIT }, new AudioGain[0], i == 0 ? AudioSystem.DEVICE_OUT_SPEAKER : AudioSystem.DEVICE_IN_BUILTIN_MIC, i == 0 ? "" : "bottom", new int[0], new int[0]));
        generation[0] = 1;
        return AudioSystem.SUCCESS;
    }
}
