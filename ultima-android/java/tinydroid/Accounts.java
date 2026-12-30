// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.accounts.*;
import android.app.IServiceConnection;
import android.content.*;
import android.content.pm.*;
import android.content.res.*;
import android.os.*;
import android.util.Log;
import com.android.internal.R;
import java.util.*;
import java.util.concurrent.*;
import org.json.*;

/**
 * The account manager. Apps keep here who has signed in with them: a name, and passwords, tokens and whatever else belongs to it. All of
 * that lies in a file that no app can open (`vault`), and a process has in its memory only what its app may see: its own accounts and
 * those of apps with the same signature, of others at most the names.
 */
public abstract class Accounts extends IAccountManager.Stub {
    private static Accounts me;
    static Accounts get() { if (me == null) { Accounts a = Sys.implement(Accounts.class); if (me == null) me = a; } return me; }

    static final class One {
        String name, pass, before; long when;
        final TreeMap<String, String> data = new TreeMap<>(), tokens = new TreeMap<>();
        /** What the owner says about who sees it: numbers of AccountManager by the names of apps */
        final TreeMap<String, Integer> shown = new TreeMap<>();
    }
    /** All accounts of one type; `mine`: with everything that belongs to them */
    static final class Kind { String type, pkg, cert; boolean mine; final ArrayList<One> l = new ArrayList<>(); }
    private static final String SAME = "android:accounts:key_legacy_visible", OTHERS = "android:accounts:key_legacy_not_visible";
    private static boolean sees(int v) { return v == AccountManager.VISIBILITY_VISIBLE || v == AccountManager.VISIBILITY_USER_MANAGED_VISIBLE; }
    private static int shown(Kind k, One o, String pkg, boolean same) {
        if (pkg.equals(k.pkg)) return AccountManager.VISIBILITY_VISIBLE;
        Integer v = o.shown.get(pkg);
        if (v == null) v = o.shown.get(same ? SAME : OTHERS);
        return v != null ? v : same ? AccountManager.VISIBILITY_USER_MANAGED_VISIBLE : AccountManager.VISIBILITY_USER_MANAGED_NOT_VISIBLE;
    }

