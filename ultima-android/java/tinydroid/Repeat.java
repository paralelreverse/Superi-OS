package tinydroid;

import java.time.*;
import java.time.temporal.TemporalAdjusters;
import java.util.*;

/** When something that repeats happens (RFC 5545), for the calendar: the first time always counts, whether the rule fits it or not. */
final class Repeat {
    private static final int MOST = 20000;
    private static final String DAYS = "MOTUWETHFRSASU";
    /** The times of an event from {from} to {to}, in order */
    static TreeSet<Long> times(long start, String zone, boolean allDay, String rrule, String rdate, String exrule, String exdate, long from, long to) {
        ZoneId z = allDay ? ZoneOffset.UTC : zone(zone);
        TreeSet<Long> r = new TreeSet<>(), no = new TreeSet<>();
        if (start >= from && start <= to) r.add(start);
        for (String s : lines(rrule)) rule(s, start, z, from, to, r);
        dates(rdate, z, from, to, r);
        for (String s : lines(exrule)) rule(s, start, z, from, to, no);
        dates(exdate, z, from, to, no);
        r.removeAll(no);
        return r;
    }
    static ZoneId zone(String z) { return TimeZone.getTimeZone(z == null ? TimeZone.getDefault().getID() : z).toZoneId(); }
    private static String[] lines(String s) { return s == null || s.trim().isEmpty() ? new String[0] : s.trim().split("\n"); }
    /** "20261231", "20261231T170000", "20261231T170000Z", maybe with "Asia/Jakarta;" in front of the whole list */
    private static long time(String s, ZoneId z) {
        s = s.trim();
        LocalDate d = LocalDate.of(Integer.parseInt(s.substring(0, 4)), Integer.parseInt(s.substring(4, 6)), Integer.parseInt(s.substring(6, 8)));
        if (s.length() < 15) return d.atStartOfDay(z).toInstant().toEpochMilli();
        return d.atTime(Integer.parseInt(s.substring(9, 11)), Integer.parseInt(s.substring(11, 13)), Integer.parseInt(s.substring(13, 15))).atZone(s.endsWith("Z") ? ZoneOffset.UTC : z).toInstant().toEpochMilli();
    }
    private static void dates(String l, ZoneId z, long from, long to, TreeSet<Long> r) {
        for (String s : lines(l)) {
            int i = s.indexOf(';');
            ZoneId w = i > 0 ? zone(s.substring(0, i)) : z;
            for (String t : s.substring(i + 1).split(",")) try { long x = time(t, w); if (x >= from && x <= to) r.add(x); } catch (RuntimeException e) { }
        }
    }
    private static int[] numbers(String s) { if (s == null) return new int[0]; String[] w = s.split(","); int[] r = new int[w.length]; for (int i = 0; i < r.length; i++) r[i] = Integer.parseInt(w[i].trim()); return r; }
    private static boolean has(int[] l, int v, int of) { for (int x : l) if (x == v || x < 0 && of + 1 + x == v) return true; return l.length == 0; }

