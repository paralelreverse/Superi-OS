package tinydroid;

import android.app.*;
import android.content.*;
import android.net.Uri;
import android.os.Bundle;
import java.util.*;

import static tinydroid.Sys.tr;

/** Asks the user whether an app may change, throw away or delete media files that it has not made, the way MediaStore.create...Request wants it. A favourite needs no question. */
public final class Allow extends Activity {
    private static final String VALUES = "values";
    static PendingIntent request(Context c, String what, ClipData files, ContentValues v) {
        Intent i = new Intent(what).setComponent(new ComponentName("android", "tinydroid.Allow")).putExtra(VALUES, v);
        i.setClipData(files);
        StringBuilder s = new StringBuilder(what).append(v);
        for (int k = 0; k < files.getItemCount(); k++) s.append(files.getItemAt(k).getUri());
        // two questions that differ only in their files are not one
        i.setIdentifier(s.length() < 200 ? s.toString() : UUID.nameUUIDFromBytes(s.toString().getBytes()).toString());
        return PendingIntent.getActivity(c, s.toString().hashCode(), i, PendingIntent.FLAG_UPDATE_CURRENT);
    }
    private String app() { return String.valueOf(Pm.get().app.applicationInfo.loadLabel(getPackageManager())); }
    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        Browse.clear(this);
        setResult(RESULT_CANCELED);
        String a = String.valueOf(getIntent().getAction());
        ClipData l = getIntent().getClipData();
        // what was asked for and nothing else: anybody can start this screen
        ContentValues all = getIntent().getParcelableExtra(VALUES), v = new ContentValues();
        String k = a.equals("create_favorite_request") ? "is_favorite" : a.equals("create_trash_request") ? "is_trashed" : null;
        if (all != null && k != null && all.getAsInteger(k) != null) v.put(k, all.getAsInteger(k));
        ArrayList<Uri> u = new ArrayList<>();
        if (l != null) for (int i = 0; i < l.getItemCount(); i++) { Uri x = l.getItemAt(i).getUri(); if (x != null && Store.MEDIA.equals(x.getAuthority())) u.add(x); }
        if (u.isEmpty()) { finish(); return; }
        // the questions of a phone, word for word
        int n = u.size();
        String app = app();
        boolean back = Integer.valueOf(0).equals(v.getAsInteger("is_trashed"));
        switch (a) {
            case "create_favorite_request": done(() -> change(u, v)); break;
            case "create_write_request": ask(n == 1 ? tr("Allow {0} to modify this item?", app) : tr("Allow {0} to modify {1} {1|item|items}?", app, n), null, () -> Media.grant(u, true)); break;
            case "create_trash_request":
                if (back) ask(n == 1 ? tr("Allow {0} to move this item out of trash?", app) : tr("Allow {0} to move {1} {1|item|items} out of trash?", app, n), null, () -> change(u, v));
                else ask(n == 1 ? tr("Allow {0} to move this item to trash?", app) : tr("Allow {0} to move {1} {1|item|items} to trash?", app, n), tr("Items in the trash are deleted after 30 days."), () -> change(u, v));
                break;
            case "create_delete_request": ask(n == 1 ? tr("Allow {0} to delete this item?", app) : tr("Allow {0} to delete {1} {1|item|items}?", app, n), tr("This can't be undone."), () -> { for (Uri x : u) getContentResolver().delete(x, null, null); }); break;
            default: finish();
        }
    }
    private void change(List<Uri> u, ContentValues v) { if (v.size() > 0) for (Uri x : u) getContentResolver().update(x, v, null, null); }
    private void done(Runnable r) {
        // one of them may be gone since
        try { r.run(); setResult(RESULT_OK); } catch (RuntimeException e) { android.util.Log.w("tinydroid", "media request", e); }
        finish();
    }
    private void ask(String title, String text, Runnable r) {
        Browse.show(new AlertDialog.Builder(this, android.R.style.Theme_Material_Light_Dialog_Alert).setTitle(title).setMessage(text).setNegativeButton(tr("Don't allow"), (x, w) -> finish()).setOnCancelListener(x -> finish()).setPositiveButton(tr("Allow"), (x, w) -> done(r)));
    }
}
