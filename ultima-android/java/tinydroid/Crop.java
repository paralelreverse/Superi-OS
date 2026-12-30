package tinydroid;

import android.app.Activity;
import android.content.*;
import android.graphics.*;
import android.net.Uri;
import android.os.Bundle;
import android.view.*;
import android.widget.*;
import java.io.*;

import static tinydroid.Sys.tr;

/** A part of a picture, for apps that ask with com.android.camera.action.CROP: it moves with one finger and grows with two under a frame that stays. */
public final class Crop extends Activity {
    static final String ACTION = "com.android.camera.action.CROP";
    private Bitmap pic; private int turn; private float ratio, min; private Frame view;
    /** What a point of the turned picture is on the screen: {@code x * k + dx} */
    private float k, dx, dy;
    private final RectF hole = new RectF();

    private final class Frame extends View {
        private final Paint p = new Paint(Paint.FILTER_BITMAP_FLAG), dark = new Paint(), line = new Paint();
        private final Matrix m = new Matrix();
        private final ScaleGestureDetector two;
        private float lx, ly; private int id = -1;
        Frame() {
            super(Crop.this);
            dark.setColor(0xa0000000); line.setColor(-1); line.setStyle(Paint.Style.STROKE); line.setStrokeWidth(2 * getResources().getDisplayMetrics().density);
            two = new ScaleGestureDetector(Crop.this, new ScaleGestureDetector.SimpleOnScaleGestureListener() {
                @Override public boolean onScale(ScaleGestureDetector d) { float n = Math.max(min, Math.min(min * 12, k * d.getScaleFactor())); dx = d.getFocusX() - (d.getFocusX() - dx) * n / k; dy = d.getFocusY() - (d.getFocusY() - dy) * n / k; k = n; hold(); return true; }
            });
        }
        @Override protected void onSizeChanged(int w, int h, int ow, int oh) {
            float side = 20 * getResources().getDisplayMetrics().density, r = ratio > 0 ? ratio : (float) wide() / high(), a = Math.min(w - 2 * side, (h - 2 * side) * r);
            hole.set((w - a) / 2, (h - a / r) / 2, (w + a) / 2, (h + a / r) / 2);
            k = min = Math.max(hole.width() / wide(), hole.height() / high());
            dx = hole.centerX() - wide() * k / 2; dy = hole.centerY() - high() * k / 2;
        }
        /** The frame never shows more than there is. */
        private void hold() { dx = Math.min(hole.left, Math.max(hole.right - wide() * k, dx)); dy = Math.min(hole.top, Math.max(hole.bottom - high() * k, dy)); invalidate(); }
        @Override protected void onDraw(Canvas c) {
            straight(m); m.postScale(k, k); m.postTranslate(dx, dy);
            c.drawBitmap(pic, m, p);
            c.drawRect(0, 0, getWidth(), hole.top, dark); c.drawRect(0, hole.bottom, getWidth(), getHeight(), dark); c.drawRect(0, hole.top, hole.left, hole.bottom, dark); c.drawRect(hole.right, hole.top, getWidth(), hole.bottom, dark);
            c.drawRect(hole, line);
        }
        @Override public boolean onTouchEvent(MotionEvent e) {
            two.onTouchEvent(e);
            int i = e.findPointerIndex(id);
            if (e.getActionMasked() == MotionEvent.ACTION_MOVE && i >= 0 && !two.isInProgress()) { dx += e.getX(i) - lx; dy += e.getY(i) - ly; hold(); }
            if (e.getActionMasked() == MotionEvent.ACTION_POINTER_UP || i < 0 || two.isInProgress()) { i = e.getActionMasked() == MotionEvent.ACTION_POINTER_UP && e.getActionIndex() == 0 ? 1 : 0; id = e.getPointerId(i); }
            lx = e.getX(i); ly = e.getY(i);
            return true;
        }
    }
    private int wide() { return turn % 180 == 0 ? pic.getWidth() : pic.getHeight(); }
    private int high() { return turn % 180 == 0 ? pic.getHeight() : pic.getWidth(); }
    /** From the points in the file to those of the picture the way it was taken */
    private void straight(Matrix m) { m.setTranslate(-pic.getWidth() / 2f, -pic.getHeight() / 2f); m.postRotate(turn); m.postTranslate(wide() / 2f, high() / 2f); }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        setResult(RESULT_CANCELED);
        Intent i = getIntent();
        int ax = i.getIntExtra("aspectX", 0), ay = i.getIntExtra("aspectY", 0);
        ratio = ax > 0 && ay > 0 ? (float) ax / ay : 0;
        try { read(i.getData()); } catch (IOException | RuntimeException e) { android.util.Log.w("tinydroid", "crop", e); }
        if (pic == null) { pic = i.getParcelableExtra("data"); turn = 0; }
        if (pic == null) { Store.toast(tr("This picture can't be opened")); finish(); return; }
        float d = getResources().getDisplayMetrics().density;
        LinearLayout root = new LinearLayout(this), foot = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL); root.setBackgroundColor(0xff101010); root.setFitsSystemWindows(true);
        getWindow().setStatusBarColor(0xff101010);
        root.addView(view = new Frame(), new LinearLayout.LayoutParams(-1, 0, 1));
        foot.setGravity(Gravity.END); foot.setPadding((int) (8 * d), (int) (8 * d), (int) (8 * d), (int) (8 * d));
        for (int k = 0; k < 2; k++) { boolean yes = k == 1; Button x = new Button(this, null, android.R.attr.borderlessButtonStyle); x.setText(yes ? tr("Done") : tr("Cancel")); x.setTextColor(0xff8ab4f8); x.setOnClickListener(v -> { if (yes) done(); else finish(); }); foot.addView(x); }
        root.addView(foot, new LinearLayout.LayoutParams(-1, -2));
        setContentView(root);
    }
    private void read(Uri u) throws IOException {
        if (u == null) return;
        BitmapFactory.Options o = new BitmapFactory.Options(); o.inJustDecodeBounds = true;
        try (InputStream i = getContentResolver().openInputStream(u)) { BitmapFactory.decodeStream(i, null, o); }
        o.inJustDecodeBounds = false; o.inSampleSize = 1;
        while (Math.max(o.outWidth, o.outHeight) / o.inSampleSize > 2048) o.inSampleSize *= 2;
        try (InputStream i = getContentResolver().openInputStream(u)) { pic = BitmapFactory.decodeStream(i, null, o); }
        if ("image/jpeg".equals(o.outMimeType)) try (InputStream i = getContentResolver().openInputStream(u)) { int o1 = new android.media.ExifInterface(i).getAttributeInt("Orientation", 1); turn = o1 == 6 ? 90 : o1 == 3 ? 180 : o1 == 8 ? 270 : 0; }
    }
    private void done() {
        // touched before the frame had its place: that comes first
        if (hole.isEmpty()) { view.post(this::done); return; }
        Intent i = getIntent();
        RectF r = new RectF((hole.left - dx) / k, (hole.top - dy) / k, (hole.right - dx) / k, (hole.bottom - dy) / k);
        int w = i.getIntExtra("outputX", 0), h = i.getIntExtra("outputY", 0);
        if (w <= 0 || h <= 0 || w > 4096 || h > 4096 || !i.getBooleanExtra("scaleUpIfNeeded", i.getBooleanExtra("scale", true)) && (r.width() < w || r.height() < h)) { w = Math.max(1, Math.round(r.width())); h = Math.max(1, Math.round(r.height())); }
        Bitmap o = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888);
        Matrix m = new Matrix(); straight(m); m.postTranslate(-r.left, -r.top); m.postScale(w / r.width(), h / r.height());
        new Canvas(o).drawBitmap(pic, m, new Paint(Paint.FILTER_BITMAP_FLAG));
        Uri to = i.getParcelableExtra(android.provider.MediaStore.EXTRA_OUTPUT);
        Intent back = new Intent();
        if (to == null && !i.getBooleanExtra("return-data", false)) to = i.getData();
        if (to != null) {
            boolean png = "PNG".equalsIgnoreCase(i.getStringExtra("outputFormat"));
            try (OutputStream s = getContentResolver().openOutputStream(to, "wt")) { o.compress(png ? Bitmap.CompressFormat.PNG : Bitmap.CompressFormat.JPEG, 90, s); }
            catch (IOException | RuntimeException e) { android.util.Log.w("tinydroid", "crop", e); Store.toast(tr("The picture can't be saved")); finish(); return; }
            back.setData(to);
        }
        if (i.getBooleanExtra("return-data", false)) back.putExtra("data", o);
        setResult(RESULT_OK, back);
        finish();
    }
}
