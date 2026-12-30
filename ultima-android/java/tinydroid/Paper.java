package tinydroid;

import android.app.*;
import android.content.*;
import android.os.*;
import android.print.*;
import android.view.*;
import android.widget.*;
import java.io.*;
import java.util.*;

import static tinydroid.Sys.tr;

/**
 * Printing. There is no printer, and what is left then on a phone, too, is to keep the pages as a PDF: this asks for the paper, has the app lay out its pages and write
 * them, and puts the file where the downloads are.
 */
public final class Paper extends Activity {
    /** One time that an app has something printed */
    static final class Job { final PrintJobInfo info = new PrintJobInfo(); IPrintDocumentAdapter pages; }
    private static final ArrayList<Job> jobs = new ArrayList<>();
    private static final String ID = "job";
    public abstract static class Manager extends IPrintManager.Stub {
        private static final RemoteCallbackList<IPrintJobStateChangeListener> ears = new RemoteCallbackList<>();
        static void state(Job j, int s) {
            j.info.setState(s);
            for (int n = ears.beginBroadcast(); n > 0; n--) try { ears.getBroadcastItem(n - 1).onPrintJobStateChanged(j.info.getId()); } catch (RemoteException e) { }
            ears.finishBroadcast();
        }
        public Bundle print(String name, IPrintDocumentAdapter a, PrintAttributes how, String pkg, int app, int user) {
            Job j = new Job();
            j.pages = a;
            j.info.setId(new PrintJobId()); j.info.setLabel(name); j.info.setAppId(app); j.info.setCopies(1); j.info.setCreationTime(System.currentTimeMillis()); j.info.setAttributes(how); j.info.setState(PrintJobInfo.STATE_CREATED);
            jobs.add(j);
            Bundle b = new Bundle();
            b.putParcelable(PrintManager.EXTRA_PRINT_JOB, new PrintJobInfo(j.info));
            b.putParcelable(PrintManager.EXTRA_PRINT_DIALOG_INTENT, PendingIntent.getActivity(Boot.thread.getApplication(), jobs.size(), new Intent().setClassName("android", "tinydroid.Paper").putExtra(ID, jobs.size() - 1), 0).getIntentSender());
            return b;
        }
        public PrintJobInfo getPrintJobInfo(PrintJobId id, int app, int user) { for (Job j : jobs) if (j.info.getId().equals(id)) return new PrintJobInfo(j.info); return null; }
        public List<PrintJobInfo> getPrintJobInfos(int app, int user) { ArrayList<PrintJobInfo> l = new ArrayList<>(); for (Job j : jobs) l.add(new PrintJobInfo(j.info)); return l; }
        public void cancelPrintJob(PrintJobId id, int app, int user) { for (Job j : jobs) if (j.info.getId().equals(id) && j.info.getState() == PrintJobInfo.STATE_CREATED) state(j, PrintJobInfo.STATE_CANCELED); }
        public void addPrintJobStateChangeListener(IPrintJobStateChangeListener l, int app, int user) { ears.register(l); }
        public void removePrintJobStateChangeListener(IPrintJobStateChangeListener l, int user) { ears.unregister(l); }
    }