    // ---- the file ----
    /** What is in it, or something new for it: "" and it is gone. Null: there is nothing, it does not work, or somebody of the app's is on the stack */
    private static native byte[] vault(byte[] put);
    /** On a thread of its own, so that nobody of the app's is on the stack. Null if that did not work */
    private static <T> T alone(Callable<T> c) {
        FutureTask<T> t = new FutureTask<>(c);
        new Thread(t, "akun").start();
        // whoever is interrupted waits all the same: what he asked for goes on, and he would take "nothing" for the answer
        boolean hit = false;
        try { while (true) try { return t.get(); } catch (InterruptedException e) { hit = true; } catch (ExecutionException e) { Log.w("tinydroid", "accounts: " + e.getCause().getClass().getSimpleName()); return null; } } finally { if (hit) Thread.currentThread().interrupt(); }
    }
    private static String me() { return Pm.get().app.packageName; }
    /** Who has signed this app: the SHA-1 of the certificate, which is written down with the accounts */
    private static String cert() {
        Signature[] c = Pm.get().app.mSigningDetails.signatures;
        if (c == null || c.length == 0) return "";
        try { StringBuilder s = new StringBuilder(); for (byte b : java.security.MessageDigest.getInstance("SHA-1").digest(c[0].toByteArray())) s.append(String.format("%02x", b)); return s.toString(); } catch (java.security.GeneralSecurityException e) { throw new RuntimeException(e); }
    }
    private static JSONObject load() throws Exception { byte[] b = vault(null); return b == null || b.length == 0 ? new JSONObject() : new JSONObject(new String(b, "UTF-8")); }
    private static void save(JSONObject o) throws Exception { if (vault(o.length() == 0 ? new byte[0] : o.toString().getBytes("UTF-8")) == null) throw new java.io.IOException("accounts are not kept"); }
    private static JSONObject json(Map<String, ?> m) throws JSONException { JSONObject o = new JSONObject(); for (Map.Entry<String, ?> e : m.entrySet()) o.put(e.getKey(), e.getValue()); return o; }
    private static JSONObject json(Kind k) throws JSONException {
        JSONArray a = new JSONArray();
        for (One x : k.l) a.put(new JSONObject().put("n", x.name).putOpt("p", x.pass).putOpt("b", x.before).put("w", x.when).put("d", json(x.data)).put("t", json(x.tokens)).put("s", json(x.shown)));
        return new JSONObject().put("pkg", k.pkg).put("cert", k.cert).put("a", a);
    }
    private static void words(JSONObject o, Map<String, String> m) throws JSONException { for (String k : o.keySet()) m.put(k, o.getString(k)); }
    /** What this app may see of it */
    private static Kind kind(String type, JSONObject o, String pkg, String cert) throws JSONException {
        Kind k = new Kind();
        k.type = type; k.pkg = o.getString("pkg"); k.cert = o.getString("cert");
        k.mine = k.pkg.equals(pkg) || k.cert.equals(cert);
        JSONArray a = o.getJSONArray("a");
        for (int i = 0; i < a.length(); i++) {
            JSONObject x = a.getJSONObject(i), s = x.getJSONObject("s");
            One n = new One();
            n.name = x.getString("n");
            for (String p : s.keySet()) n.shown.put(p, s.getInt(p));
            if (k.mine) { n.pass = x.has("p") ? x.getString("p") : null; n.before = x.has("b") ? x.getString("b") : null; n.when = x.getLong("w"); words(x.getJSONObject("d"), n.data); words(x.getJSONObject("t"), n.tokens); }
            else if (!sees(shown(k, n, pkg, false))) continue;
            k.l.add(n);
        }
        return k;
    }
    private TreeMap<String, Kind> all;
    private synchronized TreeMap<String, Kind> all() {
        if (all != null) return all;
        String pkg = me(), cert = cert();
        TreeMap<String, Kind> m = alone(() -> {
            TreeMap<String, Kind> r = new TreeMap<>();
            JSONObject o = load();
            for (String t : o.keySet()) { Kind k = kind(t, o.getJSONObject(t), pkg, cert); if (k.mine || !k.l.isEmpty() && Apps.find(k.pkg) != null) r.put(t, k); }
            return r;
        });
        // it could not be read: the next one who asks tries again
        return m == null ? new TreeMap<>() : (all = m);
    }
    private void keep(Kind k) { alone(() -> { JSONObject o = load(); if (k.l.isEmpty()) o.remove(k.type); else o.put(k.type, json(k)); save(o); return true; }); }
    /** An app is gone, and with it everything that it knew about whom. */
    static void gone(String pkg) { alone(() -> { JSONObject o = load(); boolean any = false; for (String t : new ArrayList<>(o.keySet())) if (o.getJSONObject(t).getString("pkg").equals(pkg)) { o.remove(t); any = true; } if (any) save(o); return true; }); }

