//! The clock on the wall: how far a time zone is from Greenwich, and what it is called. The rules lie in the image (tzdata), as Android has them.
use crate::natives::bundle::{data, plain};
use crate::vm::Vm;

const RULES: &str = "/apex/com.android.tzdata/etc/tz/tzdata";
/// Year, month, day, hour, minute, second
pub fn date(s: i64) -> [i64; 6] {
    let (d, t) = (s.div_euclid(86400), s.rem_euclid(86400));
    let z = d + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    [yoe + era * 400 + (m <= 2) as i64, m, doy - (153 * mp + 2) / 5 + 1, t / 3600, t / 60 % 60, t % 60]
}
fn n32(d: &[u8], o: usize) -> i64 { d.get(o..o + 4).map_or(0, |b| i32::from_be_bytes(b.try_into().unwrap()) as i64) }
/// A time zone, from when until when this holds, seconds east of Greenwich, and how people there write it: WIB, CEST
#[derive(Default)]
pub struct Zone { name: String, from: i64, to: i64, pub off: i64, pub short: String }
/// That of the device, at `at` (seconds since 1970). The one that was asked for last is kept.
pub fn here(vm: &mut Vm, at: i64) -> &Zone {
    let name = vm.props.iter().find(|p| p.0 == "persist.sys.timezone").map_or("", |p| p.1.as_str());
    let z = &vm.ext.fw.zone;
    if z.name != name || at < z.from || at >= z.to {
        let name = name.to_string();
        vm.ext.fw.zone = vm.ext.files.map_file(RULES).and_then(|d| rules(d, &name, at)).unwrap_or(Zone { name, from: i64::MIN, to: i64::MAX, off: 0, short: "UTC".into() });
    }
    &vm.ext.fw.zone
}
pub fn offset(vm: &mut Vm, at: i64) -> i64 { here(vm, at).off }
/// Is there such a zone?
fn known(vm: &mut Vm, name: &str) -> bool { vm.ext.files.map_file(RULES).is_some_and(|d| rules(d, name, 0).is_some()) }
fn rules(d: &[u8], name: &str, at: i64) -> Option<Zone> {
    let (index, data) = (n32(d, 12) as usize, n32(d, 16) as usize);
    crate::mem::at(d, 0, data);
    let e = d.get(index..data)?.chunks_exact(52).find(|e| e[..40].splitn(2, |c| *c == 0).next() == Some(name.as_bytes()))?;
    let (o, len) = (data + n32(e, 40) as usize, n32(e, 44) as usize);
    crate::mem::at(d, o, len);
    let z = d.get(o..o + len)?;
    let (times, kinds) = (n32(z, 32) as usize, n32(z, 36) as usize);
    let (kind, how) = (44 + times * 4, 44 + times * 5);
    let time = |i: usize| n32(z, 44 + i * 4);
    let n = (0..times).take_while(|i| time(*i) <= at).count();
    // before the first change: the first kind that is not for the summer
    let k = if n > 0 { *z.get(kind + n - 1)? as usize } else { (0..kinds).find(|k| z.get(how + k * 6 + 4) == Some(&0)).unwrap_or(0) };
    let short = z.get(how + kinds * 6 + *z.get(how + k * 6 + 5)? as usize..)?.split(|c| *c == 0).next()?;
    Some(Zone { name: name.into(), from: if n > 0 { time(n - 1) } else { i64::MIN }, to: if n < times { time(n) } else { i64::MAX }, off: n32(z, how + k * 6), short: String::from_utf8_lossy(short).into_owned() })
}
/// The name of a zone as Android wants it. A computer says `Europe/Berlin`, or in its own words `W. Europe Standard Time`, or nothing more than `+120`: minutes east of Greenwich. Several of them stand
/// in lines, the best one first. `region`: Windows has one name for many countries.
pub fn name(vm: &mut Vm, said: &str, region: &str) -> String {
    for s in said.lines() {
        if let Some(m) = s.strip_prefix(['+', '-']).and_then(|n| n.parse::<i32>().ok()) { return near(if s.starts_with('-') { -m } else { m }); }
        if known(vm, s) { return s.into(); }
        let Some(z) = data(vm).and_then(|d| plain(d, "windowsZones")).and_then(|n| n.get("mapTimezones")).and_then(|n| n.get(s)) else { continue };
        if let Some(n) = z.get(region).or_else(|| z.get("001")).and_then(|n| n.text()) { if let Some(n) = n.split(' ').next().filter(|n| known(vm, n)) { return n.into(); } }
    }
    "UTC".into()
}
/// A zone that is so many minutes east of Greenwich
fn near(m: i32) -> String { match m { 210 => "Asia/Tehran".into(), 270 => "Asia/Kabul".into(), 330 => "Asia/Kolkata".into(), 345 => "Asia/Kathmandu".into(), 390 => "Asia/Yangon".into(), 570 => "Australia/Darwin".into(), -210 => "America/St_Johns".into(), 0 => "UTC".into(), _ => format!("Etc/GMT{:+}", -(m / 60)) } }

#[cfg(test)]
mod tests {
    /// Needs a system image: TINYDROID_SYS=<image>
    #[test]
    fn clocks() {
        let Ok(p) = std::env::var("TINYDROID_SYS") else { return };
        let d = std::fs::read(p + "/apex/com.android.tzdata/etc/tz/tzdata").unwrap();
        let o = |z: &str, at: i64| super::rules(&d, z, at).map(|r| r.off);
        assert_eq!((o("Asia/Jakarta", 1_600_000_000), o("Europe/Berlin", 1_600_000_000), o("Europe/Berlin", 1_610_000_000)), (Some(25200), Some(7200), Some(3600)));
        assert_eq!((o("America/New_York", 1_610_000_000), o("Asia/Kathmandu", 1_610_000_000), o("UTC", 5), o("Mars/Base", 5)), (Some(-18000), Some(20700), Some(0), None));
        assert_eq!(["Europe/Berlin", "Asia/Jakarta"].map(|z| super::rules(&d, z, 1_600_000_000).unwrap().short), ["CEST", "WIB"]);
        assert_eq!((super::near(-300), super::near(330)), ("Etc/GMT+5".into(), "Asia/Kolkata".into()));
        assert_eq!(super::date(1_600_000_000), [2020, 9, 13, 12, 26, 40]);
    }
}
