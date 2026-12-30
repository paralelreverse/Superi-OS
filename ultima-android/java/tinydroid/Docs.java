// Parts follow Android (Apache-2.0), see NOTICE
package tinydroid;

import android.content.res.AssetFileDescriptor;
import android.database.*;
import android.graphics.Point;
import android.net.Uri;
import android.os.*;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.*;
import android.provider.DocumentsProvider;
import android.system.StructStat;
import java.io.*;
import java.util.*;

import static tinydroid.Sys.tr;

/** The shared storage as documents, the way com.android.externalstorage shows it. */
public final class Docs extends DocumentsProvider {
    private static final String[] ROOTS = { Root.COLUMN_ROOT_ID, Root.COLUMN_FLAGS, Root.COLUMN_ICON, Root.COLUMN_TITLE, Root.COLUMN_DOCUMENT_ID, Root.COLUMN_AVAILABLE_BYTES, Root.COLUMN_CAPACITY_BYTES };
    private static final String[] DOC = { Document.COLUMN_DOCUMENT_ID, Document.COLUMN_MIME_TYPE, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS, Document.COLUMN_SIZE };
    @Override public boolean onCreate() { return true; }

    @Override public Cursor queryRoots(String[] p) {
        MatrixCursor c = new MatrixCursor(p != null ? p : ROOTS);
        c.newRow().add(Root.COLUMN_ROOT_ID, "primary").add(Root.COLUMN_FLAGS, Root.FLAG_LOCAL_ONLY | Root.FLAG_SUPPORTS_CREATE | Root.FLAG_SUPPORTS_SEARCH | Root.FLAG_SUPPORTS_IS_CHILD).add(Root.COLUMN_ICON, android.R.drawable.ic_menu_save).add(Root.COLUMN_TITLE, tr("Storage")).add(Root.COLUMN_DOCUMENT_ID, "primary:")
            .add(Root.COLUMN_AVAILABLE_BYTES, Store.ROOT.getUsableSpace()).add(Root.COLUMN_CAPACITY_BYTES, Store.ROOT.getTotalSpace());
        return c;
    }
    private static void row(MatrixCursor c, String id, File f, StructStat s) {
        boolean dir = android.system.OsConstants.S_ISDIR(s.st_mode), top = f.equals(Store.ROOT);
        String m = dir ? Document.MIME_TYPE_DIR : Store.mime(f.getName());
        int g = dir ? Document.FLAG_DIR_SUPPORTS_CREATE : Document.FLAG_SUPPORTS_WRITE;
        if (!top) g |= Document.FLAG_SUPPORTS_DELETE | Document.FLAG_SUPPORTS_RENAME | Document.FLAG_SUPPORTS_MOVE | Document.FLAG_SUPPORTS_COPY | Document.FLAG_SUPPORTS_REMOVE;
        if (m.startsWith("image/")) g |= Document.FLAG_SUPPORTS_THUMBNAIL;
        c.newRow().add(Document.COLUMN_DOCUMENT_ID, id).add(Document.COLUMN_MIME_TYPE, m).add(Document.COLUMN_DISPLAY_NAME, top ? tr("Storage") : f.getName()).add(Document.COLUMN_LAST_MODIFIED, s.st_mtim.tv_sec * 1000 + s.st_mtim.tv_nsec / 1000000).add(Document.COLUMN_FLAGS, g).add(Document.COLUMN_SIZE, dir ? null : s.st_size);
    }
    @Override public Cursor queryDocument(String id, String[] p) throws FileNotFoundException {
        File f = Store.file(id);
        StructStat s = Store.stat(f);
        if (s == null) throw new FileNotFoundException("Missing file for " + id);
        MatrixCursor c = new MatrixCursor(p != null ? p : DOC);
        row(c, id, f, s);
        return c;
    }
    @Override public Cursor queryChildDocuments(String id, String[] p, String sort) throws FileNotFoundException {
        File d = Store.file(id);
        String[] l = d.list();
        if (l == null) throw new FileNotFoundException("Not a folder: " + id);
        MatrixCursor c = new MatrixCursor(p != null ? p : DOC, l.length);
        String pre = id.endsWith(":") ? id : id + "/";
        for (String n : l) { if (n.startsWith(".")) continue; File f = new File(d, n); StructStat s = Store.stat(f); if (s != null) row(c, pre + n, f, s); }
        c.setNotificationUri(getContext().getContentResolver(), DocumentsContract.buildChildDocumentsUri(Store.DOCS, id));
        return c;
    }
    private void find(File d, String pre, String q, MatrixCursor c, int[] left) {
        String[] l = d.list();
        if (l != null) for (String n : l) {
            if (n.startsWith(".") || left[0] <= 0 || left[1]-- <= 0) continue;
            File f = new File(d, n);
            StructStat s = Store.stat(f);
            if (s == null) continue;
            if (n.toLowerCase(Locale.ROOT).contains(q)) { row(c, pre + n, f, s); left[0]--; }
            if (android.system.OsConstants.S_ISDIR(s.st_mode)) find(f, pre + n + "/", q, c, left);
        }
    }
    @Override public Cursor querySearchDocuments(String root, String q, String[] p) { MatrixCursor c = new MatrixCursor(p != null ? p : DOC); find(Store.ROOT, "primary:", q.toLowerCase(Locale.ROOT), c, new int[] { 64, 20000 }); return c; }

