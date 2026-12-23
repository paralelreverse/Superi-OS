//! Pure-Rust Android Binary XML (AXML) parser supporting UTF-8 & UTF-16LE string
//! pools, resource maps, `<manifest>`, `<uses-sdk>`, `<uses-permission>`,
//! `<uses-feature>`, `<application>`, and `<activity>` elements.

use crate::AtlError;
use serde::{Deserialize, Serialize};

const RES_STRING_POOL_TYPE: u16 = 0x0001;
const RES_XML_TYPE: u16 = 0x0003;
const RES_XML_START_ELEMENT_TYPE: u16 = 0x0102;
const RES_XML_END_ELEMENT_TYPE: u16 = 0x0103;
const RES_XML_RESOURCE_MAP_TYPE: u16 = 0x0180;
const UTF8_FLAG: u32 = 0x0100;

const TYPE_STRING: u8 = 0x03;
const TYPE_INT_DEC: u8 = 0x10;
const TYPE_INT_HEX: u8 = 0x11;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApkManifest {
    pub package_name: String,
    pub version_name: Option<String>,
    pub version_code: Option<u32>,
    pub min_sdk: Option<u32>,
    pub target_sdk: Option<u32>,
    pub application_label: Option<String>,
    pub uses_permissions: Vec<String>,
    pub uses_features: Vec<String>,
    pub activities: Vec<String>,
}

fn read_u16(b: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(off..off + 2)?.try_into().ok()?))
}

fn read_u32(b: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(off..off + 4)?.try_into().ok()?))
}

/// Validates a reverse-DNS Android package identifier against traversal or injection.
pub fn validate_package_id(pkg: &str) -> Result<(), AtlError> {
    if pkg.is_empty() || pkg.len() > 200 || !pkg.contains('.') || pkg.contains("..") {
        return Err(AtlError::InvalidPackageId(pkg.to_string()));
    }
    for seg in pkg.split('.') {
        if seg.is_empty()
            || !seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_')
        {
            return Err(AtlError::InvalidPackageId(pkg.to_string()));
        }
    }
    Ok(())
}

fn parse_string_pool(chunk: &[u8]) -> Result<Vec<String>, AtlError> {
    if chunk.len() < 28 {
        return Err(AtlError::InvalidAxml("string pool header too short".into()));
    }
    let string_count = read_u32(chunk, 8).unwrap_or(0) as usize;
    let flags = read_u32(chunk, 16).unwrap_or(0);
    let strings_start = read_u32(chunk, 20).unwrap_or(0) as usize;
    let is_utf8 = (flags & UTF8_FLAG) != 0;

    let mut out = Vec::with_capacity(string_count);
    for i in 0..string_count {
        let rel = read_u32(chunk, 28 + i * 4)
            .ok_or_else(|| AtlError::InvalidAxml("truncated string offset table".into()))?
            as usize;
        let mut pos = strings_start + rel;
        if is_utf8 {
            // UTF-8 string pool: char_len (1-2 bytes), byte_len (1-2 bytes), bytes, NUL
            let b0 = *chunk
                .get(pos)
                .ok_or_else(|| AtlError::InvalidAxml("truncated utf8 char len".into()))?;
            pos += if (b0 & 0x80) != 0 { 2 } else { 1 };
            let l0 = *chunk
                .get(pos)
                .ok_or_else(|| AtlError::InvalidAxml("truncated utf8 byte len".into()))?;
            let byte_len = if (l0 & 0x80) != 0 {
                let l1 = *chunk
                    .get(pos + 1)
                    .ok_or_else(|| AtlError::InvalidAxml("truncated utf8 byte len2".into()))?;
                pos += 2;
                (((l0 & 0x7f) as usize) << 8) | (l1 as usize)
            } else {
                pos += 1;
                l0 as usize
            };
            let slice = chunk
                .get(pos..pos + byte_len)
                .ok_or_else(|| AtlError::InvalidAxml("truncated utf8 string bytes".into()))?;
            out.push(String::from_utf8_lossy(slice).to_string());
        } else {
            // UTF-16LE string pool: u16 code unit count (or 2-word extended len), UTF-16 units
            let u0 = read_u16(chunk, pos)
                .ok_or_else(|| AtlError::InvalidAxml("truncated utf16 len".into()))?;
            let len = if (u0 & 0x8000) != 0 {
                let u1 = read_u16(chunk, pos + 2)
                    .ok_or_else(|| AtlError::InvalidAxml("truncated utf16 ext len".into()))?;
                pos += 4;
                (((u0 & 0x7fff) as usize) << 16) | (u1 as usize)
            } else {
                pos += 2;
                u0 as usize
            };
            let mut units = Vec::with_capacity(len);
            for j in 0..len {
                let cu = read_u16(chunk, pos + j * 2)
                    .ok_or_else(|| AtlError::InvalidAxml("truncated utf16 units".into()))?;
                units.push(cu);
            }
            out.push(String::from_utf16_lossy(&units));
        }
    }
    Ok(out)
}