    // ---- who looks after them ----
    static final class Auth { ServiceInfo s; AuthenticatorDescription d; }
    private TreeMap<String, Auth> auths;
    /** Types of accounts that the app has a service for */
    private synchronized TreeMap<String, Auth> auths() {
        if (auths != null && !auths.isEmpty()) return auths;
        TreeMap<String, Auth> m = new TreeMap<>();
        PackageManager pm = ((Context) Boot.thread.getSystemContext()).getPackageManager();
        for (ResolveInfo r : Pm.get().services(new Intent(AccountManager.ACTION_AUTHENTICATOR_INTENT), null, PackageManager.GET_META_DATA)) {
            ServiceInfo s = r.serviceInfo;
            try (XmlResourceParser p = s.loadXmlMetaData(pm, AccountManager.AUTHENTICATOR_META_DATA_NAME)) {
                if (p == null) continue;
                int t;
                while ((t = p.next()) != XmlResourceParser.START_TAG && t != XmlResourceParser.END_DOCUMENT) { }
                if (!AccountManager.AUTHENTICATOR_ATTRIBUTES_NAME.equals(p.getName())) continue;
                TypedArray a = pm.getResourcesForApplication(s.applicationInfo).obtainAttributes(android.util.Xml.asAttributeSet(p), R.styleable.AccountAuthenticator);
                String type = a.getString(R.styleable.AccountAuthenticator_accountType);
                if (type == null || type.isEmpty()) continue;
                Auth x = new Auth();
                x.s = s;
                x.d = new AuthenticatorDescription(type, s.packageName, a.getResourceId(R.styleable.AccountAuthenticator_label, 0), a.getResourceId(R.styleable.AccountAuthenticator_icon, 0), a.getResourceId(R.styleable.AccountAuthenticator_smallIcon, 0),
                    a.getResourceId(R.styleable.AccountAuthenticator_accountPreferences, 0), a.getBoolean(R.styleable.AccountAuthenticator_customTokens, false));
                a.recycle();
                m.put(type, x);
            } catch (Exception e) { Log.w("tinydroid", "accounts of " + s.name + ": " + e); }
        }
        return auths = m;
    }
    /** Everything about this kind of account is this app's business: it has the service for it, or the same signature as whoever has. */
    private boolean mine(String type) { if (auths().containsKey(type)) return true; Kind k = all().get(type); return k != null && k.mine; }
    private void owner(Account a, String what) { if (a == null) throw new IllegalArgumentException("account is null"); if (!mine(a.type)) throw new SecurityException("uid " + Pm.UID + " cannot " + what + " accounts of type: " + a.type); }
    private One find(Account a) { Kind k = a == null ? null : all().get(a.type); if (k != null) for (One o : k.l) if (o.name.equals(a.name)) return o; return null; }
    /** One of those that this app has everything about, or null */
    private synchronized One own(Account a) { owner(a, "get secrets for"); return find(a); }
    private interface Change { boolean on(One o); }
    private synchronized boolean change(Account a, String what, Change c) { owner(a, what); One o = find(a); if (o == null || !c.on(o)) return false; keep(all().get(a.type)); return true; }

    /** Tells whoever listens that there are others than before. */
    private void news(Account gone) {
        Am am = Am.get();
        if (gone != null) am.broadcastIntentWithFeature(null, null, new Intent(AccountManager.ACTION_ACCOUNT_REMOVED).putExtra(AccountManager.KEY_ACCOUNT_NAME, gone.name).putExtra(AccountManager.KEY_ACCOUNT_TYPE, gone.type), null, null, 0, null, null, null, 0, null, false, false, 0);
        for (String s : new String[] { AccountManager.ACTION_VISIBLE_ACCOUNTS_CHANGED, AccountManager.LOGIN_ACCOUNTS_CHANGED_ACTION }) am.broadcastIntentWithFeature(null, null, new Intent(s), null, null, 0, null, null, null, 0, null, false, false, 0);
    }

    // ---- what there is ----
    private synchronized Account[] seen(String type) {
        ArrayList<Account> l = new ArrayList<>();
        String pkg = me();
        for (Kind k : all().values()) if (type == null || type.equals(k.type)) for (One o : k.l) if (sees(shown(k, o, pkg, k.mine))) l.add(new Account(o.name, k.type));
        return l.toArray(new Account[0]);
    }
    public Account[] getAccountsAsUser(String type, int user, String pkg) { return seen(type); }
    public Account[] getAccountsForPackage(String pkg, int uid, String by) { return seen(null); }
    public Account[] getAccountsByTypeForPackage(String type, String pkg, String by) { return seen(type); }
    public boolean someUserHasAccount(Account a) { return Arrays.asList(seen(a.type)).contains(a); }
    public boolean hasAccountAccess(Account a, String pkg, UserHandle u) { return sees(getAccountVisibility(a, pkg)); }
    public AuthenticatorDescription[] getAuthenticatorTypes(int user) {
        ArrayList<AuthenticatorDescription> l = new ArrayList<>();
        for (Auth a : auths().values()) l.add(a.d);
        return l.toArray(new AuthenticatorDescription[0]);
    }

