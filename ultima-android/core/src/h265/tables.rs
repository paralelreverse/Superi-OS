//! Numbers from the specification (ITU-T H.265).

/// Where the contexts of each syntax element start
pub const SAO_MERGE: usize = 0;
pub const SAO_TYPE: usize = 1;
pub const SPLIT_CU: usize = 2;
pub const BYPASS: usize = 5;
pub const SKIP_FLAG: usize = 6;
pub const PRED_MODE: usize = 9;
pub const PART_MODE: usize = 10;
pub const PREV_INTRA: usize = 14;
pub const CHROMA_MODE: usize = 15;
pub const MERGE_FLAG: usize = 16;
pub const MERGE_IDX: usize = 17;
pub const INTER_IDC: usize = 18;
pub const REF_IDX: usize = 23;
pub const MVP: usize = 25;
pub const ROOT_CBF: usize = 26;
pub const MVD0: usize = 27;
pub const MVD1: usize = 28;
pub const SPLIT_TU: usize = 29;
pub const CBF_LUMA: usize = 32;
pub const CBF_CHROMA: usize = 34;
pub const TSKIP: usize = 39;
pub const QP_DELTA: usize = 41;
pub const LAST_X: usize = 43;
pub const LAST_Y: usize = 61;
pub const CSBF: usize = 79;
pub const SIG: usize = 83;
pub const G1: usize = 125;
pub const G2: usize = 149;
pub const CONTEXTS: usize = 155;
/// First values of the contexts, in the order above: I, P and B slices
pub static INIT: [[u8; CONTEXTS]; 3] = [
    [153, 200, 139, 141, 157, 154, 154, 154, 154, 154, 184, 154, 154, 154, 184, 63, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 154, 153, 138, 138, 111, 141, 94, 138, 182, 154, 154, 139, 139, 154, 154,
        110, 110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143, 127, 111, 79, 108, 123, 63, 110, 110, 124, 125, 140, 153, 125, 127, 140, 109, 111, 143, 127, 111, 79, 108, 123, 63, 91, 171, 134, 141,
        111, 111, 125, 110, 110, 94, 124, 108, 124, 107, 125, 141, 179, 153, 125, 107, 125, 141, 179, 153, 125, 107, 125, 141, 179, 153, 125, 140, 139, 182, 182, 152, 136, 152, 136, 153, 136, 139, 111, 136, 139, 111,
        140, 92, 137, 138, 140, 152, 138, 139, 153, 74, 149, 92, 139, 107, 122, 152, 140, 179, 166, 182, 140, 227, 122, 197, 138, 153, 136, 167, 152, 152],
    [153, 185, 107, 139, 126, 154, 197, 185, 201, 149, 154, 139, 154, 154, 154, 152, 110, 122, 95, 79, 63, 31, 31, 153, 153, 168, 79, 140, 198, 124, 138, 94, 153, 111, 149, 107, 167, 154, 154, 139, 139, 154, 154,
        125, 110, 94, 110, 95, 79, 125, 111, 110, 78, 110, 111, 111, 95, 94, 108, 123, 108, 125, 110, 94, 110, 95, 79, 125, 111, 110, 78, 110, 111, 111, 95, 94, 108, 123, 108, 121, 140, 61, 154,
        155, 154, 139, 153, 139, 123, 123, 63, 153, 166, 183, 140, 136, 153, 154, 166, 183, 140, 136, 153, 154, 166, 183, 140, 136, 153, 154, 170, 153, 123, 123, 107, 121, 107, 121, 167, 151, 183, 140, 151, 183, 140,
        154, 196, 196, 167, 154, 152, 167, 182, 182, 134, 149, 136, 153, 121, 136, 137, 169, 194, 166, 167, 154, 167, 137, 182, 107, 167, 91, 122, 107, 167],
    [153, 160, 107, 139, 126, 154, 197, 185, 201, 134, 154, 139, 154, 154, 183, 152, 154, 137, 95, 79, 63, 31, 31, 153, 153, 168, 79, 169, 198, 224, 167, 122, 153, 111, 149, 92, 167, 154, 154, 139, 139, 154, 154,
        125, 110, 124, 110, 95, 94, 125, 111, 111, 79, 125, 126, 111, 111, 79, 108, 123, 93, 125, 110, 124, 110, 95, 94, 125, 111, 111, 79, 125, 126, 111, 111, 79, 108, 123, 93, 121, 140, 61, 154,
        170, 154, 139, 153, 139, 123, 123, 63, 124, 166, 183, 140, 136, 153, 154, 166, 183, 140, 136, 153, 154, 166, 183, 140, 136, 153, 154, 170, 153, 138, 138, 122, 121, 122, 121, 167, 151, 183, 140, 151, 183, 140,
        154, 196, 167, 167, 154, 152, 167, 182, 182, 134, 149, 136, 153, 121, 136, 122, 169, 208, 166, 167, 154, 152, 167, 182, 107, 167, 91, 107, 107, 167],
];

