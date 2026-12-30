// Parts follow ICU (Unicode License), see NOTICE
//! What countries, languages and scripts are called. The names lie in ICU's data file (bundle.rs). Codes that do not change with the language are written down here.
use super::bundle::*;
use super::world::Tag;
use crate::vm::*;

/// ISO 3166: two letters, three letters
const COUNTRIES: &str = "ADAND AEARE AFAFG AGATG AIAIA ALALB AMARM AOAGO AQATA ARARG ASASM ATAUT AUAUS AWABW AXALA AZAZE BABIH BBBRB BDBGD BEBEL BFBFA BGBGR BHBHR BIBDI BJBEN BLBLM BMBMU BNBRN BOBOL BQBES BRBRA BSBHS BTBTN BVBVT BWBWA BYBLR BZBLZ CACAN CCCCK CDCOD CFCAF CGCOG CHCHE CICIV CKCOK CLCHL CMCMR CNCHN COCOL CRCRI CUCUB CVCPV CWCUW CXCXR CYCYP CZCZE DEDEU DJDJI DKDNK DMDMA DODOM DZDZA ECECU EEEST EGEGY EHESH ERERI ESESP ETETH FIFIN FJFJI FKFLK FMFSM FOFRO FRFRA GAGAB GBGBR GDGRD GEGEO GFGUF GGGGY GHGHA GIGIB GLGRL GMGMB GNGIN GPGLP GQGNQ GRGRC GSSGS GTGTM GUGUM GWGNB GYGUY HKHKG HMHMD HNHND HRHRV HTHTI HUHUN IDIDN IEIRL ILISR IMIMN ININD IOIOT IQIRQ IRIRN ISISL ITITA JEJEY JMJAM JOJOR JPJPN KEKEN KGKGZ KHKHM KIKIR KMCOM KNKNA KPPRK KRKOR KWKWT KYCYM KZKAZ LALAO LBLBN LCLCA LILIE LKLKA LRLBR LSLSO LTLTU LULUX LVLVA LYLBY MAMAR MCMCO MDMDA MEMNE MFMAF MGMDG MHMHL MKMKD MLMLI MMMMR MNMNG MOMAC MPMNP MQMTQ MRMRT MSMSR MTMLT MUMUS MVMDV MWMWI MXMEX MYMYS MZMOZ NANAM NCNCL NENER NFNFK NGNGA NINIC NLNLD NONOR NPNPL NRNRU NUNIU NZNZL OMOMN PAPAN PEPER PFPYF PGPNG PHPHL PKPAK PLPOL PMSPM PNPCN PRPRI PSPSE PTPRT PWPLW PYPRY QAQAT REREU ROROU RSSRB RURUS RWRWA SASAU SBSLB SCSYC SDSDN SESWE SGSGP SHSHN SISVN SJSJM SKSVK SLSLE SMSMR SNSEN SOSOM SRSUR SSSSD STSTP SVSLV SXSXM SYSYR SZSWZ TCTCA TDTCD TFATF TGTGO THTHA TJTJK TKTKL TLTLS TMTKM TNTUN TOTON TRTUR TTTTO TVTUV TWTWN TZTZA UAUKR UGUGA UMUMI USUSA UYURY UZUZB VAVAT VCVCT VEVEN VGVGB VIVIR VNVNM VUVUT WFWLF WSWSM YEYEM YTMYT ZAZAF ZMZMB ZWZWE";
/// The languages of ICU: two letters and the three that mean the same, or only three
const LANGUAGES: &str = "aaaar ababk ace ach ada ady aeave aeb afafr afh agq ain akaka akk akz ale aln alt amamh anarg ang anp arara arc arn aro arp arq ars arw ary arz asasm asa ase ast avava avk awa ayaym azaze babak bal ban bar bas bax bbc bbj bebel bej bem bew bez bfd bfq bgbul bgn bho bibis bik bin bjn bkm bla bmbam bnben bobod bpy bqi brbre bra brh brx bsbos bss bua bug bum byn byv cacat cad car cay cch ccp ceche ceb cgg chcha chb chg chk chm chn cho chp chr chy ckb cocos cop cps crcre crh csces csb cuchu cvchv cycym dadan dak dar dav dedeu del den dgr din dje doi dsb dtp dua dum dvdiv dyo dyu dzdzo dzg ebu eeewe efi egl egy eka elell elx eneng enm eoepo esspa esu etest eueus ewo ext fafas fan fat ffful fifin fil fit fjfij fofao fon frfra frc frm fro frp frr frs fur fyfry gagle gaa gag gan gay gba gbz gdgla gez gil glglg glk gmh gngrn goh gom gon gor got grb grc gsw guguj guc gur guz gvglv gwi hahau hai hak haw heheb hihin hif hil hit hmn hohmo hrhrv hsb hsn hthat huhun hup hyhye hzher iaina iba ibb idind ieile igibo iiiii ikipk ilo inh ioido isisl itita iuiku izh jajpn jam jbo jgo jmc jpr jrb jut jvjav kakat kaa kab kac kaj kam kaw kbd kbl kcg kde kea ken kfo kgkon kgp kha kho khq khw kikik kiu kjkua kkkaz kkj klkal kln kmkhm kmb knkan kokor koi kok kos kpe krkau krc kri krj krl kru kskas ksb ksf ksh kukur kum kut kvkom kwcor kykir lalat lad lag lah lam lbltz lez lfn lglug lilim lij liv lkt lmo lnlin lolao lol loz lrc ltlit ltg lulub lua lui lun luo lus luy lvlav lzh lzz mad maf mag mai mak man mas mde mdf mdh mdr men mer mfe mgmlg mga mgh mgo mhmah mimri mic min mis mkmkd mlmal mnmon mnc mni momol moh mos mrmar mrj msmsa mtmlt mua mul mus mwl mwr mwv mymya mye myv mzn nanau nan nap naq nbnob ndnde nds nenep new ngndo nia niu njo nlnld nmg nnnno nnh nonor nog non nov nqo nrnbl nso nus nvnav nwc nynya nym nyn nyo nzi ococi ojoji omorm orori ososs osa ota papan pag pal pam pap pau pcd pdc pdt peo pfl phn pipli plpol pms pnt pon prg pro pspus ptpor quque quc qug raj rap rar rgn rif rmroh rnrun roron rof rom rtm rurus rue rug rup rwkin rwk sasan sad sah sam saq sas sat saz sba sbp scsrd scn sco sdsnd sdc sdh sesme see seh sei sel ses sgsag sga sgs shi shn shu sisin sid skslk slslv sli sly smsmo sma smj smn sms snsna snk sosom sog sqsqi srsrp srn srr ssssw ssy stsot stq susun suk sus sux svswe swswa swb swc syc syr szl tatam tcy tetel tem teo ter tet tgtgk ththa titir tig tiv tktuk tkl tkr tltgl tlh tli tly tmh tntsn toton tog tpi trtur tru trv tstso tsd tsi tttat ttt tum tvl twtwi twq tytah tyv tzm udm uguig uga ukukr umb und ururd uzuzb vai veven vec vep vivie vls vmf vovol vot vro vun wawln wae wal war was wbp wowol wuu xal xhxho xmf xog yao yap yav ybb yiyid yoyor yrl yue zazha zap zbl zea zen zgh zhzho zuzul zun zxx zza";
/// Codes that are not in use any more. Java still says the first three for Indonesian, Hebrew and Yiddish
const OLD_LANGUAGES: &str = "inind iwheb jiyid jwjaw shsrp";
pub fn country(c: &str) -> Option<&'static str> { COUNTRIES.split(' ').find(|x| &x[..2] == c).map(|x| &x[2..]) }
/// The three letters for two
fn language(l: &str) -> Option<&'static str> { LANGUAGES.split(' ').chain(OLD_LANGUAGES.split(' ')).find(|x| x.len() == 5 && &x[..2] == l).map(|x| &x[2..]) }

