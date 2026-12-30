//! Letters of other scripts come from the fonts of this computer, as the image would be ten times as large with them.
//! A font is mapped when a text needs it, and only what is looked at is read.
use std::collections::HashMap;
use std::path::PathBuf;

/// For each script what may be there, the best first: Windows, then Linux. `name.ttc:2` is the third font of a collection.
const FONTS: &[(&str, &[&str])] = &[
    ("han", &["msyh.ttc", "msyh.ttf", "simsun.ttc", "msjh.ttc", "NotoSansCJK-Regular.ttc:2", "NotoSansCJKsc-Regular.otf", "NotoSansSC-Regular.otf", "NotoSansSC-Regular.ttf", "SourceHanSansSC-Regular.otf", "wqy-microhei.ttc", "wqy-zenhei.ttc", "DroidSansFallbackFull.ttf", "DroidSansFallback.ttf", "YuGothR.ttc", "msgothic.ttc", "ipag.ttf", "fonts-japanese-gothic.ttf"]),
    ("hant", &["msjh.ttc", "msjh.ttf", "mingliu.ttc", "NotoSansCJK-Regular.ttc:3", "NotoSansCJKtc-Regular.otf", "NotoSansTC-Regular.otf", "NotoSansTC-Regular.ttf", "SourceHanSansTC-Regular.otf"]),
    ("rare", &["simsunb.ttf", "mingliub.ttc", "SimsunExtG.ttf", "BabelStoneHan.ttf", "HanaMinB.ttf"]),
    ("kana", &["YuGothR.ttc", "YuGothM.ttc", "meiryo.ttc", "msgothic.ttc", "NotoSansCJK-Regular.ttc", "NotoSansCJKjp-Regular.otf", "NotoSansJP-Regular.otf", "NotoSansJP-Regular.ttf", "ipag.ttf", "ipagp.ttf", "fonts-japanese-gothic.ttf", "TakaoPGothic.ttf", "wqy-microhei.ttc", "wqy-zenhei.ttc", "DroidSansFallbackFull.ttf", "msyh.ttc"]),
    ("hangul", &["malgun.ttf", "gulim.ttc", "NotoSansCJK-Regular.ttc:1", "NotoSansCJKkr-Regular.otf", "NotoSansKR-Regular.otf", "NotoSansKR-Regular.ttf", "NanumGothic.ttf", "UnDotum.ttf", "wqy-microhei.ttc", "DroidSansFallbackFull.ttf"]),
    ("emoji", &["seguiemj.ttf", "NotoColorEmoji.ttf", "NotoColorEmoji-Regular.ttf", "Noto-COLRv1.ttf"]),
    ("arabic", &["segoeui.ttf", "arial.ttf", "tahoma.ttf", "NotoNaskhArabicUI-Regular.ttf", "NotoNaskhArabic-Regular.ttf", "NotoSansArabicUI-Regular.ttf", "NotoSansArabic-Regular.ttf", "DejaVuSans.ttf", "FreeSerif.ttf"]),
    ("hebrew", &["segoeui.ttf", "arial.ttf", "tahoma.ttf", "NotoSansHebrew-Regular.ttf", "DejaVuSans.ttf", "FreeSans.ttf", "FreeSerif.ttf"]),
    ("thai", &["LeelawUI.ttf", "leelawad.ttf", "tahoma.ttf", "NotoSansThaiUI-Regular.ttf", "NotoSansThai-Regular.ttf", "NotoSansThaiLooped-Regular.ttf", "Loma.otf", "Loma.ttf", "Garuda.otf", "FreeSerif.ttf"]),
    ("lao", &["LeelawUI.ttf", "NotoSansLaoUI-Regular.ttf", "NotoSansLao-Regular.ttf", "DejaVuSans.ttf"]),
    ("khmer", &["LeelawUI.ttf", "KhmerUI.ttf", "NotoSansKhmerUI-Regular.ttf", "NotoSansKhmer-Regular.ttf", "KhmerOS.ttf"]),
    ("myanmar", &["mmrtext.ttf", "NotoSansMyanmarUI-Regular.ttf", "NotoSansMyanmar-Regular.ttf", "Padauk-Regular.ttf"]),
    ("ethiopic", &["ebrima.ttf", "nyala.ttf", "NotoSansEthiopic-Regular.ttf", "FreeSerif.ttf"]),
    ("devanagari", &["Nirmala.ttc", "Nirmala.ttf", "mangal.ttf", "NotoSansDevanagariUI-Regular.ttf", "NotoSansDevanagari-Regular.ttf", "Lohit-Devanagari.ttf", "FreeSans.ttf", "FreeSerif.ttf"]),
    ("bengali", &["Nirmala.ttc", "Nirmala.ttf", "vrinda.ttf", "NotoSansBengaliUI-Regular.ttf", "NotoSansBengali-Regular.ttf", "Lohit-Bengali.ttf", "FreeSans.ttf", "FreeSerif.ttf"]),
    ("gurmukhi", &["Nirmala.ttc", "Nirmala.ttf", "raavi.ttf", "NotoSansGurmukhiUI-Regular.ttf", "NotoSansGurmukhi-Regular.ttf", "Lohit-Gurmukhi.ttf", "FreeSans.ttf"]),
    ("gujarati", &["Nirmala.ttc", "Nirmala.ttf", "shruti.ttf", "NotoSansGujaratiUI-Regular.ttf", "NotoSansGujarati-Regular.ttf", "Lohit-Gujarati.ttf", "FreeSans.ttf"]),
    ("oriya", &["Nirmala.ttc", "Nirmala.ttf", "kalinga.ttf", "NotoSansOriyaUI-Regular.ttf", "NotoSansOriya-Regular.ttf", "Lohit-Odia.ttf", "FreeSans.ttf"]),
    ("tamil", &["Nirmala.ttc", "Nirmala.ttf", "latha.ttf", "NotoSansTamilUI-Regular.ttf", "NotoSansTamil-Regular.ttf", "Lohit-Tamil.ttf", "FreeSerif.ttf"]),
    ("telugu", &["Nirmala.ttc", "Nirmala.ttf", "gautami.ttf", "NotoSansTeluguUI-Regular.ttf", "NotoSansTelugu-Regular.ttf", "Lohit-Telugu.ttf"]),
    ("kannada", &["Nirmala.ttc", "Nirmala.ttf", "tunga.ttf", "NotoSansKannadaUI-Regular.ttf", "NotoSansKannada-Regular.ttf", "Lohit-Kannada.ttf"]),
    ("malayalam", &["Nirmala.ttc", "Nirmala.ttf", "kartika.ttf", "NotoSansMalayalamUI-Regular.ttf", "NotoSansMalayalam-Regular.ttf", "Lohit-Malayalam.ttf", "FreeSerif.ttf"]),
    ("sinhala", &["Nirmala.ttc", "Nirmala.ttf", "iskpota.ttf", "NotoSansSinhalaUI-Regular.ttf", "NotoSansSinhala-Regular.ttf", "FreeSerif.ttf"]),
    // the rest by the names that Unicode has for scripts; a font of the Noto family is looked for, too
    ("Armn", &["segoeui.ttf", "sylfaen.ttf"]), ("Geor", &["segoeui.ttf", "sylfaen.ttf"]), ("Lisu", &["segoeui.ttf"]), ("Tibt", &["himalaya.ttf", "NotoSerifTibetan-Regular.ttf"]), ("Mong", &["monbaiti.ttf"]), ("Java", &["javatext.ttf"]), ("Yiii", &["msyi.ttf"]),
    ("Talu", &["ntailu.ttf"]), ("Tale", &["taile.ttf"]), ("Phag", &["phagspa.ttf"]), ("Syrc", &["seguihis.ttf", "estre.ttf", "NotoSansSyriacEastern-Regular.ttf"]), ("Thaa", &["mvboli.ttf"]), ("Cher", &["gadugi.ttf", "plantc.ttf"]), ("Cans", &["gadugi.ttf", "euphemia.ttf"]), ("Osge", &["gadugi.ttf"]),
    ("Nkoo", &["ebrima.ttf"]), ("Vaii", &["ebrima.ttf"]), ("Tfng", &["ebrima.ttf"]), ("Osma", &["ebrima.ttf"]), ("Adlm", &["ebrima.ttf"]), ("Bugi", &["LeelawUI.ttf"]), ("Olck", &["Nirmala.ttc", "Nirmala.ttf"]), ("Sora", &["Nirmala.ttc", "Nirmala.ttf"]), ("Mtei", &["Nirmala.ttc", "Nirmala.ttf"]),
    ("any ", &["segoeui.ttf", "seguisym.ttf", "seguihis.ttf", "sylfaen.ttf", "DejaVuSans.ttf", "FreeSerif.ttf", "FreeSans.ttf", "unifont.otf", "unifont.ttf"]),
];