    private void changed(File f) { String d = Store.id(f.getParentFile()); if (d != null) getContext().getContentResolver().notifyChange(DocumentsContract.buildChildDocumentsUri(Store.DOCS, d), null, false); }
    @Override public String getDocumentType(String id) throws FileNotFoundException {
        File f = Store.file(id);
        if (f.isDirectory()) return Document.MIME_TYPE_DIR;
        if (!f.exists()) throw new FileNotFoundException("Missing file for " + id);
        return Store.mime(f.getName());
    }
    @Override public boolean isChildDocument(String parent, String id) { return id.startsWith(parent.endsWith(":") ? parent : parent + "/"); }
    @Override public Path findDocumentPath(String parent, String id) throws FileNotFoundException {
        LinkedList<String> l = new LinkedList<>();
        for (File f = Store.file(id); f != null; f = f.getParentFile()) { String i = Store.id(f); if (i == null) break; l.addFirst(i); if (i.equals(parent) || i.equals("primary:")) break; }
        return new Path(parent == null ? "primary" : null, l);
    }
    @Override public String createDocument(String parent, String mime, String name) throws FileNotFoundException {
        File d = Store.file(parent);
        if (!d.isDirectory()) throw new FileNotFoundException("Not a folder: " + parent);
        boolean dir = Document.MIME_TYPE_DIR.equals(mime);
        File f = Store.fresh(d, dir ? null : mime, name);
        try { if (!(dir ? f.mkdir() : f.createNewFile())) throw new IOException("exists"); } catch (IOException e) { throw new FileNotFoundException("Cannot create " + f + ": " + e.getMessage()); }
        changed(f);
        return Store.id(f);
    }
    @Override public String renameDocument(String id, String name) throws FileNotFoundException {
        File a = Store.file(id), b = new File(a.getParentFile(), Store.clean(name));
        if (a.equals(b)) return null;
        if (b.exists()) b = Store.fresh(a.getParentFile(), null, name);
        if (!a.renameTo(b)) throw new FileNotFoundException("Cannot rename " + id);
        changed(b);
        return Store.id(b);
    }
    @Override public void deleteDocument(String id) throws FileNotFoundException { File f = Store.file(id); if (f.equals(Store.ROOT) || !Store.remove(f)) throw new FileNotFoundException("Cannot delete " + id); changed(f); }
    @Override public void removeDocument(String id, String parent) throws FileNotFoundException { deleteDocument(id); }
    /** Where this one goes in that folder */
    private static File place(File a, File dir) throws FileNotFoundException {
        try { return a.isDirectory() ? Store.fresh(dir, null, a.getName()) : Store.reserve(dir, null, a.getName()); } catch (IOException e) { throw new FileNotFoundException("Cannot create a file in " + dir + ": " + e.getMessage()); }
    }
    @Override public String copyDocument(String id, String to) throws FileNotFoundException {
        File a = Store.file(id), b = place(a, Store.file(to));
        try { Store.copy(a, b); } catch (IOException e) { b.delete(); throw new FileNotFoundException("Cannot copy " + id + ": " + e.getMessage()); }
        changed(b);
        return Store.id(b);
    }
    @Override public String moveDocument(String id, String from, String to) throws FileNotFoundException {
        File a = Store.file(id), b = place(a, Store.file(to));
        if (!Store.move(a, b)) { if (b.isFile()) b.delete(); throw new FileNotFoundException("Cannot move " + id); }
        changed(a); changed(b);
        return Store.id(b);
    }
    @Override public ParcelFileDescriptor openDocument(String id, String mode, CancellationSignal c) throws FileNotFoundException {
        File f = Store.file(id);
        if (f.isDirectory()) throw new FileNotFoundException(id + " is a folder");
        return ParcelFileDescriptor.open(f, ParcelFileDescriptor.parseMode(mode));
    }
    /** The picture itself: whoever asks decodes it smaller. */
    @Override public AssetFileDescriptor openDocumentThumbnail(String id, Point size, CancellationSignal c) throws FileNotFoundException { return new AssetFileDescriptor(openDocument(id, "r", c), 0, AssetFileDescriptor.UNKNOWN_LENGTH); }
}
