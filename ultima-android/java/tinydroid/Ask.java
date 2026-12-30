package tinydroid;

import android.accounts.*;
import android.app.*;
import android.content.*;
import android.net.Uri;
import android.os.*;
import java.io.*;
import java.util.*;

import static tinydroid.Sys.tr;

/**
 * Asks whether an app may see the contacts, the calendar, the messages or the calls of this device, whether it is to be the one for messages, and which account it means. Camera,
 * microphone, place and phone are refused without a question, because there are none here.
 */
public final class Ask extends Activity {
    static final class Group {
        final String name; final String[] perms;
        Group(String name, String... perms) { this.name = name; this.perms = perms; for (int i = 0; i < perms.length; i++) perms[i] = "android.permission." + perms[i]; }
        boolean of(String p) { return Arrays.asList(perms).contains(p); }
        String label() { switch (name) { case "CONTACTS": return tr("Contacts"); case "CALENDAR": return tr("Calendar"); case "SMS": return tr("SMS"); default: return tr("Call logs"); } }
        /** What a phone asks, word for word */
        String asks(String app) {
            switch (name) {
                case "CONTACTS": return tr("Allow {0} to access your contacts?", app);
                case "CALENDAR": return tr("Allow {0} to access your calendar?", app);
                case "SMS": return tr("Allow {0} to send and view SMS messages?", app);
                default: return tr("Allow {0} to access your phone call logs?", app);
            }
        }
        /** Does the app say in its manifest that it wants any of them? */
        boolean wanted() { for (String p : perms) if (Pm.get().app.requestedPermissions.contains(p)) return true; return false; }
        boolean allowed() { for (String p : perms) if (Pm.granted.contains(p)) return true; return false; }
        void allow() { Pm.grants(Pm.get().app.packageName, s -> { for (String p : perms) if (Pm.get().app.requestedPermissions.contains(p)) { s.add(p); Pm.granted.add(p); } }); refused(0); }
        void take() { Pm.grants(Pm.get().app.packageName, s -> { for (String p : perms) { s.remove(p); Pm.granted.remove(p); } }); }
        /** How often somebody has said no. After the second time nobody asks any more. */
        int refused() { for (String s : no()) if (s.startsWith(name + "=")) return Integer.parseInt(s.substring(name.length() + 1)); return 0; }
        void refused(int n) { synchronized (Pm.GRANTS) { ArrayList<String> l = no(); if (l.isEmpty() && n == 0) return; l.removeIf(s -> s.startsWith(name + "=")); if (n > 0) l.add(name + "=" + n); File f = file(); f.getParentFile().mkdirs(); if (l.isEmpty()) f.delete(); else Apps.write(f, String.join("\n", l).getBytes()); } }
    }
    private static File file() { return new File("/data/system/refusals", Pm.get().app.packageName); }
    private static ArrayList<String> no() { ArrayList<String> l = new ArrayList<>(); if (file().exists()) try { for (String s : Apps.read(file()).split("\n")) if (s.indexOf('=') > 0) l.add(s); } catch (IOException e) { } return l; }
    static final Group[] GROUPS = {
        new Group("CONTACTS", "READ_CONTACTS", "WRITE_CONTACTS", "GET_ACCOUNTS"),
        new Group("CALENDAR", "READ_CALENDAR", "WRITE_CALENDAR"),
        new Group("SMS", "READ_SMS", "SEND_SMS", "RECEIVE_SMS", "RECEIVE_MMS", "RECEIVE_WAP_PUSH"),
        new Group("CALL_LOG", "READ_CALL_LOG", "WRITE_CALL_LOG", "PROCESS_OUTGOING_CALLS"),
    };
    /** Comes with a role only */
    static final Group PHONE = new Group("PHONE", "READ_PHONE_STATE", "READ_PHONE_NUMBERS", "CALL_PHONE", "ANSWER_PHONE_CALLS");
    static final String PERMS = "android.content.pm.action.REQUEST_PERMISSIONS", NAMES = "android.content.pm.extra.REQUEST_PERMISSIONS_NAMES", RESULTS = "android.content.pm.extra.REQUEST_PERMISSIONS_RESULTS";
    private static final String ROLE = "android.app.role.action.REQUEST_ROLE", OWN = "android.settings.APPLICATION_DETAILS_SETTINGS",
        STAY = "android.settings.REQUEST_IGNORE_BATTERY_OPTIMIZATIONS", STAYS = "android.settings.IGNORE_BATTERY_OPTIMIZATION_SETTINGS", UNUSED = "android.intent.action.AUTO_REVOKE_PERMISSIONS",
        KEYS = "com.android.keychain.CHOOSER", CERT = "android.credentials.INSTALL", RING = android.media.RingtoneManager.ACTION_RINGTONE_PICKER, MORE = android.provider.Settings.ACTION_ADD_ACCOUNT;
    /** The page of a phone that AccountManager.newChooseAccountIntent names, and what it says there */
    static final String CHOOSER = "android.accounts.ChooseTypeAndAccountActivity";
    private static final String TYPES = "allowableAccountTypes";