/// What the fonts of the Noto family are called after, by the names that Unicode has for scripts (the first four letters)
const NOTO: &str = "AdlmAdlam AghbCaucasianAlbanian AhomAhom ArmiImperialAramaic ArmnArmenian AvstAvestan BaliBalinese BamuBamum BassBassaVah BatkBatak BhksBhaiksuki BrahBrahmi BugiBuginese BuhdBuhid CakmChakma CansCanadianAboriginal CariCarian ChamCham CherCherokee CoptCoptic CprtCypriot DsrtDeseret DuplDuployan EgypEgyptianHieroglyphs ElbaElbasan GeorGeorgian GlagGlagolitic GongGunjalaGondi GonmMasaramGondi GothGothic GranGrantha HanoHanunoo HmngPahawhHmong HmnpNyiakengPuachueHmong HungOldHungarian ItalOldItalic JavaJavanese KaliKayahLi KharKharoshthi KhojKhojki KthiKaithi LanaTaiTham LepcLepcha LimbLimbu LinaLinearA LinbLinearB LisuLisu LyciLycian LydiLydian MahjMahajani MandMandaic ManiManichaean MarcMarchen MedfMedefaidrin MendMendeKikakui ModiModi MongMongolian MrooMro MteiMeeteiMayek MultMultani NewaNewa NkooNKo NshuNushu OgamOgham OlckOlChiki OrkhOldTurkic OsgeOsage OsmaOsmanya PalmPalmyrene PaucPauCinHau PermOldPermic PhagPhagsPa PhnxPhoenician PlrdMiao RjngRejang RohgHanifiRohingya RunrRunic SamrSamaritan SarbOldSouthArabian SaurSaurashtra ShawShavian ShrdSharada SiddSiddham SindKhudawadi SogdSogdian SoraSoraSompeng SoyoSoyombo SundSundanese SyloSylotiNagri SyrcSyriac TagbTagbanwa TakrTakri TaleTaiLe TaluNewTaiLue TavtTaiViet TfngTifinagh TglgTagalog ThaaThaana TibtTibetan TirhTirhuta UgarUgaritic VaiiVai WaraWarangCiti WchoWancho XpeoOldPersian XsuxCuneiform YiiiYi ZanbZanabazarSquare";

