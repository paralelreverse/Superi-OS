package tinydroid;

import android.os.Binder;
import android.os.IBinder;
import java.util.HashMap;

/**
 * ServiceManager without a service manager: a service exists once somebody asks for it. The threads of the app run through the services themselves, but nobody is interrupted
 * in the middle of one (core/src/front.rs `serve`), so their lists and fields need no locks. That holds until somebody waits for something (a lock, a file, a class that is being
 * loaded), and for 3 ms: what must not come apart then needs a lock of its own.
 */
public final class Services {
    static final HashMap<String, IBinder> live = new HashMap<>();
    /** name, interface: services that only need to exist */
    static final String[] AUTO = {
        "usb", "android.hardware.usb.IUsbManager",
        "accessibility", "android.view.accessibility.IAccessibilityManager", "alarm", "android.app.IAlarmManager",
        "android.service.gatekeeper.IGateKeeperService", "android.service.gatekeeper.IGateKeeperService", "backup", "android.app.backup.IBackupManager", "app_binding", "", "app_prediction", "", "appops", "com.android.internal.app.IAppOpsService", "appwidget", "com.android.internal.appwidget.IAppWidgetService",
        "batteryproperties", "android.os.IBatteryPropertiesRegistrar", "batterystats", "com.android.internal.app.IBatteryStats",
        "biometric", "", "bluetooth_manager", "android.bluetooth.IBluetoothManager", "clipboard", "android.content.IClipboard", "color_display", "android.hardware.display.IColorDisplayManager",
        "connectivity", "android.net.IConnectivityManager", "content", "android.content.IContentService", "content_capture", "", "country_detector", "android.location.ICountryDetector",
        "device_policy", "android.app.admin.IDevicePolicyManager", "deviceidle", "android.os.IDeviceIdleController", "dropbox", "com.android.internal.os.IDropBoxManagerService", "graphicsstats", "",
        "input_method", "com.android.internal.view.IInputMethodManager", "iphonesubinfo", "com.android.internal.telephony.IPhoneSubInfo",
        "jobscheduler", "android.app.job.IJobScheduler", "location", "android.location.ILocationManager",
        "media.camera", "", "media.audio_policy", "",
        "mount", "android.os.storage.IStorageManager",
        "nfc", "", "permissionmgr", "android.permission.IPermissionManager", "phone", "com.android.internal.telephony.ITelephony",
        "platform_compat", "com.android.internal.compat.IPlatformCompat", "power", "android.os.IPowerManager", "procstats", "",
        "sensorservice", "", "statusbar", "com.android.internal.statusbar.IStatusBarService",
        "storagestats", "android.app.usage.IStorageStatsManager", "telephony.registry", "com.android.internal.telephony.ITelephonyRegistry",
        "textclassification", "", "textservices", "com.android.internal.textservice.ITextServicesManager", "trust", "android.app.trust.ITrustManager",
        "uri_grants", "android.app.IUriGrantsManager", "user", "android.os.IUserManager",
        "wallpaper", "android.app.IWallpaperManager",
        "euicc", "", "fingerprint", "", "consumer_ir", "android.hardware.IConsumerIrService", "simphonebook", "", "wifiscanner", "", "wifip2p", "", "incremental", "", "system_config", "", "network_score", "", "midi", "android.media.midi.IMidiManager", "companiondevice", "", "persistent_data_block", "", "blob_store", "android.app.blob.IBlobStoreManager", "ipsec", "android.net.IIpSecService", "hardware_properties", "android.os.IHardwarePropertiesManager", "tethering", "", "vrmanager", "", "stats", "", "statscompanion", "", "gpu", "", "imms", "", "ircs", "", "telephony_ims", "",
    };

    /** Called by the runtime in place of ServiceManager.getService. */
    static IBinder get(String name) {
        synchronized (live) { if (live.containsKey(name)) return live.get(name); }
        // making it takes a while the first time, and may ask for others: somebody else may have been quicker
        IBinder b = make(name);
        synchronized (live) { if (!live.containsKey(name)) live.put(name, b); return live.get(name); }
    }

