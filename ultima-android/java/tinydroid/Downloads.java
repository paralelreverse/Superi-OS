package tinydroid;

import android.app.AlertDialog;
import android.content.Intent;
import android.os.Bundle;
import java.io.File;

import static tinydroid.Sys.tr;

/** What was downloaded (ACTION_VIEW_DOWNLOADS). Runs inside of the app that asks for it; a file goes to whoever can show it. */
public final class Downloads extends Browse {
    @Override protected String name() { return tr("Downloads"); }
    @Override protected void onCreate(Bundle b) { File d = new File(Store.ROOT, "Download"); d.mkdirs(); if (b == null) { dir = d; sort = NEW; } super.onCreate(b); }
    /** Its first page is its last one */
    @Override protected boolean up() { return !dir.equals(new File(Store.ROOT, "Download")) && super.up(); }
    @Override protected void choose(Item i) { startActivity(Intent.createChooser(new Intent(Intent.ACTION_VIEW).setDataAndType(Store.uri(i.file), i.mime).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION), null)); }
    @Override protected void hold(Item i) { show(new AlertDialog.Builder(this).setTitle(tr("Delete {0}?", i.name)).setMessage(tr("This can't be undone.")).setNegativeButton(tr("Cancel"), null).setPositiveButton(tr("Delete"), (d, w) -> { Store.remove(i.file); fill(); })); }
}
