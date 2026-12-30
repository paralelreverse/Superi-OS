package tinydroid;

import android.app.AlertDialog;
import android.content.*;
import android.net.Uri;
import android.os.*;
import android.provider.DocumentsContract;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.util.*;

import static tinydroid.Sys.tr;

/** Lets the user choose files, a folder or a place for a new file. Runs inside of the app that asks. */
public class Pick extends Browse {
    boolean make, tree, many, media;
    int most = Integer.MAX_VALUE;
    String[] want;
    EditText as;

    @Override protected String name() {
        Intent i = getIntent();
        String a = String.valueOf(i.getAction());
        make = a.equals(Intent.ACTION_CREATE_DOCUMENT); tree = a.equals(Intent.ACTION_OPEN_DOCUMENT_TREE);
        media = a.equals(Intent.ACTION_PICK) || a.endsWith("PICK_IMAGES");
        want = i.getStringArrayExtra(Intent.EXTRA_MIME_TYPES);
        String t = i.getType();
        if (t == null && i.getData() != null) t = String.valueOf(i.getData()).contains("/video/") ? "video/*" : String.valueOf(i.getData()).contains("/audio/") ? "audio/*" : "image/*";
        if ((want == null || want.length == 0) && t != null) want = new String[] { t };
        if (want == null && media) want = new String[] { "image/*", "video/*" };
        most = i.getIntExtra("android.provider.extra.PICK_IMAGES_MAX", Integer.MAX_VALUE);
        many = !make && !tree && (i.getBooleanExtra(Intent.EXTRA_ALLOW_MULTIPLE, false) || most < Integer.MAX_VALUE && most > 1);
        String w = want != null && want.length > 0 ? want[0] : "";
        return make ? tr("Save to") : tree ? tr("Choose a folder") : w.startsWith("image/") ? tr("Choose a picture") : w.startsWith("video/") ? tr("Choose a video") : w.startsWith("audio/") ? tr("Choose audio") : tr("Choose a file");
    }
    @Override protected boolean shows(Item i) { return !tree && (make || Store.fits(i.mime, want)); }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        setResult(RESULT_CANCELED);
        if (b == null) dir = first();
        if (make) {
            String n = getIntent().getStringExtra(Intent.EXTRA_TITLE);
            as = new EditText(this);
            as.setSingleLine(); as.setTextSize(16); as.setTextColor(INK); as.setHint(tr("File name")); as.setText(b != null ? b.getString("as") : n == null ? "" : n);
            foot.addView(as, new LinearLayout.LayoutParams(0, -2, 1));
            LinearLayout.LayoutParams p = new LinearLayout.LayoutParams(-2, dp(40)); p.setMarginStart(dp(12));
            foot.addView(button(tr("Save"), BLUE, -1, this::save), p);
        } else if (tree) foot.addView(button(tr("Use this folder"), BLUE, -1, () -> give(dir)), new LinearLayout.LayoutParams(-1, dp(44)));
        bar();
    }
    @Override protected void onSaveInstanceState(Bundle b) { super.onSaveInstanceState(b); if (as != null) b.putString("as", as.getText().toString()); }
    /** Where to begin: where the app wants, or where such files usually are. */
    private File first() {
        Uri u = getIntent().getParcelableExtra(DocumentsContract.EXTRA_INITIAL_URI);
        if (u != null) try { File f = Store.file(DocumentsContract.isTreeUri(u) && !u.toString().contains("/document/") ? DocumentsContract.getTreeDocumentId(u) : DocumentsContract.getDocumentId(u)); if (f.isFile()) f = f.getParentFile(); if (f.isDirectory()) return f; } catch (FileNotFoundException | IllegalArgumentException e) { }
        if (tree) return Store.ROOT;
        String w = want != null && want.length > 0 ? String.valueOf(want[0]) : "";
        String[] l = make ? new String[] { "Download" } : w.startsWith("image/") ? new String[] { "Pictures", "DCIM", "Download" } : w.startsWith("video/") ? new String[] { "Movies", "DCIM", "Download" } : w.startsWith("audio/") ? new String[] { "Music", "Download" } : new String[] { "Download", "Documents" };
        for (String n : l) { File f = new File(Store.ROOT, n); String[] c = f.list(); if (c != null && (make || c.length > 0)) return f; }
        return Store.ROOT;
    }
    private void bar() {
        if (many) {
            foot.removeAllViews();
            foot.addView(button(tr("Cancel"), 0, BLUE, () -> { marked.clear(); bar(); refresh(); }), new LinearLayout.LayoutParams(-2, dp(40)));
            foot.addView(new View(this), new LinearLayout.LayoutParams(0, 1, 1));
            foot.addView(button(tr("Choose {0}", marked.size()), BLUE, -1, () -> give(marked.toArray(new File[0]))), new LinearLayout.LayoutParams(-2, dp(40)));
        }
        foot.setVisibility(make || tree || !marked.isEmpty() ? View.VISIBLE : View.GONE);
    }
    private void mark(Item i) {
        if (!marked.remove(i.file)) { if (marked.size() >= most) { Store.toast(tr("No more than {0}", most)); return; } marked.add(i.file); }
        bar(); refresh();
    }
    @Override protected void choose(Item i) {
        if (i.dir) { go(i.file); return; }
        if (make) { as.setText(i.name); as.setSelection(i.name.length()); return; }
        if (!marked.isEmpty()) mark(i); else give(i.file);
    }
    @Override protected void hold(Item i) { if (many && !i.dir) mark(i); }
    @Override protected void more(View v) {
        PopupMenu m = new PopupMenu(this, v);
        String[] n = { tr("Sort by name"), tr("Newest first"), tr("Largest first") };
        for (int k = 0; k < 3; k++) { int q = k; m.getMenu().add((sort == k ? "✓ " : "") + n[k]).setOnMenuItemClickListener(x -> { sort = q; fill(); return true; }); }
        if (make || tree) m.getMenu().add(tr("New folder")).setOnMenuItemClickListener(x -> { folder(); return true; });
        if (many) m.getMenu().add(tr("Select all")).setOnMenuItemClickListener(x -> { for (Item i : items) if (!i.dir && marked.size() < most) marked.add(i.file); bar(); refresh(); return true; });
        m.show();
    }
    private void folder() {
        EditText e = new EditText(this);
        e.setSingleLine(); e.setHint(tr("Folder name"));
        show(new AlertDialog.Builder(this).setTitle(tr("New folder")).setView(e).setNegativeButton(tr("Cancel"), null).setPositiveButton(tr("Create"), (d, w) -> { File f = new File(dir, Store.clean(e.getText().toString())); if (f.mkdir()) go(f); else Store.toast(tr("The folder can't be created")); }));
    }
    private void save() {
        String n = as.getText().toString().trim();
        if (n.isEmpty()) { Store.toast(tr("Enter a name first")); return; }
        File f = new File(dir, Store.clean(n));
        String t = want != null && want.length > 0 && !want[0].contains("*") ? want[0] : null;
        if (!f.exists()) { create(Store.fresh(dir, t, n)); return; }
        show(new AlertDialog.Builder(this).setTitle(tr("Replace the file?")).setMessage(tr("{0} is already in this folder.", f.getName())).setNegativeButton(tr("Keep both"), (d, w) -> create(Store.fresh(dir, t, n))).setPositiveButton(tr("Replace"), (d, w) -> create(f)));
    }
    private void create(File f) { try { new FileOutputStream(f).close(); give(f); } catch (IOException e) { Store.toast(tr("Can't write to this folder")); } }

    private Uri uri(File f) {
        // whoever picks from the media store wants a row of it
        return tree ? DocumentsContract.buildTreeDocumentUri(Store.DOCS, Store.id(f)) : media ? Media.uri(f) : Store.uri(f);
    }
    private void give(File... f) {
        if (f.length == 0) return;
        Intent r = new Intent().addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION | Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION | (tree ? Intent.FLAG_GRANT_PREFIX_URI_PERMISSION : 0));
        if (f.length == 1) r.setData(uri(f[0]));
        if (many) {
            ClipData c = null;
            for (File x : f) { ClipData.Item i = new ClipData.Item(uri(x)); if (c == null) c = new ClipData("", want == null ? new String[] { "*/*" } : want, i); else c.addItem(i); }
            r.setClipData(c);
        }
        setResult(RESULT_OK, r);
        finish();
    }
}