    static IBinder make(String name) {
        switch (name) {
            case "activity": return Am.get();
            case "activity_task": return Atm.get();
            case "package": return Pm.get();
            case "window": return Wm.get();
            case "display": return Sys.implement(Misc.Display.class);
            case "input": return Sys.implement(Misc.Input.class);
            case "user": return Sys.implement(Misc.User.class);
            case "appops": return Sys.implement(Ops.class);
            case "power": return Sys.implement(Misc.Power.class);
            case "connectivity": return Sys.implement(Misc.Net.class);
            case "netpolicy": return Sys.implement(Misc.Policy.class);
            case "network_management": return Sys.implement(Misc.Wires.class);
            case "clipboard": return Sys.implement(Misc.Clip.class);
            case "audio": return Sys.implement(Loud.class);
            case "role": return Sys.implement(Roles.class);
            case "telecom": return Sys.implement(Roles.Telecom.class);
            case "isms": return Sys.implement(Roles.Sms.class);
            case "phone": return Sys.implement(Misc.Phone.class);
            case "input_method": return Sys.implement(Misc.Ime.class);
            case "wallpaper": return Sys.implement(Misc.Wall.class);
            case "mount": return Sys.implement(Misc.Storage.class);
            case "storagestats": return Sys.implement(Misc.Sizes.class);
            case "uri_grants": return Sys.implement(Misc.Grants.class);
            case "permissionmgr": return Sys.implement(Misc.Perm.class);
            case "appwidget": return Sys.implement(Widgets.class);
            case "deviceidle": return Sys.implement(Misc.Idle.class);
            case "accessibility": return Sys.implement(Access.class);
            case "alarm": return Sys.implement(Misc.Alarm.class);
            case "content": return Sys.implement(Misc.Content.class);
            case "media_session": return Sys.implement(Stage.Manager.class);
            case "batteryproperties": return Sys.implement(Misc.Batt.class);
            case "notification": return Sys.implement(Notes.class);
            case "android.security.keystore": return Sys.implement(Keys.class);
            case "auth": return Sys.implement(Small.Auth.class);
            case "media_router": return Sys.implement(Small.Routes.class);
            case "batterystats": return Sys.implement(Extra.Stats.class);
            case "carrier_config": return Sys.implement(Extra.Carrier.class);
            case "search": return Sys.implement(Extra.Search.class);
            case "jobscheduler": return Jobs.get();
            case "wifi": return Sys.implement(Radio.Wifi.class);
            case "isub": return Sys.implement(Radio.Card.class);
            case "netstats": return Sys.implement(Radio.Traffic.class);
            case "servicediscovery": return Sys.implement(Radio.Near.class);
            case "tethering": return Sys.implement(Radio.Tether.class);
            case "shortcut": return Sys.implement(Shortcuts.class);
            case "thermalservice": return Sys.implement(Small.Heat.class);
            case "uimode": return Sys.implement(Small.Modes.class);
            case "usagestats": return Sys.implement(Small.Usage.class);
            case "autofill": return Sys.implement(Small.Fill.class);
            case "restrictions": return Sys.implement(Small.Rules.class);
            case "vibrator": return Sys.implement(Small.Shake.class);
            case "launcherapps": return Sys.implement(Pm.Starters.class);
            case "print": return Sys.implement(Paper.Manager.class);
            case "crossprofileapps": return Sys.implement(Small.Profiles.class);
            case "file_integrity": return Sys.implement(Small.Whole.class);
            case "slice": return Sys.implement(Small.Slices.class);
            case "device_identifiers": return Sys.implement(Small.Serial.class);
            case "account": return Accounts.get();
            case "webviewupdate": return Sys.implement(Web.Update.class);
        }
        for (int i = 0; i < AUTO.length; i += 2) {
            if (!AUTO[i].equals(name)) continue;
            if (AUTO[i + 1].isEmpty()) return null;
            try { return (IBinder) Sys.implement(Class.forName(AUTO[i + 1] + "$Stub")); } catch (ClassNotFoundException e) { return null; }
        }
        android.util.Log.d("tinydroid", "no service " + name);
        return null;
    }
}