    // ---- what an app does with its own ----
    public boolean addAccountExplicitly(Account a, String pass, Bundle more) { return addAccountExplicitlyWithVisibility(a, pass, more, null); }
    public boolean addAccountExplicitlyWithVisibility(Account a, String pass, Bundle more, Map who) {
        owner(a, "explicitly add");
        if (a.name.length() > 200 || a.type.length() > 200) return false;
        synchronized (this) {
            if (find(a) != null) return false;
            Kind k = all().get(a.type);
            if (k == null) { k = new Kind(); k.type = a.type; k.pkg = me(); k.cert = cert(); k.mine = true; all().put(a.type, k); }
            One o = new One();
            o.name = a.name; o.pass = pass; o.when = System.currentTimeMillis();
            if (more != null) for (String s : more.keySet()) { String v = more.getString(s); if (v != null) o.data.put(s, v); }
            if (who != null) for (Object e : who.entrySet()) o.shown.put((String) ((Map.Entry) e).getKey(), (Integer) ((Map.Entry) e).getValue());
            k.l.add(o);
            keep(k);
        }
        news(null);
        Sync.changed(a, null);
        return true;
    }
    public boolean removeAccountExplicitly(Account a) {
        owner(a, "explicitly remove");
        synchronized (this) { One o = find(a); if (o == null) return false; Kind k = all().get(a.type); k.l.remove(o); keep(k); }
        Sync.changed(null, a);
        news(a);
        return true;
    }
    public String getPassword(Account a) { One o = own(a); return o == null ? null : o.pass; }
    public void setPassword(Account a, String s) { if (change(a, "set secrets for", o -> { o.pass = s; o.tokens.clear(); return true; })) news(null); }
    public void clearPassword(Account a) { setPassword(a, null); }
    public String getUserData(Account a, String key) { One o = own(a); return o == null || key == null ? null : o.data.get(key); }
    public void setUserData(Account a, String key, String v) { if (key == null) throw new IllegalArgumentException("key is null"); change(a, "set user data for", o -> v == null ? o.data.remove(key) != null : !v.equals(o.data.put(key, v))); }
    public String peekAuthToken(Account a, String kind) { One o = own(a); return o == null || kind == null ? null : o.tokens.get(kind); }
    public void setAuthToken(Account a, String kind, String t) { if (kind == null) throw new IllegalArgumentException("authTokenType is null"); change(a, "set auth tokens associated with", o -> t == null ? o.tokens.remove(kind) != null : !t.equals(o.tokens.put(kind, t))); }
    public synchronized void invalidateAuthToken(String type, String t) {
        Kind k = all().get(type);
        if (k == null || !k.mine || t == null) return;
        boolean any = false;
        for (One o : k.l) any |= o.tokens.values().removeIf(t::equals);
        if (any) keep(k);
    }
    public boolean accountAuthenticated(Account a) { return change(a, "notify authentication for", o -> { o.when = System.currentTimeMillis(); return true; }); }
    public String getPreviousName(Account a) { One o; synchronized (this) { o = find(a); } return o == null ? null : o.before; }
    public void renameAccount(IAccountManagerResponse r, Account a, String name) throws RemoteException {
        owner(a, "rename");
        if (name == null || name.isEmpty()) throw new IllegalArgumentException("new name is null");
        synchronized (this) { if (find(new Account(name, a.type)) != null) { r.onError(AccountManager.ERROR_CODE_BAD_ARGUMENTS, "there is one with that name"); return; } }
        boolean ok = change(a, "rename", o -> { o.before = o.name; o.name = name; return true; });
        if (ok) { Sync.changed(new Account(name, a.type), a); news(a); }
        Bundle b = new Bundle();
        b.putString(AccountManager.KEY_ACCOUNT_NAME, ok ? name : a.name); b.putString(AccountManager.KEY_ACCOUNT_TYPE, a.type);
        r.onResult(b);
    }

