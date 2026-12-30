package tinydroid;

import android.app.PendingIntent;
import android.app.role.*;
import android.content.Intent;
import android.net.Uri;
import android.os.*;
import com.android.internal.telephony.ISms;
import java.io.*;
import java.util.*;

/** Which app is the one for messages, for calls: whoever was chosen (Ask). A line role=package for each. */
public abstract class Roles extends IRoleManager.Stub {
    static final String PRE = "android.app.role.", SMS = PRE + "SMS", DIALER = PRE + "DIALER";
    private static final File FILE = new File("/data/system/roles");
    private static final List<IOnRoleHoldersChangedListener> ears = new java.util.concurrent.CopyOnWriteArrayList<>();
    private static ArrayList<String> all() { ArrayList<String> l = new ArrayList<>(); if (FILE.exists()) try { for (String s : Apps.read(FILE).split("\n")) if (s.indexOf('=') > 0) l.add(s); } catch (IOException e) { } return l; }
    /** The app that has it, if it is still there */
    static String holder(String role) {
        for (String s : all()) if (s.startsWith(role + "=")) { String p = s.substring(role.length() + 1); return p.equals(Pm.get().app.packageName) || Apps.find(p) != null ? p : null; }
        return null;
    }
    static boolean held(String role) { return Pm.get().app != null && Pm.get().app.packageName.equals(holder(role)); }
    static boolean known(String role) { return SMS.equals(role) || DIALER.equals(role); }
    /** Can the app do what somebody expects from it then? For messages that takes four parts (SmsApplication looks for them), for calls a page to dial. */
    static boolean able(android.content.Context c, String role) {
        String me = Pm.get().app.packageName;
        if (role.equals(DIALER)) return !Pm.get().activities(new Intent(Intent.ACTION_DIAL).setPackage(me), null, 0).isEmpty();
        for (com.android.internal.telephony.SmsApplication.SmsApplicationData a : com.android.internal.telephony.SmsApplication.getApplicationCollection(c)) if (a.mPackageName.equals(me)) return true;
        return false;
    }
    static void give(String role, String pkg) {
        synchronized (FILE) {
            ArrayList<String> l = all();
            l.removeIf(s -> s.startsWith(role + "="));
            if (pkg != null) l.add(role + "=" + pkg);
            Apps.write(FILE, String.join("\n", l).getBytes());
        }
        // the app could do nothing with it otherwise
        if (pkg != null && pkg.equals(Pm.get().app.packageName)) for (Ask.Group g : Ask.GROUPS) if (!g.name.equals("CALENDAR")) g.allow();
        if (pkg != null && pkg.equals(Pm.get().app.packageName)) Ask.PHONE.allow();
        for (IOnRoleHoldersChangedListener e : ears) try { e.onRoleHoldersChanged(role, 0); } catch (RemoteException x) { }
        if (SMS.equals(role)) Am.get().tell(new Intent("android.provider.action.DEFAULT_SMS_PACKAGE_CHANGED").putExtra("android.provider.extra.IS_DEFAULT_SMS_APP", pkg != null));
    }

    public boolean isRoleAvailable(String role) { return known(role); }
    public boolean isRoleHeld(String role, String pkg) { return pkg.equals(holder(role)); }
    public List<String> getRoleHoldersAsUser(String role, int user) { String p = holder(role); return p == null ? new ArrayList<>() : new ArrayList<>(Collections.singletonList(p)); }
    public String getDefaultSmsPackage(int user) { return holder(SMS); }
    public void addOnRoleHoldersChangedListenerAsUser(IOnRoleHoldersChangedListener l, int user) { ears.add(l); }
    public void removeOnRoleHoldersChangedListenerAsUser(IOnRoleHoldersChangedListener l, int user) { ears.removeIf(x -> x.asBinder() == l.asBinder()); }

    public abstract static class Telecom extends com.android.internal.telecom.ITelecomService.Stub {
        public String getDefaultDialerPackage() { return holder(DIALER); }
        public String getDefaultDialerPackageForUser(int user) { return holder(DIALER); }
    }

    /** Messages go nowhere: there is no net for them, and the app hears that at once. */
    public abstract static class Sms extends ISms.Stub {
        private static void no(PendingIntent p) { if (p != null) try { p.send(android.telephony.SmsManager.RESULT_ERROR_NO_SERVICE); } catch (PendingIntent.CanceledException e) { } }
        private static void no(List<PendingIntent> l) { if (l != null) for (PendingIntent p : l) no(p); }
        public int getPreferredSmsSubscription() { return Radio.Card.in() ? 1 : -1; }
        public android.os.Bundle getCarrierConfigValuesForSubscriber(int sub) { return new android.os.Bundle(android.telephony.CarrierConfigManager.getDefaultConfig()); }
        public void sendDataForSubscriber(int sub, String pkg, String feat, String to, String sc, int port, byte[] b, PendingIntent sent, PendingIntent got) { no(sent); }
        public void sendTextForSubscriber(int sub, String pkg, String feat, String to, String sc, String text, PendingIntent sent, PendingIntent got, boolean keep, long id) { no(sent); }
        public void sendTextForSubscriberWithOptions(int sub, String pkg, String feat, String to, String sc, String text, PendingIntent sent, PendingIntent got, boolean keep, int prio, boolean more, int valid) { no(sent); }
        public void sendMultipartTextForSubscriber(int sub, String pkg, String feat, String to, String sc, List<String> text, List<PendingIntent> sent, List<PendingIntent> got, boolean keep, long id) { no(sent); }
        public void sendMultipartTextForSubscriberWithOptions(int sub, String pkg, String feat, String to, String sc, List<String> text, List<PendingIntent> sent, List<PendingIntent> got, boolean keep, int prio, boolean more, int valid) { no(sent); }
        public void sendStoredText(int sub, String pkg, String feat, Uri u, String sc, PendingIntent sent, PendingIntent got) { no(sent); }
        public void sendStoredMultipartText(int sub, String pkg, String feat, Uri u, String sc, List<PendingIntent> sent, List<PendingIntent> got) { no(sent); }
    }
}
