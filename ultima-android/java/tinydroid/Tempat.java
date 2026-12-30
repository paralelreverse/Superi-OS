package tinydroid;

import android.app.*;
import android.content.res.ColorStateList;
import android.graphics.Color;
import android.graphics.drawable.*;
import android.icu.text.TimeZoneNames;
import android.os.Bundle;
import android.text.*;
import android.view.*;
import android.widget.*;
import com.android.internal.app.*;
import java.util.*;

import static tinydroid.Sys.tr;

/** Language and region of the device, its time zone, and how its clock counts. As long as nobody has chosen something it has what the computer has. */
public final class Tempat extends Activity implements LocalePickerWithRegion.LocaleSelectedListener {
    static final String PAGE = "tinydroid.Tempat";
    /** What an app calls the pages that this one stands for */
    static boolean takes(String a) { return "android.settings.LOCALE_SETTINGS".equals(a) || "android.settings.DATE_SETTINGS".equals(a); }
    private final List<Runnable> all = new ArrayList<>();
    private int dp(float v) { return Math.round(v * getResources().getDisplayMetrics().density); }
    private TextView text(String s, float sp, int color) { TextView t = new TextView(this); t.setText(s); t.setTextSize(sp); t.setTextColor(color); t.setTextAlignment(View.TEXT_ALIGNMENT_VIEW_START); return t; }