    private static void rule(String s, long first, ZoneId z, long from, long to, TreeSet<Long> out) {
        HashMap<String, String> m = new HashMap<>();
        for (String x : s.trim().replaceFirst("^(EX)?RRULE:", "").toUpperCase(Locale.ROOT).split(";")) { int i = x.indexOf('='); if (i > 0) m.put(x.substring(0, i), x.substring(i + 1)); }
        try {
            String freq = String.valueOf(m.get("FREQ"));
            int every = Math.max(1, Integer.parseInt(m.getOrDefault("INTERVAL", "1"))), left = Integer.parseInt(m.getOrDefault("COUNT", "" + Integer.MAX_VALUE)) - 1;
            LocalDateTime st = Instant.ofEpochMilli(first).atZone(z).toLocalDateTime();
            LocalDate d0 = st.toLocalDate();
            String u = m.get("UNTIL");
            long until = u == null ? to : Math.min(to, u.length() < 15 ? time(u, z) + 86399999L : time(u, z));
            int[] months = numbers(m.get("BYMONTH")), days = numbers(m.get("BYMONTHDAY")), pick = numbers(m.get("BYSETPOS"));
            // {which one in the month or year, or 0 for all, day of the week}
            ArrayList<int[]> week = new ArrayList<>();
            if (m.get("BYDAY") != null) for (String x : m.get("BYDAY").split(",")) { x = x.trim(); int l = x.length(); week.add(new int[] { l > 2 ? Integer.parseInt(x.substring(0, l - 2).replace("+", "")) : 0, DAYS.indexOf(x.substring(l - 2)) / 2 + 1 }); }
            DayOfWeek begin = DayOfWeek.of(DAYS.indexOf(m.getOrDefault("WKST", "MO")) / 2 + 1);
            for (int k = 0, n = 0; k < MOST && n < MOST; k++) {
                TreeSet<LocalDate> l = new TreeSet<>();
                LocalDate at;
                switch (freq) {
                    case "DAILY": at = d0.plusDays((long) k * every); if (has(months, at.getMonthValue(), 0) && has(days, at.getDayOfMonth(), at.lengthOfMonth()) && on(week, at)) l.add(at); break;
                    case "WEEKLY": at = d0.with(TemporalAdjusters.previousOrSame(begin)).plusWeeks((long) k * every); for (int i = 0; i < 7; i++) { LocalDate x = at.plusDays(i); if (has(months, x.getMonthValue(), 0) && (week.isEmpty() ? x.getDayOfWeek() == d0.getDayOfWeek() : on(week, x))) l.add(x); } break;
                    case "MONTHLY": at = d0.withDayOfMonth(1).plusMonths((long) k * every); if (has(months, at.getMonthValue(), 0)) month(at, week, days, d0.getDayOfMonth(), l); break;
                    case "YEARLY":
                        at = d0.withDayOfYear(1).plusYears((long) k * every);
                        if (months.length == 0 && days.length == 0 && !week.isEmpty()) { for (int[] w : week) nth(at, at.lengthOfYear(), w, l); break; }
                        for (int i = 1; i <= 12; i++) if (months.length > 0 ? has(months, i, 0) : days.length > 0 || i == d0.getMonthValue()) month(at.withMonth(i), week, days, d0.getDayOfMonth(), l);
                        break;
                    default: return;
                }
                if (pick.length > 0) { ArrayList<LocalDate> a = new ArrayList<>(l); l.clear(); for (int p : pick) { int i = p > 0 ? p - 1 : a.size() + p; if (i >= 0 && i < a.size()) l.add(a.get(i)); } }
                for (LocalDate x : l) {
                    if (!x.isAfter(d0)) continue;
                    long t = x.atTime(st.toLocalTime()).atZone(z).toInstant().toEpochMilli();
                    if (t > until || left-- <= 0) return;
                    if (t >= from) { out.add(t); n++; }
                }
                if (at.atStartOfDay(z).toInstant().toEpochMilli() > until) return;
            }
        } catch (RuntimeException e) { android.util.Log.w("tinydroid", "calendar: " + s + ": " + e); }
    }
    private static boolean on(ArrayList<int[]> week, LocalDate d) { for (int[] w : week) if (w[1] == d.getDayOfWeek().getValue()) return true; return week.isEmpty(); }
    /** Every such day of a month or year, or one of them */
    private static void nth(LocalDate at, int len, int[] w, TreeSet<LocalDate> l) {
        LocalDate f = at.with(TemporalAdjusters.nextOrSame(DayOfWeek.of(w[1])));
        int skip = (int) (f.toEpochDay() - at.toEpochDay()), many = (len - skip + 6) / 7;
        if (w[0] == 0) for (int i = 0; i < many; i++) l.add(f.plusWeeks(i));
        else { int i = w[0] > 0 ? w[0] - 1 : many + w[0]; if (i >= 0 && i < many) l.add(f.plusWeeks(i)); }
    }
    private static void month(LocalDate at, ArrayList<int[]> week, int[] days, int day, TreeSet<LocalDate> l) {
        int len = at.lengthOfMonth();
        TreeSet<LocalDate> a = new TreeSet<>();
        for (int[] w : week) nth(at, len, w, a);
        if (week.isEmpty() && days.length == 0) { if (day <= len) a.add(at.withDayOfMonth(day)); }
        else if (week.isEmpty()) { for (int i = 1; i <= len; i++) if (has(days, i, len)) a.add(at.withDayOfMonth(i)); }
        else a.removeIf(x -> !has(days, x.getDayOfMonth(), len));
        l.addAll(a);
    }
    /** "P1D", "PT1H30M", "P3600S", "P2W" in milliseconds */
    static long span(String s) {
        long r = 0, n = 0;
        if (s != null) for (int i = 0; i < s.length(); i++) { char c = s.charAt(i); if (c >= '0' && c <= '9') { n = n * 10 + c - '0'; continue; } r += n * (c == 'W' ? 604800 : c == 'D' ? 86400 : c == 'H' ? 3600 : c == 'M' ? 60 : c == 'S' ? 1 : 0); n = 0; }
        return (s != null && s.startsWith("-") ? -r : r) * 1000;
    }
}
