//! Blocks of ETC1, ETC2 and EAC: four by four pixels in 8 or 16 bytes.
const MOD: [[i32; 2]; 8] = [[2, 8], [5, 17], [9, 29], [13, 42], [18, 60], [24, 80], [33, 106], [47, 183]];
const DIST: [i32; 8] = [3, 6, 11, 16, 23, 32, 41, 64];
const EAC: [[i32; 8]; 16] = [[-3, -6, -9, -15, 2, 5, 8, 14], [-3, -7, -10, -13, 2, 6, 9, 12], [-2, -5, -8, -13, 1, 4, 7, 12], [-2, -4, -6, -13, 1, 3, 5, 12], [-3, -6, -8, -12, 2, 5, 7, 11], [-3, -7, -9, -11, 2, 6, 8, 10], [-4, -7, -8, -11, 3, 6, 7, 10], [-3, -5, -8, -11, 2, 4, 7, 10], [-2, -6, -8, -10, 1, 5, 7, 9], [-2, -5, -8, -10, 1, 4, 7, 9], [-2, -4, -8, -10, 1, 3, 7, 9], [-2, -5, -7, -10, 1, 4, 6, 9], [-3, -4, -7, -10, 2, 3, 6, 9], [-1, -2, -3, -10, 0, 1, 2, 9], [-4, -6, -8, -9, 3, 5, 7, 8], [-3, -5, -7, -9, 2, 4, 6, 8]];

fn px(c: [i32; 3], d: i32) -> u32 { let f = |v: i32| (v + d).clamp(0, 255) as u32; f(c[0]) | f(c[1]) << 8 | f(c[2]) << 16 | 0xff00_0000 }
/// Colours; `punch`: a block says whether some of its pixels are clear. Rows of four, RGBA.
pub fn colour(b: &[u8], punch: bool, out: &mut [u32; 16]) {
    let hi = u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as i32;
    let lo = u32::from_be_bytes([b[4], b[5], b[6], b[7]]);
    let g = |s: u32, n: u32| hi >> s & ((1 << n) - 1);
    let diff = g(1, 1) != 0;
    // this bit means something else in blocks with clear pixels
    let clear = punch && !diff;
    // number of the pixel in the order of the block: columns first
    let ix = |k: usize| (lo >> (16 + k) & 1) << 1 | lo >> k & 1;
    let at = |k: usize| (k & 3) * 4 + (k >> 2);
    let four = |v: i32| v * 17;
    let five = |v: i32| v << 3 | v >> 2;
    let (mut a, mut c) = ([0i32; 3], [0i32; 3]);
    if !punch && !diff { for k in 0..3 { let s = 28 - k as u32 * 8; a[k] = four(g(s, 4)); c[k] = four(g(s - 4, 4)); } } else {
        let mut bad = 3;
        for k in 0..3 { let s = 27 - k as u32 * 8; let x = g(s, 5); let d = g(s - 3, 3); let y = x + if d > 3 { d - 8 } else { d }; if !(0..32).contains(&y) && bad == 3 { bad = k; } a[k] = five(x); c[k] = five(y & 31); }
        match bad {
            0 | 1 => {
                // four colours, some apart from others: T and H
                let p;
                if bad == 0 {
                    let r1 = g(27, 2) << 2 | g(24, 2);
                    let (x, y) = ([r1, g(20, 4), g(16, 4)].map(four), [g(12, 4), g(8, 4), g(4, 4)].map(four));
                    let d = DIST[(g(2, 2) << 1 | g(0, 1)) as usize];
                    p = [px(x, 0), px(y, d), px(y, 0), px(y, -d)];
                } else {
                    let x = [g(27, 4), g(24, 3) << 1 | g(20, 1), g(19, 1) << 3 | g(15, 3)];
                    let y = [g(11, 4), g(7, 4), g(3, 4)];
                    let v = |c: [i32; 3]| c[0] << 8 | c[1] << 4 | c[2];
                    let d = DIST[(g(2, 1) << 2 | g(0, 1) << 1 | (v(x) >= v(y)) as i32) as usize];
                    let (x, y) = (x.map(four), y.map(four));
                    p = [px(x, d), px(x, -d), px(y, d), px(y, -d)];
                }
                for k in 0..16 { let i = ix(k); out[at(k)] = if clear && i == 2 { 0 } else { p[i as usize] }; }
                return;
            }
            2 => {
                // colours at three corners, straight in between
                let (six, seven) = (|v: i32| v << 2 | v >> 4, |v: i32| v << 1 | v >> 6);
                let l = lo as i32;
                let o = [six(g(25, 6)), seven(g(24, 1) << 6 | g(17, 6)), six(g(16, 1) << 5 | g(11, 2) << 3 | g(7, 3))];
                let h = [six(g(2, 5) << 1 | g(0, 1)), seven(l >> 25 & 127), six(l >> 19 & 63)];
                let v = [six(l >> 13 & 63), seven(l >> 6 & 127), six(l & 63)];
                for y in 0..4 { for x in 0..4 { let f = |k: usize| (x * (h[k] - o[k]) + y * (v[k] - o[k]) + 4 * o[k] + 2) >> 2; out[(y * 4 + x) as usize] = px([f(0), f(1), f(2)], 0); } }
                return;
            }
            _ => {}
        }
    }
    let flip = g(0, 1) != 0;
    let (t1, t2) = (MOD[g(5, 3) as usize], MOD[g(2, 3) as usize]);
    for k in 0..16 {
        let (x, y) = (k >> 2, k & 3);
        let second = if flip { y > 1 } else { x > 1 };
        let (c, t) = if second { (c, t2) } else { (a, t1) };
        let i = ix(k);
        out[at(k)] = if clear { match i { 2 => 0, 0 => px(c, 0), 1 => px(c, t[1]), _ => px(c, -t[1]) } } else { px(c, match i { 0 => t[0], 1 => t[1], 2 => -t[0], _ => -t[1] }) };
    }
}
/// The alpha of a block, put on top of its colours
pub fn alpha(b: &[u8], out: &mut [u32; 16]) {
    let v = u64::from_be_bytes(b[..8].try_into().unwrap());
    let (base, m, t) = ((v >> 56) as i32, (v >> 52 & 15) as i32, &EAC[(v >> 48 & 15) as usize]);
    for k in 0..16 { let i = (v >> (45 - k * 3) & 7) as usize; let a = (base + t[i] * m).clamp(0, 255) as u32; let o = &mut out[(k & 3) * 4 + (k >> 2)]; *o = *o & 0xff_ffff | a << 24; }
}
/// One channel with eleven bits, between 0 and 1 or -1 and 1
pub fn eleven(b: &[u8], signed: bool, out: &mut [f32; 16]) {
    let v = u64::from_be_bytes(b[..8].try_into().unwrap());
    let (m, t) = ((v >> 52 & 15) as i32, &EAC[(v >> 48 & 15) as usize]);
    let base = if signed { ((v >> 56) as u8 as i8 as i32).max(-127) * 8 } else { (v >> 56) as i32 * 8 + 4 };
    for k in 0..16 {
        let i = (v >> (45 - k * 3) & 7) as usize;
        let x = base + if m == 0 { t[i] } else { t[i] * m * 8 };
        out[(k & 3) * 4 + (k >> 2)] = if signed { x.clamp(-1023, 1023) as f32 / 1023. } else { x.clamp(0, 2047) as f32 / 2047. };
    }
}
