//! Windows shortcuts (`.lnk`): what they open.

use crate::hive::utf16;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shortcut {
    /// `C:\...` or with variables (`%ProgramFiles%\...`).
    pub target: String,
    pub arguments: String,
    pub icon: String,
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?) as usize)
}

fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?) as usize)
}

fn narrow(b: &[u8]) -> String {
    b.iter().take_while(|c| **c != 0).map(|&c| c as char).collect()
}

fn wide(b: &[u8]) -> String {
    utf16(b).split('\0').next().unwrap_or_default().to_string()
}

/// The place of the file, from the part that also knows the disk it was on.
fn local_path(info: &[u8]) -> Option<String> {
    const ON_A_DISK: usize = 1;
    if u32_at(info, 8)? & ON_A_DISK == 0 {
        return None;
    }
    let part = |narrow_at: usize, wide_at: usize| {
        if u32_at(info, 4)? >= 0x24 {
            info.get(u32_at(info, wide_at)?..).map(wide)
        } else {
            info.get(u32_at(info, narrow_at)?..).map(narrow)
        }
    };
    let base = part(16, 28)?;
    let rest = part(24, 32).unwrap_or_default();
    let between = if rest.is_empty() || base.ends_with('\\') { "" } else { "\\" };
    Some(format!("{base}{between}{rest}")).filter(|p| !p.is_empty())
}

pub fn read(b: &[u8]) -> Option<Shortcut> {
    const SIZE_OF_START: usize = 76;
    if u32_at(b, 0)? != SIZE_OF_START {
        return None;
    }
    let flags = u32_at(b, 20)?;
    let has = |bit: u32| flags & (1 << bit) != 0;
    let mut at = SIZE_OF_START;
    if has(0) {
        at += 2 + u16_at(b, at)?;
    }
    let mut found = Shortcut::default();
    if has(1) {
        let size = u32_at(b, at)?;
        found.target = b.get(at..at.checked_add(size)?).and_then(local_path).unwrap_or_default();
        at += size;
    }
    // Name, relative path, folder to start in, arguments, picture: in this order, each only if there is one.
    for (n, bit) in (2..7).enumerate() {
        if !has(bit) {
            continue;
        }
        let bytes = u16_at(b, at)? * if has(7) { 2 } else { 1 };
        let raw = b.get(at + 2..(at + 2).checked_add(bytes)?)?;
        let text = if has(7) { utf16(raw) } else { narrow(raw) };
        at += 2 + bytes;
        match n {
            3 => found.arguments = text,
            4 => found.icon = text,
            _ => {}
        }
    }
    // Further blocks. One keeps the target with its variables.
    const WITH_VARIABLES: usize = 0xA000_0001;
    while let Some(size) = u32_at(b, at).filter(|s| *s >= 8) {
        if u32_at(b, at + 4)? == WITH_VARIABLES && found.target.is_empty() {
            found.target = b.get(at + 8 + 260..at + 8 + 260 + 520).map(wide).unwrap_or_default();
        }
        at = at.checked_add(size)?;
    }
    (!found.target.is_empty()).then_some(found)
}

/// Makes a shortcut for the tests, as Windows does it.
#[cfg(test)]
pub fn made(target: &str, arguments: &str) -> Vec<u8> {
    let w = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<u8>>();
    let mut b = vec![0u8; 76];
    b[0] = 76;
    b[20] = 0b1000_0010 | if arguments.is_empty() { 0 } else { 0b10_0000 };
    let path: Vec<u8> = target.bytes().chain([0, 0]).collect();
    let mut info = Vec::new();
    for n in [28 + path.len() as u32, 28, 1, 0, 28, 0, 28 + path.len() as u32 - 1] {
        info.extend(n.to_le_bytes());
    }
    info.extend(path);
    b.extend(info);
    if !arguments.is_empty() {
        b.extend((arguments.encode_utf16().count() as u16).to_le_bytes());
        b.extend(w(arguments));
    }
    b.extend([0; 4]);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_target_and_arguments() {
        let s = read(&made(r"C:\Program Files\X\x.exe", "--new")).unwrap();
        assert_eq!((s.target.as_str(), s.arguments.as_str()), (r"C:\Program Files\X\x.exe", "--new"));
        let bytes = made(r"C:\a.exe", "");
        assert_eq!(read(&bytes).unwrap().target, r"C:\a.exe");
        (0..bytes.len()).for_each(|n| drop(read(&bytes[..n])));
        assert_eq!(read(b"no shortcut"), None);
    }
}