/// Order of the coefficients in a square: (x, y), diagonal, line by line, column by column
const fn diagonal<const N: usize>(n: usize) -> [(u8, u8); N] {
    let mut t = [(0, 0); N];
    let (mut i, mut x, mut y) = (0, 0i32, 0i32);
    while i < N {
        while y >= 0 { if x < n as i32 && y < n as i32 { t[i] = (x as u8, y as u8); i += 1; } y -= 1; x += 1; }
        y = x;
        x = 0;
    }
    t
}
const fn lines<const N: usize>(n: usize, turned: bool) -> [(u8, u8); N] { let mut t = [(0, 0); N]; let mut i = 0; while i < N { let (a, b) = ((i % n) as u8, (i / n) as u8); t[i] = if turned { (b, a) } else { (a, b) }; i += 1; } t }
pub static DIAG2: [(u8, u8); 4] = diagonal(2);
pub static DIAG4: [(u8, u8); 16] = diagonal(4);
pub static DIAG8: [(u8, u8); 64] = diagonal(8);
/// Inside a 4x4 square, for the three orders
pub static INNER: [[(u8, u8); 16]; 3] = [diagonal(4), lines(4, false), lines(4, true)];
/// Which squares of an 8x8 block follow each other in the orders 1 and 2
pub static OUTER2: [[(u8, u8); 4]; 3] = [diagonal(2), lines(2, false), lines(2, true)];
/// Contexts of sig_coeff_flag in a 4x4 square, by what the squares to the right and below have: nothing, the right one, the lower one, both (9.3.4.2.5)
pub static SIG_AT: [[u8; 16]; 4] = {
    const fn by(n: usize, one: usize) -> u8 { if n == 0 { 2 } else if n < one { 1 } else { 0 } }
    let mut t = [[2; 16]; 4];
    let mut i = 0;
    while i < 16 { let (x, y) = (i & 3, i >> 2); t[0][i] = by(x + y, 3); t[1][i] = by(y, 2); t[2][i] = by(x, 2); i += 1; }
    t
};
/// The same in a block that is no larger than that: ctxIdxMap (table 9-50)
pub static SIG_4X4: [u8; 16] = [0, 1, 4, 5, 2, 3, 4, 5, 6, 6, 8, 8, 7, 7, 8, 8];

pub static STEP: [i32; 6] = [40, 45, 51, 57, 64, 72];
/// The quantiser of chroma from that of luma with its offset
pub fn chroma_qp(q: i32) -> i32 { match q { ..=29 => q, 30..=43 => [29, 30, 31, 32, 33, 33, 34, 34, 35, 35, 36, 36, 37, 37][q as usize - 30], _ => q - 6 } }

pub static LIST_INTRA: [u8; 64] = [16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18, 17, 18, 18, 17, 18, 21, 19, 20, 21, 20, 19, 21, 24, 22, 22, 24, 24, 22, 22, 24, 25, 25, 27, 30, 27, 25, 25, 29, 31, 35, 35, 31, 29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115];
pub static LIST_INTER: [u8; 64] = [16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 20, 20, 20, 20, 20, 20, 20, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 28, 28, 28, 28, 28, 28, 33, 33, 33, 33, 33, 41, 41, 41, 41, 54, 54, 54, 71, 71, 91];

/// First 16 columns of the 32x32 transform; the others mirror them (odd rows with the sign turned)
pub static DCT: [[i16; 16]; 32] = {
    // c[k] = the entry of row k in column 0; every other entry is one of them with a sign: cos((2x + 1) k pi / 64)
    const C: [i16; 32] = [64, 90, 90, 90, 89, 88, 87, 85, 83, 82, 80, 78, 75, 73, 70, 67, 64, 61, 57, 54, 50, 46, 43, 38, 36, 31, 25, 22, 18, 13, 9, 4];
    let mut t = [[0; 16]; 32];
    let mut k = 0;
    while k < 32 {
        let mut x = 0;
        while x < 16 {
            // the angle in units of pi / 64, brought into the first quarter
            let a = (2 * x + 1) * k % 128;
            let a = if a > 64 { 128 - a } else { a };
            t[k][x] = if k == 0 { 64 } else if a > 32 { -C[64 - a] } else if a == 32 { 0 } else { C[a] };
            x += 1;
        }
        k += 1;
    }
    t
};

/// Directions of the modes 2 to 34, and what turns the side into the main edge for 11 to 25
pub static ANGLE: [i32; 35] = [0, 0, 32, 26, 21, 17, 13, 9, 5, 2, 0, -2, -5, -9, -13, -17, -21, -26, -32, -26, -21, -17, -13, -9, -5, -2, 0, 2, 5, 9, 13, 17, 21, 26, 32];
pub static INVERSE: [i32; 15] = [-4096, -1638, -910, -630, -482, -390, -315, -256, -315, -390, -482, -630, -910, -1638, -4096];

pub static LUMA: [[i16; 8]; 4] = [[0, 0, 0, 64, 0, 0, 0, 0], [-1, 4, -10, 58, 17, -5, 1, 0], [-1, 4, -11, 40, 40, -11, 4, -1], [0, 1, -5, 17, 58, -10, 4, -1]];
pub static CHROMA: [[i16; 4]; 8] = [[0, 64, 0, 0], [-2, 58, 10, -2], [-4, 54, 16, -2], [-6, 46, 28, -4], [-4, 36, 36, -4], [-4, 28, 46, -6], [-2, 16, 54, -4], [-2, 10, 58, -2]];

pub static TC: [u8; 54] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11, 13, 14, 16, 18, 20, 22, 24];
pub static BETA: [u8; 52] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46, 48, 50, 52, 54, 56, 58, 60, 62, 64];