fn folders() -> Vec<PathBuf> {
    let e = |k: &str| std::env::var_os(k).map(PathBuf::from);
    #[cfg(windows)]
    let v = vec![e("WINDIR").or_else(|| e("SystemRoot")).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts"), e("LOCALAPPDATA").unwrap_or_default().join("Microsoft\\Windows\\Fonts")];
    #[cfg(not(windows))]
    let v = {
        let home = e("HOME").unwrap_or_default();
        vec![home.join(".local/share/fonts"), home.join(".fonts"), "/usr/local/share/fonts".into(), "/usr/share/fonts".into(), "/usr/share/texmf/fonts/opentype/public".into(), "/run/host/fonts".into()]
    };
    v
}
/// What is in a folder, and is it a folder, too? Links lead to files, but not into other folders.
#[cfg(windows)]
fn inside(d: &std::path::Path) -> Vec<(String, bool)> { std::fs::read_dir(d).map_or(vec![], |r| r.flatten().filter_map(|f| Some((f.file_name().into_string().ok()?, f.file_type().is_ok_and(|t| t.is_dir())))).collect()) }
/// (Not with the C library: `names` says why.)
#[cfg(not(windows))]
fn inside(d: &std::path::Path) -> Vec<(String, bool)> {
    let font = |n: &str| [".ttf", ".ttc", ".otf"].iter().any(|e| n.ends_with(e));
    crate::os::fs::names(d.to_str().unwrap_or("")).unwrap_or_default().into_iter().map(|n| { let dir = !font(&n) && std::fs::symlink_metadata(d.join(&n)).is_ok_and(|m| m.is_dir()); (n, dir) }).collect()
}
/// The files in the folders for fonts, by their names in small letters
fn files() -> HashMap<String, PathBuf> {
    let mut m = HashMap::new();
    let mut todo: Vec<(PathBuf, u32)> = folders().into_iter().map(|p| (p, 0)).collect();
    while let Some((d, deep)) = todo.pop() {
        for (n, dir) in inside(&d) {
            let p = d.join(&n);
            if dir { if deep < 6 { todo.push((p, deep + 1)); } } else { m.entry(n.to_lowercase()).or_insert(p); }
        }
    }
    m
}
/// What there is for a script, the best first
fn named(script: &str) -> impl Iterator<Item = (&'static PathBuf, usize)> + '_ {
    static FILES: std::sync::OnceLock<HashMap<String, PathBuf>> = std::sync::OnceLock::new();
    let noto = NOTO.split(' ').filter(move |n| n[..4] == *script).flat_map(|n| ["Sans", "Serif"].iter().flat_map(move |k| ["ttf", "otf"].map(|e| format!("Noto{k}{}-Regular.{e}", &n[4..]))));
    FONTS.iter().filter(move |f| f.0 == script).flat_map(|f| f.1).map(|n| n.to_string()).chain(noto).filter_map(|n| {
        let (n, i) = n.split_once(':').map_or((&*n, 0), |(a, b)| (a, b.parse().unwrap_or(0)));
        Some((FILES.get_or_init(files).get(&n.to_lowercase())?, i))
    })
}
/// The same for the storage: names in /system/fonts, and the files of this computer that they mean
pub fn lent() -> Vec<(String, String)> {
    if std::env::var_os("TINYDROID_NOFONTS").is_some() { return vec![]; }
    let first = |s: &str| named(s).filter_map(|f| f.0.to_str()).find(|p| std::fs::File::open(p).is_ok());
    let han = first("han");
    tinydroid_core::fw::text::LENT.iter().filter_map(|(s, n, _)| { let p = first(s)?; if *s != "han" && Some(p) == han { return None; } Some((format!("/system/fonts/{n}"), p.to_string())) }).collect()
}
#[derive(Default)]
pub struct Fonts { open: HashMap<PathBuf, &'static [u8]> }
impl Fonts {
    pub fn find(&mut self, script: &str) -> Option<(&'static [u8], usize)> {
        if std::env::var_os("TINYDROID_NOFONTS").is_some() { return None; }
        for (p, i) in named(script) {
            if let Some(d) = self.open.get(p) { return Some((d, i)); }
            let Some(p8) = p.to_str() else { continue };
            if let Ok(d) = crate::os::map(p8) { self.open.insert(p.clone(), d); return Some((d, i)); }
        }
        None
    }
}