    @Override protected void onCreate(Bundle b) {
        super.onCreate(b);
        // (another language makes this screen anew: Store.screen)
        names = null;
        getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_LAYOUT_STABLE | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL); root.setBackgroundColor(-1);
        TextView title = text(tr("Language and time"), 20, -1);
        title.setGravity(Gravity.CENTER_VERTICAL); title.setBackgroundColor(Browse.DEEP); title.setPaddingRelative(dp(20), dp(24), dp(20), 0);
        root.addView(title, new LinearLayout.LayoutParams(-1, dp(80)));
        page = new LinearLayout(this); page.setOrientation(LinearLayout.VERTICAL);
        search = new EditText(this); search.setHint(tr("Search languages")); search.setSingleLine();
        // the list is a part of Android, and knows how to look for a word
        search.addTextChangedListener(new Typed(w -> { Fragment f = getFragmentManager().findFragmentById(LIST); if (f instanceof LocalePickerWithRegion) ((LocalePickerWithRegion) f).onQueryTextChange(w); }));
        FrameLayout list = new FrameLayout(this); list.setId(LIST);
        root.addView(page); root.addView(search); root.addView(list, new LinearLayout.LayoutParams(-1, 0, 1));
        getFragmentManager().addOnBackStackChangedListener(this::show);
        row(page, tr("Language and region"), () -> like(Setelan.languages(), name(Boot.locale())), v -> {
            PopupMenu m = new PopupMenu(this, v);
            m.getMenu().add(tr("Same as the computer")).setOnMenuItemClickListener(i -> { Setelan.languages(""); show(); return true; });
            m.getMenu().add(tr("Choose a language")).setOnMenuItemClickListener(i -> { getFragmentManager().beginTransaction().replace(LIST, LocalePickerWithRegion.createLanguagePicker(this, this, false)).addToBackStack("languages").commit(); return true; });
            m.show();
        });
        row(page, tr("Time zone"), () -> like(Setelan.zone(), zone(TimeZone.getDefault().getID())), v -> zones());
        row(page, tr("24-hour format"), () -> android.text.format.DateFormat.getTimeFormat(this).format(new Date()), v -> { Settings.get().put("system", "time_12_24", android.text.format.DateFormat.is24HourFormat(this) ? "12" : "24"); show(); });
        setContentView(root);
        show();
    }
    private static final int LIST = 0x7f000001;
    private LinearLayout page;
    private EditText search;
    /** Either the page or the list of languages */
    private void show() {
        boolean list = getFragmentManager().getBackStackEntryCount() > 0;
        page.setVisibility(list ? View.GONE : View.VISIBLE); search.setVisibility(list ? View.VISIBLE : View.GONE);
        for (Runnable r : all) r.run();
    }
    @Override public void onConfigurationChanged(android.content.res.Configuration c) { super.onConfigurationChanged(c); show(); }
    private interface Word { void now(String w); }
    private static class Typed implements TextWatcher {
        final Word w; Typed(Word w) { this.w = w; }
        public void beforeTextChanged(CharSequence s, int i, int n, int m) { }
        public void onTextChanged(CharSequence s, int i, int n, int m) { }
        public void afterTextChanged(Editable s) { w.now(s.toString()); }
    }
    private interface Says { String now(); }
    private static String like(String chosen, String s) { return chosen.isEmpty() ? tr("Same as the computer: {0}", s) : s; }
    private void row(LinearLayout l, String name, Says about, View.OnClickListener tap) {
        LinearLayout r = new LinearLayout(this);
        r.setOrientation(LinearLayout.VERTICAL); r.setPadding(dp(20), dp(12), dp(20), dp(12));
        r.setBackground(new RippleDrawable(ColorStateList.valueOf(0x1f1f57c3), null, new ColorDrawable(-1)));
        TextView t = text("", 13, Browse.SOFT);
        r.addView(text(name, 16, Browse.INK)); r.addView(t);
        all.add(() -> t.setText(about.now()));
        r.setContentDescription(name); r.setOnClickListener(tap);
        l.addView(r);
    }
    private static String name(Locale l) { return LocaleHelper.getDisplayName(l, l, true); }
    public void onLocaleSelected(LocaleStore.LocaleInfo l) { search.setText(""); getFragmentManager().popBackStack(null, FragmentManager.POP_BACK_STACK_INCLUSIVE); Setelan.languages(l.getLocale().toLanguageTag()); }

    // ---- time zones, by their cities ----
    private static TimeZoneNames names;
    private static String offset(TimeZone z) { int m = z.getOffset(System.currentTimeMillis()) / 60000; return String.format(Locale.ROOT, "GMT%s%02d:%02d", m < 0 ? "-" : "+", Math.abs(m) / 60, Math.abs(m) % 60); }
    private static String zone(String id) {
        if (names == null) names = TimeZoneNames.getInstance(android.icu.util.ULocale.getDefault());
        String s = names.getExemplarLocationName(android.icu.util.TimeZone.getCanonicalID(id));
        return (s == null ? id : s) + " (" + offset(TimeZone.getTimeZone(id)) + ")";
    }
    private void zones() {
        class Z { String id, says; int at; public String toString() { return says; } }
        List<Z> l = new ArrayList<>();
        for (String id : android.icu.util.TimeZone.getAvailableIDs(android.icu.util.TimeZone.SystemTimeZoneType.CANONICAL_LOCATION, null, null)) { Z z = new Z(); z.id = id; z.says = zone(id); z.at = TimeZone.getTimeZone(id).getOffset(System.currentTimeMillis()); l.add(z); }
        java.text.Collator c = java.text.Collator.getInstance();
        l.sort((x, y) -> x.at != y.at ? Integer.compare(x.at, y.at) : c.compare(x.says, y.says));
        ArrayAdapter<Z> a = new ArrayAdapter<>(this, android.R.layout.simple_list_item_1, l);
        LinearLayout v = new LinearLayout(this);
        v.setOrientation(LinearLayout.VERTICAL); v.setPadding(dp(16), dp(8), dp(16), 0);
        EditText e = new EditText(this); e.setHint(tr("Search cities")); e.setSingleLine();
        ListView q = new ListView(this); q.setAdapter(a);
        v.addView(e); v.addView(q, new LinearLayout.LayoutParams(-1, dp(360)));
        // a word in the middle counts, too
        e.addTextChangedListener(new Typed(t -> { String w = t.trim().toLowerCase(); List<Z> f = new ArrayList<>(); for (Z z : l) if (z.says.toLowerCase().contains(w) || z.id.toLowerCase().replace('_', ' ').contains(w)) f.add(z); q.setAdapter(new ArrayAdapter<>(this, android.R.layout.simple_list_item_1, f)); }));
        AlertDialog d = new AlertDialog.Builder(this).setTitle(tr("Time zone")).setView(v).setNegativeButton(tr("Cancel"), null).setNeutralButton(tr("Same as the computer"), (x, i) -> { Setelan.zone(""); show(); }).create();
        q.setOnItemClickListener((p, x, i, id) -> { Setelan.zone(((Z) p.getItemAtPosition(i)).id); d.dismiss(); show(); });
        d.show();
    }
}
