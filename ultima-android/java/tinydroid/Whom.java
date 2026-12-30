package tinydroid;

import android.app.*;
import android.content.*;
import android.database.Cursor;
import android.net.Uri;
import android.os.*;
import java.util.*;

import static tinydroid.Sys.tr;

/** One of the contacts, or one of their numbers or addresses, for an app that asks for it (ACTION_PICK). It may read that one, whether it may see the others or not. */
public final class Whom extends Activity {
    private static final String DIR = "vnd.android.cursor.dir/", ITEM = "vnd.android.cursor.item/";
    /** Which rows an intent is about: contacts, data/phones, data/emails, data/postals; null: something else */
    private static String kind(Intent i, String type) {
        String t = type != null ? type : i.getType();
        Uri u = i.getData();
        if (t == null && u != null && People.AUTH.equals(u.getAuthority())) { String p = String.valueOf(u.getPath()); return p.startsWith("/data/phones") ? "data/phones" : p.startsWith("/data/emails") ? "data/emails" : p.startsWith("/data/postals") ? "data/postals" : p.startsWith("/contacts") ? "contacts" : null; }
        if (t == null || !t.startsWith(DIR) && !t.startsWith(ITEM)) return null;
        switch (t.substring(t.indexOf('/') + 1)) { case "contact": case "person": return "contacts"; case "phone_v2": case "phone": return "data/phones"; case "email_v2": return "data/emails"; case "postal-address_v2": return "data/postals"; }
        return null;
    }
    static boolean takes(Intent i, String type) { String a = i.getAction(); return (Intent.ACTION_PICK.equals(a) || Intent.ACTION_GET_CONTENT.equals(a)) && kind(i, type) != null; }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        Browse.clear(this);
        setResult(RESULT_CANCELED);
        String k = kind(getIntent(), null);
        Uri all = Uri.parse("content://" + People.AUTH + "/" + k);
        ArrayList<String> names = new ArrayList<>(); ArrayList<Uri> rows = new ArrayList<>();
        // it is the user who looks here, not the app
        Sys.caller(1000);
        try (Cursor c = k == null ? null : getContentResolver().query(all, k.equals("contacts") ? new String[] { "_id", "display_name", "lookup" } : new String[] { "_id", "display_name", "data1" }, null, null, "display_name COLLATE LOCALIZED")) {
            while (c != null && c.moveToNext()) {
                boolean one = k.equals("contacts");
                String n = c.getString(1), x = c.getString(2);
                names.add(one ? String.valueOf(n) : n == null || n.equals(x) ? x : n + "\n" + x);
                rows.add(one ? Uri.parse("content://" + People.AUTH + "/contacts/lookup/" + x + "/" + c.getLong(0)) : ContentUris.withAppendedId(Uri.parse("content://" + People.AUTH + "/data"), c.getLong(0)));
            }
        } finally { Sys.caller(0); }
        AlertDialog.Builder d = new AlertDialog.Builder(this, android.R.style.Theme_Material_Light_Dialog_Alert).setNegativeButton(tr("Cancel"), (x, w) -> finish()).setOnCancelListener(x -> finish());
        if (rows.isEmpty()) d.setMessage(tr("There are no contacts on this device yet."));
        else d.setTitle(tr("Choose a contact")).setItems(names.toArray(new String[0]), (x, w) -> {
            Uri u = rows.get(w);
            People.give(u);
            setResult(RESULT_OK, new Intent().setData(u).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)); finish();
        });
        Browse.show(d);
    }
}
