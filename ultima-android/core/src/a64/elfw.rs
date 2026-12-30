//! Writes small ELF files for the system's own dynamic linker to load: the
//! main program and the libraries whose functions live in the runtime.
pub struct Sym { pub name: String, pub off: u32, pub size: u32, pub func: bool }
fn w16(v: &mut Vec<u8>, x: u16) { v.extend(x.to_le_bytes()); }
fn w32(v: &mut Vec<u8>, x: u32) { v.extend(x.to_le_bytes()); }
fn w64(v: &mut Vec<u8>, x: u64) { v.extend(x.to_le_bytes()); }
fn align(v: &mut Vec<u8>, n: usize) { while v.len() % n != 0 { v.push(0); } }
fn sysv_hash(s: &[u8]) -> u32 { let mut h = 0u32; for &c in s { h = (h << 4).wrapping_add(c as u32); let g = h & 0xf000_0000; h ^= g >> 24; h &= !g; } h }

/// `text` holds the code; symbol offsets are relative to it. Data symbols
/// (func = false) are relative to `data`.
pub fn build(soname: Option<&str>, needed: &[&str], syms: &[Sym], text: &[u8], data: &[u8], interp: Option<&str>) -> Vec<u8> {
    let mut strs = vec![0u8];
    let mut add = |s: &str| -> u32 { let o = strs.len() as u32; strs.extend(s.as_bytes()); strs.push(0); o };
    let need: Vec<u32> = needed.iter().map(|n| add(n)).collect();
    let so = soname.map(|s| add(s));
    let names: Vec<u32> = syms.iter().map(|s| add(&s.name)).collect();
    let nph = 4 + if interp.is_some() { 2 } else { 0 };
    let mut o = vec![0u8; 64 + nph * 56];
    let interp_at = o.len();
    if let Some(i) = interp { o.extend(i.as_bytes()); o.push(0); }
    align(&mut o, 8);
    let sym_at = o.len();
    let nsym = syms.len() + 1;
    let hash_len = 8 + 4 * (nsym / 2 + 1) + 4 * nsym;
    let str_at = sym_at + nsym * 24;
    let hash_at = (str_at + strs.len() + 7) & !7;
    let text_at = (hash_at + hash_len + 15) & !15;
    let data_va = (text_at + text.len() + 4095) & !4095;
    let dyn_len = (need.len() + so.is_some() as usize + 6) * 16;
    let dyn_at = data_va;
    let user_at = dyn_at + dyn_len;
    o.extend([0u8; 24]);
    for (s, n) in syms.iter().zip(&names) {
        w32(&mut o, *n);
        o.push(0x10 | if s.func { 2 } else { 1 });
        o.push(0);
        w16(&mut o, 1);
        w64(&mut o, if s.func { text_at + s.off as usize } else { user_at + s.off as usize } as u64);
        w64(&mut o, s.size as u64);
    }
    o.extend(&strs);
    align(&mut o, 8);
    let nb = nsym / 2 + 1;
    let mut bucket = vec![0u32; nb];
    let mut chain = vec![0u32; nsym];
    for (i, s) in syms.iter().enumerate() { let b = sysv_hash(s.name.as_bytes()) as usize % nb; chain[i + 1] = bucket[b]; bucket[b] = i as u32 + 1; }
    w32(&mut o, nb as u32);
    w32(&mut o, nsym as u32);
    for b in bucket { w32(&mut o, b); }
    for c in chain { w32(&mut o, c); }
    align(&mut o, 16);
    o.extend(text);
    let rx_len = o.len();
    align(&mut o, 4096);
    assert_eq!(o.len(), data_va);
    for n in &need { w64(&mut o, 1); w64(&mut o, *n as u64); }
    if let Some(s) = so { w64(&mut o, 14); w64(&mut o, s as u64); }
    for (t, v) in [(5u64, str_at as u64), (6, sym_at as u64), (10, strs.len() as u64), (11, 24), (4, hash_at as u64), (0, 0)] { w64(&mut o, t); w64(&mut o, v); }
    o.extend(data);
    let rw_len = o.len() - data_va;
    align(&mut o, 8);
    // sections, only because the linker insists on them
    let shstr_at = o.len();
    let shs = b"\0.dynstr\0.dynamic\0.shstrtab\0";
    o.extend(shs);
    align(&mut o, 8);
    let sh_at = o.len();
    let sh = |o: &mut Vec<u8>, name: u32, ty: u32, flags: u64, at: u64, size: u64, link: u32, ent: u64| { w32(o, name); w32(o, ty); w64(o, flags); w64(o, at); w64(o, at); w64(o, size); w32(o, link); w32(o, 0); w64(o, 8); w64(o, ent); };
    sh(&mut o, 0, 0, 0, 0, 0, 0, 0);
    sh(&mut o, 1, 3, 2, str_at as u64, strs.len() as u64, 0, 0);
    sh(&mut o, 9, 6, 3, dyn_at as u64, dyn_len as u64, 1, 16);
    sh(&mut o, 18, 3, 0, shstr_at as u64, shs.len() as u64, 0, 0);
    // headers
    let mut h = vec![0x7f, b'E', b'L', b'F', 2, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    w16(&mut h, 3); w16(&mut h, 183); w32(&mut h, 1); w64(&mut h, text_at as u64); w64(&mut h, 64); w64(&mut h, sh_at as u64); w32(&mut h, 0);
    w16(&mut h, 64); w16(&mut h, 56); w16(&mut h, nph as u16); w16(&mut h, 64); w16(&mut h, 4); w16(&mut h, 3);
    let ph = |h: &mut Vec<u8>, ty: u32, fl: u32, at: u64, fsz: u64, msz: u64, al: u64| { w32(h, ty); w32(h, fl); w64(h, at); w64(h, at); w64(h, at); w64(h, fsz); w64(h, msz); w64(h, al); };
    if let Some(i) = interp { ph(&mut h, 6, 4, 64, nph as u64 * 56, nph as u64 * 56, 8); ph(&mut h, 3, 4, interp_at as u64, i.len() as u64 + 1, i.len() as u64 + 1, 1); }
    ph(&mut h, 1, 5, 0, rx_len as u64, rx_len as u64, 4096);
    ph(&mut h, 1, 6, data_va as u64, rw_len as u64, rw_len as u64, 4096);
    ph(&mut h, 2, 6, dyn_at as u64, dyn_len as u64, dyn_len as u64, 8);
    ph(&mut h, 0x6474_e551, 6, 0, 0, 0, 16);
    o[..h.len()].copy_from_slice(&h);
    o
}
