package id.tinydroid.home;

import android.app.Activity;
import android.content.Intent;
import android.graphics.*;
import android.os.Bundle;
import android.text.TextUtils;
import android.view.*;
import android.widget.*;
import java.io.*;
import tinydroid.Browse;
import tinydroid.Store;

import static tinydroid.Sys.tr;

/** Shows a picture or the beginning of a text. */
public class Lihat extends Activity {
    /** More of a text than this nobody reads here */
    static final int PART = 64 << 10;
    private Bitmap b;
    private int dp(float v) { return Math.round(v * getResources().getDisplayMetrics().density); }

    @Override protected void onCreate(Bundle s) {
        super.onCreate(s);
        File f = new File(String.valueOf(getIntent().getStringExtra("file")));
        String t = String.valueOf(getIntent().getType());
        boolean pic = t.startsWith("image/");
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(pic ? 0xff0a0f1c : Color.WHITE);
        LinearLayout head = new LinearLayout(this);
        head.setGravity(Gravity.CENTER_VERTICAL); head.setBackgroundColor(Browse.DEEP); head.setPaddingRelative(dp(20), dp(24), dp(8), 0);
        TextView n = new TextView(this);
        n.setText(f.getName()); n.setTextColor(-1); n.setTextSize(17); n.setSingleLine(); n.setEllipsize(TextUtils.TruncateAt.MIDDLE);
        head.addView(n, new LinearLayout.LayoutParams(0, -2, 1));
        TextView o = new TextView(this);
        o.setText(tr("Open with")); o.setTextColor(Browse.LIGHT); o.setTextSize(14); o.setGravity(Gravity.CENTER); o.setPadding(dp(12), 0, dp(12), 0);
        o.setOnClickListener(v -> startActivity(Intent.createChooser(new Intent(Intent.ACTION_VIEW).setDataAndType(Store.uri(f), t).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION), null)));
        head.addView(o, new LinearLayout.LayoutParams(-2, dp(52)));
        root.addView(head);
        if (pic) {
            b = picture(f);
            if (b == null) { TextView e = new TextView(this); e.setText(tr("This picture is too large or can't be read")); e.setTextColor(Browse.LIGHT); e.setGravity(Gravity.CENTER); root.addView(e, new LinearLayout.LayoutParams(-1, 0, 1)); }
            else { ImageView i = new ImageView(this); i.setImageBitmap(b); i.setScaleType(ImageView.ScaleType.FIT_CENTER); root.addView(i, new LinearLayout.LayoutParams(-1, 0, 1)); }
        } else {
            TextView x = new TextView(this);
            x.setTextColor(Browse.INK); x.setTextSize(14); x.setTypeface(t.equals("text/plain") || t.equals("text/markdown") ? Typeface.DEFAULT : Typeface.MONOSPACE); x.setPadding(dp(20), dp(16), dp(20), dp(24)); x.setTextIsSelectable(true);
            x.setText(text(f));
            ScrollView c = new ScrollView(this);
            c.addView(x);
            root.addView(c, new LinearLayout.LayoutParams(-1, 0, 1));
        }
        setContentView(root);
    }
    @Override protected void onDestroy() { super.onDestroy(); if (b != null) b.recycle(); }
    private static String text(File f) {
        try (FileInputStream i = new FileInputStream(f)) {
            byte[] b = new byte[(int) Math.min(PART, f.length())];
            int n = 0, k;
            while (n < b.length && (k = i.read(b, n, b.length - n)) > 0) n += k;
            return new String(b, 0, n, "UTF-8") + (f.length() > n ? "\n\n" + tr("(Only the beginning is shown. The whole file has {0}.)", Store.size(f.length())) : "");
        } catch (IOException e) { return tr("The file can't be read."); }
    }
    /** Not bigger than the screen, whatever the file holds */
    private Bitmap picture(File f) {
        try (FileInputStream i = new FileInputStream(f)) {
            BitmapFactory.Options o = new BitmapFactory.Options();
            o.inJustDecodeBounds = true;
            BitmapFactory.decodeFileDescriptor(i.getFD(), null, o);
            if (o.outWidth <= 0) return null;
            boolean jpeg = "image/jpeg".equals(o.outMimeType);
            // decoders other than PNG need the whole picture at once
            if (!"image/png".equals(o.outMimeType) && (long) o.outWidth * o.outHeight > 6_000_000) return null;
            int w = getResources().getDisplayMetrics().widthPixels, h = getResources().getDisplayMetrics().heightPixels, q = 1;
            while (o.outWidth / (q + 1) >= w && o.outHeight / (q + 1) >= h) q++;
            o.inJustDecodeBounds = false; o.inSampleSize = q; o.inPreferredConfig = Bitmap.Config.RGB_565;
            i.getChannel().position(0);
            Bitmap b = BitmapFactory.decodeFileDescriptor(i.getFD(), null, o);
            int turn = jpeg ? new Browse.Exif(f).turn : 0;
            if (b == null || turn == 0) return b;
            Matrix m = new Matrix(); m.postRotate(turn);
            Bitmap r = Bitmap.createBitmap(b, 0, 0, b.getWidth(), b.getHeight(), m, true);
            if (r != b) b.recycle();
            return r;
        } catch (IOException | RuntimeException e) { return null; }
    }
}