    // ---- who sees which ----
    public synchronized int getAccountVisibility(Account a, String pkg) { One o = find(a); Kind k = all().get(a.type); return o == null ? AccountManager.VISIBILITY_NOT_VISIBLE : shown(k, o, pkg, pkg.equals(me()) && k.mine); }
    public boolean setAccountVisibility(Account a, String pkg, int v) { Integer[] old = { null }; boolean ok = change(a, "set visibility for", o -> { old[0] = o.shown.put(pkg, v); return true; }); if (ok && (old[0] == null || old[0] != v)) news(null); return ok; }
    public synchronized Map getPackagesAndVisibilityForAccount(Account a) { One o = own(a); return o == null ? new HashMap<String, Integer>() : new HashMap<>(o.shown); }
    public Map getAccountsAndVisibilityForPackage(String pkg, String type) { HashMap<Account, Integer> m = new HashMap<>(); for (Account a : seen(type)) m.put(a, getAccountVisibility(a, pkg)); return m; }

    // ---- questions for the app's service ----
    private static Bundle yes(boolean b) { Bundle r = new Bundle(); r.putBoolean(AccountManager.KEY_BOOLEAN_RESULT, b); return r; }
    private static Bundle list(Account... a) { Bundle b = new Bundle(); b.putParcelableArray(AccountManager.KEY_ACCOUNTS, a); return b; }
    private interface Ask { void to(IAccountAuthenticator a, IAccountAuthenticatorResponse r) throws RemoteException; }
    /** What to do with an answer before the app hears it; null: it has been told already */
    private interface Seen { Bundle on(Bundle b) throws RemoteException; }
    /** One question. If the answer is a page that has to be shown, whoever is on that page answers once more. */
    private final class Talk extends IServiceConnection.Stub {
        final IAccountManagerResponse to; final boolean page; final Ask ask; final Seen seen; boolean asked, over;
        final IAccountAuthenticatorResponse.Stub back = new IAccountAuthenticatorResponse.Stub() {
            public void onRequestContinued() { }
            public void onError(int code, String why) { bad(code, why); }
            public void onResult(Bundle b) {
                if (over) return;
                Bundle.setDefusable(b, true);
                try {
                    Bundle r = b == null || seen == null ? b : seen.on(b);
                    if (b != null && r == null) { end(); return; }
                    if (r == null) { bad(AccountManager.ERROR_CODE_INVALID_RESPONSE, "null bundle returned"); return; }
                    boolean shows = r.getParcelable(AccountManager.KEY_INTENT) != null;
                    if (!shows && r.getInt(AccountManager.KEY_ERROR_CODE, -1) > 0) { bad(r.getInt(AccountManager.KEY_ERROR_CODE), r.getString(AccountManager.KEY_ERROR_MESSAGE)); return; }
                    if (!page || !shows) end();
                    if (to != null) to.onResult(r);
                } catch (RemoteException e) { end(); }
            }
        };
        Talk(IAccountManagerResponse to, String type, boolean page, Ask ask, Seen seen) {
            this.to = to; this.page = page; this.ask = ask; this.seen = seen;
            Auth a = auths().get(type);
            if (a == null || Am.get().bindIsolatedService(Am.get().app, null, new Intent(AccountManager.ACTION_AUTHENTICATOR_INTENT).setComponent(new ComponentName(a.s.packageName, a.s.name)), null, this, Context.BIND_AUTO_CREATE, null, me(), 0) == 0)
                bad(AccountManager.ERROR_CODE_REMOTE_EXCEPTION, "bind failure");
        }
        void end() { if (over) return; over = true; Am.get().unbindService(this); }
        void bad(int code, String why) { if (over) return; end(); try { if (to != null) to.onError(code, why); } catch (RemoteException e) { } }
        public void connected(ComponentName n, IBinder b, boolean dead) {
            if (dead || b == null) { bad(AccountManager.ERROR_CODE_REMOTE_EXCEPTION, "disconnected"); return; }
            if (asked) return;
            asked = true;
            // the service answers only the system
            new Thread(() -> { Sys.caller(1000); try { ask.to(IAccountAuthenticator.Stub.asInterface(b), back); } catch (RemoteException e) { bad(AccountManager.ERROR_CODE_REMOTE_EXCEPTION, "remote exception"); } finally { Sys.caller(0); } }, "Binder:akun").start();
        }
    }
    private static Bundle caller(Bundle o) { Bundle b = o == null ? new Bundle() : o; b.putInt(AccountManager.KEY_CALLER_UID, Pm.UID); b.putInt(AccountManager.KEY_CALLER_PID, android.os.Process.myPid()); return b; }