    private static final PrintAttributes.MediaSize[] SIZES = { PrintAttributes.MediaSize.ISO_A4, PrintAttributes.MediaSize.ISO_A5, PrintAttributes.MediaSize.NA_LETTER, PrintAttributes.MediaSize.NA_LEGAL };
    private static final String[] NAMES = { "A4", "A5", "Letter", "Legal" };
    private Job job;
    private AlertDialog ask;
    private PrintAttributes was, how;
    private File file;

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        Browse.clear(this);
        int n = getIntent().getIntExtra(ID, -1);
        // (the app has begun anew since: what it wanted to print is gone)
        if (n < 0 || n >= jobs.size() || jobs.get(n).info.getState() != PrintJobInfo.STATE_CREATED) { finish(); return; }
        job = jobs.get(n);
        PrintAttributes a = job.info.getAttributes();
        PrintAttributes.MediaSize m = a == null ? null : a.getMediaSize();
        int first = 0;
        // the size of a page as it is held upright names the paper
        if (m != null) for (int i = 0; i < SIZES.length; i++) if (SIZES[i].getId().equals(m.getId())) first = i;
        Context look = new ContextThemeWrapper(this, android.R.style.Theme_Material_Light_Dialog_Alert);
        LinearLayout l = new LinearLayout(look);
        l.setOrientation(LinearLayout.VERTICAL);
        int d = Math.round(20 * getResources().getDisplayMetrics().density);
        l.setPadding(d, d / 2, d, 0);
        Spinner paper = new Spinner(look);
        ArrayAdapter<String> names = new ArrayAdapter<>(look, android.R.layout.simple_spinner_item, NAMES); names.setDropDownViewResource(android.R.layout.simple_spinner_dropdown_item);
        paper.setAdapter(names); paper.setSelection(first);
        l.addView(paper);
        CheckBox lies = new CheckBox(look);
        lies.setText(tr("Landscape")); lies.setChecked(m != null && !m.isPortrait());
        l.addView(lies);
        ask = new AlertDialog.Builder(look).setTitle(tr("Print {0}", job.info.getLabel())).setView(l).setNegativeButton(tr("Cancel"), (x, w) -> finish()).setPositiveButton(tr("Save as PDF"), null).setOnCancelListener(x -> finish()).create();
        ask.show();
        for (int i = -3; i < 0; i++) if (ask.getButton(i) != null) ask.getButton(i).setTextColor(Browse.BLUE);
        // (the question stays until the file is there)
        ask.getButton(DialogInterface.BUTTON_POSITIVE).setOnClickListener(v -> { v.setEnabled(false); PrintAttributes.MediaSize s = SIZES[paper.getSelectedItemPosition()]; begin(lies.isChecked() ? s.asLandscape() : s.asPortrait()); });
    }
    @Override protected void onDestroy() {
        super.onDestroy();
        if (ask != null) ask.dismiss();
        if (job == null || isChangingConfigurations()) return;
        if (job.info.getState() < PrintJobInfo.STATE_COMPLETED) { if (file != null) file.delete(); Manager.state(job, PrintJobInfo.STATE_CANCELED); }
        try { job.pages.finish(); } catch (RemoteException e) { }
    }
    private void begin(PrintAttributes.MediaSize s) {
        PrintAttributes a = job.info.getAttributes();
        PrintAttributes.Builder b = new PrintAttributes.Builder().setMediaSize(s).setResolution(a != null && a.getResolution() != null ? a.getResolution() : new PrintAttributes.Resolution("pdf", "PDF", 300, 300)).setMinMargins(a != null && a.getMinMargins() != null ? a.getMinMargins() : PrintAttributes.Margins.NO_MARGINS).setColorMode(a != null && a.getColorMode() != 0 ? a.getColorMode() : PrintAttributes.COLOR_MODE_COLOR);
        was = new PrintAttributes.Builder().build(); how = b.build();
        job.info.setAttributes(how);
        Manager.state(job, PrintJobInfo.STATE_STARTED);
        try { job.pages.start(); job.pages.layout(was, how, new Laid(), new Bundle(), 1); } catch (RemoteException | RuntimeException e) { bad(e); }
    }
    private void bad(Object why) { android.util.Log.w("tinydroid", "print: " + why); runOnUiThread(() -> { if (file != null) file.delete(); Manager.state(job, PrintJobInfo.STATE_FAILED); Store.toast(tr("This can't be printed")); finish(); }); }
    private final class Laid extends ILayoutResultCallback.Stub {
        public void onLayoutStarted(ICancellationSignal c, int n) { }
        public void onLayoutFailed(CharSequence e, int n) { bad(e); }
        public void onLayoutCanceled(int n) { bad("canceled"); }
        public void onLayoutFinished(PrintDocumentInfo i, boolean changed, int n) {
            job.info.setDocumentInfo(i);
            try {
                String name = String.valueOf(i.getName()).replace('/', '_');
                File d = new File(Store.ROOT, "Download"); d.mkdirs();
                file = Store.reserve(d, "application/pdf", name.toLowerCase(Locale.ROOT).endsWith(".pdf") ? name : name + ".pdf");
                ParcelFileDescriptor f = ParcelFileDescriptor.open(file, ParcelFileDescriptor.MODE_READ_WRITE | ParcelFileDescriptor.MODE_TRUNCATE);
                job.pages.write(new PageRange[] { PageRange.ALL_PAGES }, f, new Written(f), 2);
            } catch (IOException | RemoteException | RuntimeException e) { bad(e); }
        }
    }
    private final class Written extends IWriteResultCallback.Stub {
        private final ParcelFileDescriptor f;
        Written(ParcelFileDescriptor f) { this.f = f; }
        private void close() { try { f.close(); } catch (IOException e) { } }
        public void onWriteStarted(ICancellationSignal c, int n) { }
        public void onWriteFailed(CharSequence e, int n) { close(); bad(e); }
        public void onWriteCanceled(int n) { close(); bad("canceled"); }
        public void onWriteFinished(PageRange[] p, int n) {
            close();
            runOnUiThread(() -> { job.info.setPages(p); Manager.state(job, PrintJobInfo.STATE_COMPLETED); Store.toast(tr("Saved to Downloads: {0}", file.getName())); finish(); });
        }
    }
}