fn pool_str(pool: &[String], idx: u32) -> Option<&str> {
    if idx == u32::MAX {
        return None;
    }
    pool.get(idx as usize).map(String::as_str)
}

/// Parses binary `AndroidManifest.xml` (AXML) into a structured `ApkManifest`.
pub fn parse_binary_manifest(data: &[u8]) -> Result<ApkManifest, AtlError> {
    if data.len() < 8 {
        return Err(AtlError::InvalidAxml("manifest too short".into()));
    }
    let root_type = read_u16(data, 0).unwrap_or(0);
    if root_type != RES_XML_TYPE {
        return Err(AtlError::InvalidAxml(format!(
            "expected RES_XML_TYPE (0x0003), got 0x{root_type:04x}"
        )));
    }
    let root_header = read_u16(data, 2).unwrap_or(8) as usize;
    let total_size = (read_u32(data, 4).unwrap_or(data.len() as u32) as usize).min(data.len());

    let mut string_pool: Vec<String> = Vec::new();
    let mut manifest = ApkManifest::default();
    let mut pos = root_header;

    while pos + 8 <= total_size {
        let chunk_type = read_u16(data, pos).unwrap_or(0);
        let chunk_header_size = read_u16(data, pos + 2).unwrap_or(0) as usize;
        let chunk_size = read_u32(data, pos + 4).unwrap_or(0) as usize;
        if chunk_size < 8 || pos + chunk_size > total_size {
            break;
        }
        let chunk = &data[pos..pos + chunk_size];

        match chunk_type {
            RES_STRING_POOL_TYPE => {
                string_pool = parse_string_pool(chunk)?;
            }
            RES_XML_RESOURCE_MAP_TYPE | RES_XML_END_ELEMENT_TYPE => {}
            RES_XML_START_ELEMENT_TYPE => {
                if chunk.len() < chunk_header_size + 20 {
                    break;
                }
                let ext = &chunk[chunk_header_size..];
                let elem_name_idx = read_u32(ext, 4).unwrap_or(u32::MAX);
                let attr_start = read_u16(ext, 8).unwrap_or(20) as usize;
                let attr_size = read_u16(ext, 10).unwrap_or(20) as usize;
                let attr_count = read_u16(ext, 12).unwrap_or(0) as usize;
                let elem_name = pool_str(&string_pool, elem_name_idx).unwrap_or("");

                let mut attrs: Vec<(&str, Option<String>, Option<u32>)> = Vec::new();
                for i in 0..attr_count {
                    let a_off = attr_start + i * attr_size;
                    if a_off + 20 > ext.len() {
                        break;
                    }
                    let name_idx = read_u32(ext, a_off + 4).unwrap_or(u32::MAX);
                    let raw_val_idx = read_u32(ext, a_off + 8).unwrap_or(u32::MAX);
                    let data_type = ext[a_off + 15];
                    let typed_data = read_u32(ext, a_off + 16).unwrap_or(0);
                    let name = pool_str(&string_pool, name_idx).unwrap_or("");

                    let str_val = pool_str(&string_pool, raw_val_idx)
                        .map(str::to_string)
                        .or_else(|| {
                            if data_type == TYPE_STRING {
                                pool_str(&string_pool, typed_data).map(str::to_string)
                            } else {
                                None
                            }
                        });
                    let int_val = if data_type == TYPE_INT_DEC || data_type == TYPE_INT_HEX {
                        Some(typed_data)
                    } else {
                        None
                    };
                    attrs.push((name, str_val, int_val));
                }

                match elem_name {
                    "manifest" => {
                        for (n, s, i) in attrs {
                            match n {
                                "package" => {
                                    if let Some(v) = s {
                                        manifest.package_name = v;
                                    }
                                }
                                "versionName" => manifest.version_name = s,
                                "versionCode" => manifest.version_code = i,
                                _ => {}
                            }
                        }
                    }
                    "uses-sdk" => {
                        for (n, _, i) in attrs {
                            match n {
                                "minSdkVersion" => manifest.min_sdk = i,
                                "targetSdkVersion" => manifest.target_sdk = i,
                                _ => {}
                            }
                        }
                    }
                    "uses-permission" | "uses-permission-sdk-23" => {
                        for (n, s, _) in attrs {
                            if n == "name" {
                                if let Some(v) = s {
                                    if !manifest.uses_permissions.contains(&v) {
                                        manifest.uses_permissions.push(v);
                                    }
                                }
                            }
                        }
                    }
                    "uses-feature" => {
                        for (n, s, _) in attrs {
                            if n == "name" {
                                if let Some(v) = s {
                                    if !manifest.uses_features.contains(&v) {
                                        manifest.uses_features.push(v);
                                    }
                                }
                            }
                        }
                    }
                    "application" => {
                        for (n, s, _) in attrs {
                            if n == "label" && s.is_some() {
                                manifest.application_label = s;
                            }
                        }
                    }
                    "activity" => {
                        for (n, s, _) in attrs {
                            if n == "name" {
                                if let Some(v) = s {
                                    manifest.activities.push(v);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }

        pos += chunk_size;
    }

    if !manifest.package_name.is_empty() {
        validate_package_id(&manifest.package_name)?;
    }

    Ok(manifest)
}

#[cfg(test)]
pub(crate) mod test_axml_builder {
    use super::*;

    fn encode_string_pool(strings: &[&str], utf8: bool) -> Vec<u8> {
        let mut offsets = Vec::new();
        let mut data = Vec::new();
        for s in strings {
            offsets.push(data.len() as u32);
            if utf8 {
                let bytes = s.as_bytes();
                data.push(bytes.len() as u8);
                data.push(bytes.len() as u8);
                data.extend_from_slice(bytes);
                data.push(0);
            } else {
                let units: Vec<u16> = s.encode_utf16().collect();
                data.extend_from_slice(&(units.len() as u16).to_le_bytes());
                for u in units {
                    data.extend_from_slice(&u.to_le_bytes());
                }
                data.extend_from_slice(&0u16.to_le_bytes());
            }
        }
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let strings_start = 28 + offsets.len() * 4;
        let total = strings_start + data.len();
        let mut chunk = Vec::with_capacity(total);
        chunk.extend_from_slice(&RES_STRING_POOL_TYPE.to_le_bytes());
        chunk.extend_from_slice(&28u16.to_le_bytes());
        chunk.extend_from_slice(&(total as u32).to_le_bytes());
        chunk.extend_from_slice(&(strings.len() as u32).to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes()); // styleCount
        chunk.extend_from_slice(&(if utf8 { UTF8_FLAG } else { 0 }).to_le_bytes());
        chunk.extend_from_slice(&(strings_start as u32).to_le_bytes());
        chunk.extend_from_slice(&0u32.to_le_bytes()); // stylesStart
        for off in offsets {
            chunk.extend_from_slice(&off.to_le_bytes());
        }
        chunk.extend_from_slice(&data);
        chunk
    }

    fn start_elem(name_idx: u32, attrs: &[(u32, u8, u32)]) -> Vec<u8> {
        let mut ext = Vec::new();
        ext.extend_from_slice(&u32::MAX.to_le_bytes()); // ns
        ext.extend_from_slice(&name_idx.to_le_bytes());
        ext.extend_from_slice(&20u16.to_le_bytes()); // attrStart
        ext.extend_from_slice(&20u16.to_le_bytes()); // attrSize
        ext.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
        ext.extend_from_slice(&0u16.to_le_bytes());
        ext.extend_from_slice(&0u16.to_le_bytes());
        ext.extend_from_slice(&0u16.to_le_bytes());
        for &(attr_name, ty, val) in attrs {
            ext.extend_from_slice(&u32::MAX.to_le_bytes());
            ext.extend_from_slice(&attr_name.to_le_bytes());
            ext.extend_from_slice(&(if ty == TYPE_STRING { val } else { u32::MAX }).to_le_bytes());
            ext.extend_from_slice(&8u16.to_le_bytes());
            ext.push(0);
            ext.push(ty);
            ext.extend_from_slice(&val.to_le_bytes());
        }
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&RES_XML_START_ELEMENT_TYPE.to_le_bytes());
        chunk.extend_from_slice(&16u16.to_le_bytes());
        chunk.extend_from_slice(&((16 + ext.len()) as u32).to_le_bytes());
        chunk.extend_from_slice(&1u32.to_le_bytes()); // line
        chunk.extend_from_slice(&u32::MAX.to_le_bytes()); // comment
        chunk.extend_from_slice(&ext);
        chunk
    }

    pub fn build_sample_manifest(utf8: bool) -> Vec<u8> {
        let pool_strs = [
            "manifest",                 // 0
            "package",                  // 1
            "org.example.notes",        // 2
            "versionName",              // 3
            "2.1.0",                    // 4
            "versionCode",              // 5
            "uses-sdk",                 // 6
            "minSdkVersion",            // 7
            "targetSdkVersion",         // 8
            "uses-permission",          // 9
            "name",                     // 10
            "android.permission.INTERNET", // 11
            "android.permission.CAMERA",   // 12
            "application",              // 13
            "label",                    // 14
            "Pocket Notes",             // 15
            "activity",                 // 16
            ".MainActivity",            // 17
        ];
        let mut body = encode_string_pool(&pool_strs, utf8);
        body.extend_from_slice(&start_elem(
            0,
            &[(1, TYPE_STRING, 2), (3, TYPE_STRING, 4), (5, TYPE_INT_DEC, 21)],
        ));
        body.extend_from_slice(&start_elem(
            6,
            &[(7, TYPE_INT_DEC, 26), (8, TYPE_INT_DEC, 34)],
        ));
        body.extend_from_slice(&start_elem(9, &[(10, TYPE_STRING, 11)]));
        body.extend_from_slice(&start_elem(9, &[(10, TYPE_STRING, 12)]));
        body.extend_from_slice(&start_elem(13, &[(14, TYPE_STRING, 15)]));
        body.extend_from_slice(&start_elem(16, &[(10, TYPE_STRING, 17)]));

        let mut doc = Vec::new();
        doc.extend_from_slice(&RES_XML_TYPE.to_le_bytes());
        doc.extend_from_slice(&8u16.to_le_bytes());
        doc.extend_from_slice(&((8 + body.len()) as u32).to_le_bytes());
        doc.extend_from_slice(&body);
        doc
    }
}

#[cfg(test)]
mod tests {
    use super::test_axml_builder::build_sample_manifest;
    use super::*;

    #[test]
    fn parses_utf8_and_utf16_axml_manifests() {
        for utf8 in [true, false] {
            let bytes = build_sample_manifest(utf8);
            let m = parse_binary_manifest(&bytes).unwrap();
            assert_eq!(m.package_name, "org.example.notes");
            assert_eq!(m.version_name.as_deref(), Some("2.1.0"));
            assert_eq!(m.version_code, Some(21));
            assert_eq!(m.min_sdk, Some(26));
            assert_eq!(m.target_sdk, Some(34));
            assert_eq!(m.application_label.as_deref(), Some("Pocket Notes"));
            assert_eq!(
                m.uses_permissions,
                vec!["android.permission.INTERNET", "android.permission.CAMERA"]
            );
            assert_eq!(m.activities, vec![".MainActivity"]);
        }
    }

    #[test]
    fn rejects_unsafe_package_ids() {
        assert!(validate_package_id("../evil").is_err());
        assert!(validate_package_id("org.example..app").is_err());
        assert!(validate_package_id("noperiod").is_err());
        assert!(validate_package_id("org.valid_app.v2").is_ok());
    }
}