    /** What a phone has a page of its own for in the settings: the page, the permission that the app has to name for it, the operation */
    private static final Object[][] SPECIAL = {
        { "android.settings.USAGE_ACCESS_SETTINGS", "PACKAGE_USAGE_STATS", AppOpsManager.OP_GET_USAGE_STATS },
        { "android.settings.action.MANAGE_OVERLAY_PERMISSION", "SYSTEM_ALERT_WINDOW", AppOpsManager.OP_SYSTEM_ALERT_WINDOW },
        { "android.settings.action.MANAGE_WRITE_SETTINGS", "WRITE_SETTINGS", AppOpsManager.OP_WRITE_SETTINGS },
        { "android.settings.MANAGE_UNKNOWN_APP_SOURCES", "REQUEST_INSTALL_PACKAGES", AppOpsManager.OP_REQUEST_INSTALL_PACKAGES },
    };
    private static Object[] special(Intent i) { for (Object[] s : SPECIAL) if (s[0].equals(i.getAction()) && Pm.get().app != null && Pm.get().app.requestedPermissions.contains("android.permission." + s[1])) return s; return null; }
    /** MediaProjectionManager.createScreenCaptureIntent */
    static final String RECORD = "com.android.systemui.media.MediaProjectionPermissionActivity";

    /** What somebody has to be asked about; a group that the app has already grows without a question. */
    static ArrayList<Group> open(String[] names) {
        ArrayList<Group> l = new ArrayList<>();
        if (names != null) for (Group g : GROUPS) for (String n : names) if (g.of(n) && Pm.get().app.requestedPermissions.contains(n) && !Pm.granted.contains(n)) { if (g.allowed()) g.allow(); else if (g.refused() < 2) l.add(g); break; }
        return l;
    }
    static boolean explain(String perm) { for (Group g : GROUPS) if (g.of(perm)) return !Pm.granted.contains(perm) && g.refused() == 1; return false; }
    static Intent answer(String[] n) { int[] r = new int[n.length]; for (int i = 0; i < n.length; i++) r[i] = Pm.get().perm(n[i], Pm.get().app.packageName); return new Intent(PERMS).putExtra(NAMES, n).putExtra(RESULTS, r); }
    /** The role that an intent wants, or null */
    private static String role(Intent i) {
        String a = String.valueOf(i.getAction());
        return a.equals(ROLE) ? i.getStringExtra("android.intent.extra.ROLE_NAME") : a.equals("android.provider.Telephony.ACTION_CHANGE_DEFAULT") ? Roles.SMS : a.equals("android.telecom.action.CHANGE_DEFAULT_DIALER") ? Roles.DIALER : null;
    }
    static boolean takes(Intent i) {
        String a = String.valueOf(i.getAction());
        if (Roles.known(role(i)) || a.equals(KEYS) || a.equals(CERT) || a.equals(RING) || special(i) != null) return true;
        if (a.equals(MORE)) return !kinds(i).isEmpty();
        // the pages of the app itself
        android.content.pm.PackageParser.Package p = Pm.get().app;
        if (p == null || !a.equals(STAYS) && (i.getData() == null || !p.packageName.equals(i.getData().getSchemeSpecificPart()))) return false;
        return a.equals(STAYS) || a.equals(OWN) || a.equals(UNUSED) || a.equals(STAY) && p.requestedPermissions.contains("android.permission.REQUEST_IGNORE_BATTERY_OPTIMIZATIONS");
    }