    public void getAuthToken(IAccountManagerResponse r, Account a, String kind, boolean tell, boolean page, Bundle o) throws RemoteException {
        if (a == null || kind == null) { r.onError(AccountManager.ERROR_CODE_BAD_ARGUMENTS, a == null ? "account is null" : "authTokenType is null"); return; }
        Auth x = auths().get(a.type);
        boolean custom = x != null && x.d.customTokens;
        One had = null;
        synchronized (this) { if (mine(a.type)) had = find(a); }
        String t = had == null || custom ? null : had.tokens.get(kind);
        if (t != null) { Bundle b = new Bundle(); b.putString(AccountManager.KEY_AUTHTOKEN, t); b.putString(AccountManager.KEY_ACCOUNT_NAME, a.name); b.putString(AccountManager.KEY_ACCOUNT_TYPE, a.type); r.onResult(b); return; }
        new Talk(r, a.type, page, (s, k) -> s.getAuthToken(k, a, kind, caller(o)), b -> {
            String n = b.getString(AccountManager.KEY_AUTHTOKEN);
            if (n == null) return b;
            String name = b.getString(AccountManager.KEY_ACCOUNT_NAME), type = b.getString(AccountManager.KEY_ACCOUNT_TYPE);
            if (name == null || name.isEmpty() || type == null || type.isEmpty()) { r.onError(AccountManager.ERROR_CODE_INVALID_RESPONSE, "the type and name should not be empty"); return null; }
            if (!custom) setAuthToken(new Account(name, type), kind, n);
            return b;
        });
    }
    public void getAuthTokenLabel(IAccountManagerResponse r, String type, String kind) { new Talk(r, type, false, (s, k) -> s.getAuthTokenLabel(k, kind), null); }
    public void addAccount(IAccountManagerResponse r, String type, String kind, String[] want, boolean page, Bundle o) throws RemoteException {
        if (type == null) throw new IllegalArgumentException("accountType is null");
        new Talk(r, type, page, (s, k) -> s.addAccount(k, type, kind, want, caller(o)), null);
    }
    public void addAccountAsUser(IAccountManagerResponse r, String type, String kind, String[] want, boolean page, Bundle o, int user) throws RemoteException { addAccount(r, type, kind, want, page, o); }
    public void updateCredentials(IAccountManagerResponse r, Account a, String kind, boolean page, Bundle o) { new Talk(r, a.type, page, (s, k) -> s.updateCredentials(k, a, kind, o), null); }
    public void confirmCredentialsAsUser(IAccountManagerResponse r, Account a, Bundle o, boolean page, int user) { new Talk(r, a.type, page, (s, k) -> s.confirmCredentials(k, a, o), null); }
    public void editProperties(IAccountManagerResponse r, String type, boolean page) { new Talk(r, type, page, (s, k) -> s.editProperties(k, type), null); }
    public void isCredentialsUpdateSuggested(IAccountManagerResponse r, Account a, String token) { new Talk(r, a.type, false, (s, k) -> s.isCredentialsUpdateSuggested(k, a, token), null); }
    public void hasFeatures(IAccountManagerResponse r, Account a, String[] f, String pkg) throws RemoteException {
        new Talk(r, a.type, false, (s, k) -> s.hasFeatures(k, a, f), b -> { if (b.containsKey(AccountManager.KEY_BOOLEAN_RESULT)) return yes(b.getBoolean(AccountManager.KEY_BOOLEAN_RESULT)); r.onError(AccountManager.ERROR_CODE_INVALID_RESPONSE, "null bundle"); return null; });
    }
    public void removeAccountAsUser(IAccountManagerResponse r, Account a, boolean page, int user) {
        owner(a, "remove");
        new Talk(r, a.type, page, (s, k) -> s.getAccountRemovalAllowed(k, a), b -> {
            if (!b.containsKey(AccountManager.KEY_BOOLEAN_RESULT) || b.containsKey(AccountManager.KEY_INTENT)) return b;
            boolean ok = b.getBoolean(AccountManager.KEY_BOOLEAN_RESULT);
            if (ok) removeAccountExplicitly(a);
            return yes(ok);
        });
    }
    /** Which of these have all that is asked for? One after the other */
    private void which(IAccountManagerResponse r, String type, String[] f, Account[] a, int i, ArrayList<Account> yes, Seen then) throws RemoteException {
        if (i == a.length) { Bundle b = then.on(list(yes.toArray(new Account[0]))); if (b != null) r.onResult(b); return; }
        new Talk(r, type, false, (s, k) -> s.hasFeatures(k, a[i], f), b -> { if (b.getBoolean(AccountManager.KEY_BOOLEAN_RESULT)) yes.add(a[i]); which(r, type, f, a, i + 1, yes, then); return null; });
    }
    private void accounts(IAccountManagerResponse r, String type, String[] f, Seen then) throws RemoteException {
        Account[] a = seen(type);
        which(r, type, f, f == null || f.length == 0 ? new Account[0] : a, 0, new ArrayList<>(f == null || f.length == 0 ? Arrays.asList(a) : Collections.emptyList()), then);
    }
    public void getAccountsByFeatures(IAccountManagerResponse r, String type, String[] f, String pkg) throws RemoteException { if (type == null) throw new IllegalArgumentException("accountType is null"); accounts(r, type, f, b -> b); }
    public void getAccountByTypeAndFeatures(IAccountManagerResponse r, String type, String[] f, String pkg) throws RemoteException {
        if (type == null) throw new IllegalArgumentException("accountType is null");
        accounts(r, type, f, b -> {
            Parcelable[] a = b.getParcelableArray(AccountManager.KEY_ACCOUNTS);
            // several: somebody has to say which one
            if (a.length > 1) { Atm.get().start(new Intent().setClassName("android", "tinydroid.Ask").putExtra(AccountManager.KEY_ACCOUNTS, a).putExtra(AccountManager.KEY_ACCOUNT_MANAGER_RESPONSE, new AccountManagerResponse(r)), null, null, -1); return null; }
            Bundle o = new Bundle();
            if (a.length > 0) { o.putString(AccountManager.KEY_ACCOUNT_NAME, ((Account) a[0]).name); o.putString(AccountManager.KEY_ACCOUNT_TYPE, type); }
            return o;
        });
    }
    // accounts on their way from one device to another
    public void startAddAccountSession(IAccountManagerResponse r, String type, String kind, String[] want, boolean page, Bundle o) throws RemoteException { r.onError(AccountManager.ERROR_CODE_UNSUPPORTED_OPERATION, "unsupported"); }
    public void startUpdateCredentialsSession(IAccountManagerResponse r, Account a, String kind, boolean page, Bundle o) throws RemoteException { r.onError(AccountManager.ERROR_CODE_UNSUPPORTED_OPERATION, "unsupported"); }
    public void finishSessionAsUser(IAccountManagerResponse r, Bundle s, boolean page, Bundle o, int user) throws RemoteException { r.onError(AccountManager.ERROR_CODE_UNSUPPORTED_OPERATION, "unsupported"); }
    public void copyAccountToUser(IAccountManagerResponse r, Account a, int from, int to) throws RemoteException { r.onResult(yes(false)); }
}