/// What something is called in the language of `target`
fn called(vm: &mut Vm, target: &str, dir: &str, path: &str) -> Option<String> { let d = data(vm)?; let c = Chain::open(d, dir, &Tag::parse(target).id(), &super::world::device(vm)); c.text(path) }
pub fn register(n: &mut Nats) {
    n.class("Llibcore/icu/ICU;");
    n.n("getISO3Country", |vm, a| { let r = Tag::parse(&vm.str_get(a.r(0))).region; Ok(vm.str_new(country(&r).unwrap_or("")) as u64) });
    n.n("getISO3Language", |vm, a| { let l = Tag::parse(&vm.str_get(a.r(0))).lang; let s = if l.len() == 3 { &l } else { language(&l).unwrap_or("") }; Ok(vm.str_new(s) as u64) });
    n.n("getISOCountriesNative", |vm, _| Ok(vm.arr_strs(&COUNTRIES.split(' ').map(|x| x[..2].to_string()).collect::<Vec<_>>()) as u64));
    n.n("getISOLanguagesNative", |vm, _| Ok(vm.arr_strs(&LANGUAGES.split(' ').map(|x| if x.len() == 5 { &x[..2] } else { x }.to_string()).collect::<Vec<_>>()) as u64));
    n.class("Lcom/android/icu/util/LocaleNative;");
    // (tag, language to say it in)
    n.n("getDisplayCountryNative", |vm, a| { let r = Tag::parse(&vm.str_get(a.r(0))).region; if r.is_empty() { return Ok(vm.str_new("") as u64); } let t = vm.str_get(a.r(1)); let s = called(vm, &t, "region/", &format!("Countries/{r}")).unwrap_or(r); Ok(vm.str_new(&s) as u64) });
    n.n("getDisplayLanguageNative", |vm, a| { let l = Tag::parse(&vm.str_get(a.r(0))).lang; if l.is_empty() { return Ok(vm.str_new("") as u64); } let t = vm.str_get(a.r(1)); let s = called(vm, &t, "lang/", &format!("Languages/{l}")).unwrap_or(l); Ok(vm.str_new(&s) as u64) });
    n.n("getDisplayScriptNative", |vm, a| { let c = Tag::parse(&vm.str_get(a.r(0))).script; if c.is_empty() { return Ok(vm.str_new("") as u64); } let t = vm.str_get(a.r(1)); let s = called(vm, &t, "lang/", &format!("Scripts/{c}")).unwrap_or(c); Ok(vm.str_new(&s) as u64) });
    n.n("getDisplayVariantNative", |vm, a| { let v = Tag::parse(&vm.str_get(a.r(0))).variant; if v.is_empty() { return Ok(vm.str_new("") as u64); } let t = vm.str_get(a.r(1)); let s = called(vm, &t, "lang/", &format!("Variants/{v}")).unwrap_or(v); Ok(vm.str_new(&s) as u64) });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes() {
        assert_eq!(country("ID"), Some("IDN"));
        assert!(COUNTRIES.split(' ').count() == 249 && COUNTRIES.split(' ').all(|c| c.len() == 5));
        assert!(LANGUAGES.split(' ').count() == 596 && LANGUAGES.split(' ').all(|l| l.len() == 5 || l.len() == 3));
        assert_eq!([language("id"), language("in"), language("de"), language("xx"), language("")], [Some("ind"), Some("ind"), Some("deu"), None, None]);
    }
}