    private ArrayList<Group> left;
    private String label() { return String.valueOf(Pm.get().app.applicationInfo.loadLabel(getPackageManager())); }
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        Browse.clear(this);
        setResult(RESULT_CANCELED);
        // (after a new start of the process nobody waits any more, and the page of the app may still be in front)
        if (b == null) waits = getIntent().getParcelableExtra(AccountManager.KEY_ACCOUNT_MANAGER_RESPONSE); else before = b.getParcelableArrayList("before");
        Intent i = getIntent();
        String a = String.valueOf(i.getAction()), r = role(i);
        Object[] s = special(i);
        if (r != null) role(r);
        else if (s != null) special(s);
        else if (a.equals(Vpn.ASK)) vpn();
        else if (a.equals(RECORD)) say(tr("Can't record the screen"), tr("{0} wants to record or share the screen. This device can't do that yet.", label()));
        else if (a.equals(KEYS)) keys();
        else if (a.equals(RING)) ring();
        else if (a.equals(CERT)) say(null, tr("Certificates can't be installed on this device."));
        else if (a.equals(MORE) || i.hasExtra(TYPES) || i.hasExtra(AccountManager.KEY_ACCOUNTS)) { if (before == null) accounts(); }
        else if (a.equals(STAY)) stay();
        else if (takes(i)) own();
        else { left = open(i.getStringArrayExtra(NAMES)); next(); }
    }
    private AlertDialog.Builder box() { return new AlertDialog.Builder(this, android.R.style.Theme_Material_Light_Dialog_Alert); }
    private void say(String title, String text) { Browse.show(box().setTitle(title).setMessage(text).setPositiveButton(tr("OK"), null).setOnDismissListener(x -> finish())); }
    private void next() {
        if (left.isEmpty()) { String[] n = getIntent().getStringArrayExtra(NAMES); setResult(RESULT_OK, answer(n == null ? new String[0] : n)); finish(); return; }
        Group g = left.remove(0);
        Browse.show(box().setMessage(g.asks(label())).setCancelable(false)
            .setPositiveButton(tr("Allow"), (x, w) -> { g.allow(); next(); }).setNegativeButton(tr("Don't allow"), (x, w) -> { g.refused(g.refused() + 1); next(); }));
    }
    private void role(String r) {
        if (Roles.held(r)) { setResult(RESULT_OK); finish(); return; }
        if (!Roles.able(this, r)) { android.util.Log.w("tinydroid", "not made for " + r); finish(); return; }
        String old = Roles.holder(r);
        Browse.show(box().setTitle(r.equals(Roles.SMS) ? tr("Set {0} as your default SMS app?", label()) : tr("Set {0} as your default phone app?", label())).setMessage(tr("This app will be able to use SMS, contacts and call logs on this device.") + (old == null ? "" : "\n\n" + tr("Current default: {0}", old)))
            .setPositiveButton(tr("Set as default"), (x, w) -> { Roles.give(r, Pm.get().app.packageName); setResult(RESULT_OK); finish(); }).setNegativeButton(tr("Cancel"), (x, w) -> finish()).setOnCancelListener(x -> finish()));
    }
    private void special(Object[] s) {
        String p = Pm.get().app.packageName, n = label(), t; int op = (Integer) s[2];
        switch ((String) s[1]) {
            case "PACKAGE_USAGE_STATS": t = tr("Allow {0} to see which apps are used and when?", n); break;
            case "SYSTEM_ALERT_WINDOW": t = tr("Allow {0} to display over other apps?", n); break;
            case "WRITE_SETTINGS": t = tr("Allow {0} to change the settings of this device?", n); break;
            default: t = tr("Allow {0} to install other apps?", n);
        }
        Browse.show(box().setMessage(t).setPositiveButton(tr("Allow"), (x, w) -> { Ops.get().mode(op, p, AppOpsManager.MODE_ALLOWED); finish(); }).setNegativeButton(tr("Don't allow"), (x, w) -> { Ops.get().mode(op, p, AppOpsManager.MODE_ERRORED); finish(); }).setOnCancelListener(x -> finish()));
    }
    /** VpnService.prepare: nothing works without this yes, and an app that had it before loses it. */
    private void vpn() {
        if (Vpn.held()) { setResult(RESULT_OK); finish(); return; }
        Browse.show(box().setTitle(tr("Connection request")).setMessage(tr("{0} wants to set up a VPN connection that allows it to monitor network traffic. Only accept if you trust the source.", label())).setPositiveButton(tr("OK"), (x, w) -> { Vpn.give(Pm.get().app.packageName); setResult(RESULT_OK); finish(); })
            .setNegativeButton(tr("Cancel"), (x, w) -> finish()).setOnCancelListener(x -> finish()));
    }
    // ---- accounts ----
    /** The kinds that an intent means, as far as the app has a service for them: of those there can be one more. */
    private static ArrayList<AuthenticatorDescription> kinds(Intent i) {
        String[] t = i.getStringArrayExtra(MORE.equals(i.getAction()) ? android.provider.Settings.EXTRA_ACCOUNT_TYPES : TYPES);
        ArrayList<AuthenticatorDescription> l = new ArrayList<>(Arrays.asList(Accounts.get().getAuthenticatorTypes(0)));
        if (t != null) l.removeIf(d -> !Arrays.asList(t).contains(d.type));
        return l;
    }
    private static Account[] seen() { return Accounts.get().getAccountsAsUser(null, 0, null); }
    private String named(AuthenticatorDescription d) { CharSequence s = d.labelId == 0 ? null : getPackageManager().getText(d.packageName, d.labelId, null); return s == null ? d.type : s.toString(); }
    /** Who was there when somebody went to add one more; null while nobody does */
    private ArrayList<Account> before;
    /** There was something to choose from */
    private boolean listed;
    /** Somebody who waits for an answer without having opened this page: Accounts.getAccountByTypeAndFeatures */
    private AccountManagerResponse waits;
    @Override protected void onSaveInstanceState(Bundle b) { super.onSaveInstanceState(b); if (before != null) b.putParcelableArrayList("before", before); }
    /** Which one is meant: one of those that the app sees anyway, or a new one. On a phone nobody hears why there is nothing to choose from. */
    private void accounts() {
        Intent i = getIntent();
        Parcelable[] of = i.getParcelableArrayExtra(AccountManager.KEY_ACCOUNTS);
        String[] t = i.getStringArrayExtra(TYPES);
        ArrayList<Account> l = new ArrayList<>(), only = i.getParcelableArrayListExtra("allowableAccounts");
        if (of != null) for (Parcelable a : of) l.add((Account) a);
        else if (!MORE.equals(i.getAction())) for (Account a : seen()) if ((t == null || Arrays.asList(t).contains(a.type)) && (only == null || only.contains(a))) l.add(a);
        ArrayList<AuthenticatorDescription> more = of != null ? new ArrayList<>() : kinds(i);
        listed = !l.isEmpty() || more.size() > 1;
        if (!listed) {
            if (more.isEmpty()) say(tr("No accounts"), tr("{0} wants to use an account of this device, but there is none that fits.", label())); else add(more.get(0).type);
            return;
        }
        ArrayList<String> names = new ArrayList<>();
        for (Account a : l) names.add(a.name);
        for (AuthenticatorDescription d : more) names.add(more.size() == 1 ? tr("Add account") : tr("Add account: {0}", named(d)));
        int[] at = { Math.max(0, l.indexOf(i.getParcelableExtra("selectedAccount"))) };
        String title = i.getStringExtra("descriptionTextOverride");
        Browse.show(box().setTitle(title == null ? tr("Choose an account for {0}", label()) : title).setSingleChoiceItems(names.toArray(new String[0]), at[0], (x, k) -> at[0] = k)
            .setPositiveButton(tr("OK"), (x, w) -> { if (at[0] < l.size()) answer(l.get(at[0])); else add(more.get(at[0] - l.size()).type); })
            .setNegativeButton(tr("Cancel"), (x, w) -> finish()).setOnCancelListener(x -> finish()));
    }
    /** The service of the app knows how, and mostly has a page for it. */
    private void add(String type) {
        Intent i = getIntent();
        before = new ArrayList<>(Arrays.asList(seen()));
        AccountManager.get(this).addAccount(type, i.getStringExtra("authTokenType"), i.getStringArrayExtra("addAccountRequiredFeatures"), i.getBundleExtra("addAccountOptions"), null, f -> {
            try {
                Bundle b = f.getResult();
                Intent p = b.getParcelable(AccountManager.KEY_INTENT);
                if (p == null) answer(new Account(b.getString(AccountManager.KEY_ACCOUNT_NAME), b.getString(AccountManager.KEY_ACCOUNT_TYPE))); else startActivityForResult(new Intent(p).setFlags(p.getFlags() & ~Intent.FLAG_ACTIVITY_NEW_TASK), 1);
            } catch (Exception e) { android.util.Log.w("tinydroid", "no new account: " + e); finish(); }
        }, null);
    }
    @Override protected void onActivityResult(int req, int code, Intent d) {
        String n = d == null ? null : d.getStringExtra(AccountManager.KEY_ACCOUNT_NAME), t = d == null ? null : d.getStringExtra(AccountManager.KEY_ACCOUNT_TYPE);
        Account a = code == RESULT_OK && n != null && t != null ? new Account(n, t) : null;
        // not every page says who has come in there
        if (a == null) for (Account x : seen()) if (!before.contains(x)) a = x;
        before = null;
        if (a != null) answer(a); else if (listed) accounts(); else finish();
    }
    private void answer(Account a) {
        Intent d = new Intent().putExtra(AccountManager.KEY_ACCOUNT_NAME, a.name).putExtra(AccountManager.KEY_ACCOUNT_TYPE, a.type);
        setResult(RESULT_OK, d);
        if (waits != null) waits.onResult(d.getExtras());
        waits = null;
        finish();
    }
    @Override protected void onDestroy() { super.onDestroy(); if (waits != null) waits.onError(AccountManager.ERROR_CODE_CANCELED, "canceled"); }
    /** KeyChain.choosePrivateKeyAlias: whoever asks waits for an answer, and nobody has installed a certificate here. */
    private void keys() {
        Browse.show(box().setTitle(tr("No certificates")).setMessage(tr("{0} asks for a certificate to sign in, but there is none on this device.", label())).setPositiveButton(tr("OK"), null).setOnDismissListener(x -> {
            IBinder b = getIntent().getExtras() == null ? null : getIntent().getExtras().getBinder("response");
            if (b != null) try { android.security.IKeyChainAliasCallback.Stub.asInterface(b).alias(null); } catch (RemoteException e) { }
            finish();
        }));
    }
    /** RingtoneManager.ACTION_RINGTONE_PICKER: the sound of the device, or none. There are no others here; the one that the app has now stays when nobody chooses. */
    private void ring() {
        Intent i = getIntent();
        Uri now = i.getParcelableExtra(android.media.RingtoneManager.EXTRA_RINGTONE_EXISTING_URI), std = i.getParcelableExtra(android.media.RingtoneManager.EXTRA_RINGTONE_DEFAULT_URI);
        if (std == null) std = android.media.RingtoneManager.getDefaultUri(i.getIntExtra(android.media.RingtoneManager.EXTRA_RINGTONE_TYPE, android.media.RingtoneManager.TYPE_RINGTONE));
        ArrayList<String> names = new ArrayList<>(); ArrayList<Uri> l = new ArrayList<>();
        // an app that wants no "default" still has to get a sound from somewhere
        names.add(tr("Default sound")); l.add(std);
        if (i.getBooleanExtra(android.media.RingtoneManager.EXTRA_RINGTONE_SHOW_SILENT, true)) { names.add(tr("Silent")); l.add(null); }
        int[] at = { l.indexOf(now) };
        CharSequence title = i.getCharSequenceExtra(android.media.RingtoneManager.EXTRA_RINGTONE_TITLE);
        Browse.show(box().setTitle(title == null ? tr("Sounds") : title).setSingleChoiceItems(names.toArray(new String[0]), at[0], (x, k) -> at[0] = k)
            .setPositiveButton(tr("OK"), (x, w) -> { if (at[0] >= 0) setResult(RESULT_OK, new Intent().putExtra(android.media.RingtoneManager.EXTRA_RINGTONE_PICKED_URI, l.get(at[0]))); finish(); })
            .setNegativeButton(tr("Cancel"), (x, w) -> finish()).setOnCancelListener(x -> finish()));
    }
    /** May the app go on in the background? A phone answers with a yes at once if that was said before. */
    private void stay() {
        if (Setelan.stays(Pm.get().app.packageName)) { setResult(RESULT_OK); finish(); return; }
        Browse.show(box().setMessage(tr("Let {0} always run in the background?", label())).setPositiveButton(tr("Allow"), (x, w) -> { Setelan.stays(true); setResult(RESULT_OK); finish(); }).setNegativeButton(tr("Don't allow"), (x, w) -> finish()).setOnCancelListener(x -> finish()));
    }
    /** What the app may, to change it: the page of the app in the settings */
    private void own() {
        ArrayList<Group> l = new ArrayList<>();
        for (Group g : GROUPS) if (g.wanted()) l.add(g);
        String[] n = new String[l.size() + 1]; boolean[] on = new boolean[n.length];
        n[l.size()] = tr("Always run in the background"); on[l.size()] = Setelan.stays(Pm.get().app.packageName);
        for (int i = 0; i < l.size(); i++) { n[i] = l.get(i).label(); on[i] = l.get(i).allowed(); }
        Browse.show(box().setTitle(label()).setMultiChoiceItems(n, on, (x, i, c) -> { if (i == l.size()) Setelan.stays(c); else if (c) l.get(i).allow(); else l.get(i).take(); }).setPositiveButton(tr("Done"), (x, w) -> finish()).setOnCancelListener(x -> finish()));
    }
}
