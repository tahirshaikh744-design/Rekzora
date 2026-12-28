//! Minimal EBML/WebM structural validator (1:1 port of `lib/webm-check.js`).
//! Verifies EBML header, `webm`/`matroska` doctype, Segment, and at least one Cluster.

pub const ID_EBML: u32 = 0x1a45_dfa3;
pub const ID_SEGMENT: u32 = 0x1853_8067;
pub const ID_CLUSTER: u32 = 0x1f43_b675;
pub const ID_TRACKS: u32 = 0x1654_ae6b;
pub const ID_INFO: u32 = 0x1549_a966;

pub const DEFAULT_MAX_SCAN_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct WebmCheckResult {
    pub valid: bool,
    pub webm: bool,
    pub has_ebml: bool,
    pub has_cluster: bool,
    pub doctype: Option<String>,
    pub saw_info: bool,
    pub saw_tracks: bool,
    pub reason: String,
    pub cluster_bytes_offset: Option<usize>,
}

pub fn is_vint_all_ones(buf: &[u8], offset: usize, length: usize) -> bool {
    if length == 0 || offset + length > buf.len() {
        return false;
    }
    if buf[offset] != (0xff >> (length - 1)) {
        return false;
    }
    for i in 1..length {
        if buf[offset + i] != 0xff {
            return false;
        }
    }
    true
}

pub fn read_vint_id(buf: &[u8], offset: usize) -> Option<(u32, usize)> {
    if offset >= buf.len() {
        return None;
    }
    let first = buf[offset];
    if first == 0 {
        return None;
    }
    let mut bits_to_marker = 0usize;
    while bits_to_marker < 8 && ((first << bits_to_marker) & 0x80) == 0 {
        bits_to_marker += 1;
    }
    let len = bits_to_marker + 1;
    if len > 4 || offset + len > buf.len() {
        return None;
    }
    let mut raw = 0u32;
    for i in 0..len {
        raw = (raw << 8) | (buf[offset + i] as u32);
    }
    Some((raw, len))
}

pub fn read_vint_size(buf: &[u8], offset: usize) -> Option<(Option<usize>, usize, bool)> {
    if offset >= buf.len() {
        return None;
    }
    let first = buf[offset];
    if first == 0 {
        return None;
    }
    let mut bits_to_marker = 0usize;
    while bits_to_marker < 8 && ((first << bits_to_marker) & 0x80) == 0 {
        bits_to_marker += 1;
    }
    let len = bits_to_marker + 1;
    if len > 8 || offset + len > buf.len() {
        return None;
    }
    let mut data_val = 0u64;
    for i in 0..len {
        let b = buf[offset + i];
        let masked = if i == 0 { b & (0x7f >> (len - 1)) } else { b };
        data_val = (data_val << 8) | (masked as u64);
    }
    let unknown_size = len == 8 && is_vint_all_ones(buf, offset, len);
    Some((
        if unknown_size {
            None
        } else {
            usize::try_from(data_val).ok()
        },
        len,
        unknown_size,
    ))
}

#[derive(Debug, Clone)]
struct TopElement {
    id: u32,
    body_start: usize,
    body_len: usize,
    unknown_size: bool,
}

fn top_level_elements(buf: &[u8], max_scan_bytes: usize) -> Vec<TopElement> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    let limit = buf.len().min(max_scan_bytes);
    while pos < limit && out.len() < 1024 {
        let Some((id, id_len)) = read_vint_id(buf, pos) else {
            break;
        };
        let Some((size_val, size_len, unknown_size)) = read_vint_size(buf, pos + id_len) else {
            break;
        };
        let body_start = pos + id_len + size_len;
        let body_len = if unknown_size {
            buf.len().saturating_sub(body_start)
        } else {
            size_val.unwrap_or(0)
        };
        out.push(TopElement {
            id,
            body_start,
            body_len,
            unknown_size,
        });
        if unknown_size {
            break;
        }
        let step = body_len.min(buf.len().saturating_sub(body_start));
        pos = body_start + step;
        if body_len == 0 {
            pos += 1;
        }
    }
    out
}

pub fn check_webm(buf: &[u8]) -> WebmCheckResult {
    let mut res = WebmCheckResult {
        valid: false,
        webm: false,
        has_ebml: false,
        has_cluster: false,
        doctype: None,
        saw_info: false,
        saw_tracks: false,
        reason: String::new(),
        cluster_bytes_offset: None,
    };
    if buf.len() < 16 {
        res.reason = "too small to be a WebM container".into();
        return res;
    }

    let els = top_level_elements(buf, DEFAULT_MAX_SCAN_BYTES);
    let Some(ebml_el) = els.iter().find(|e| e.id == ID_EBML) else {
        res.reason = "no EBML header".into();
        return res;
    };
    res.has_ebml = true;

    let hdr_end = (ebml_el.body_start + ebml_el.body_len.max(64)).min(buf.len());
    let header_slice = &buf[ebml_el.body_start.min(buf.len())..hdr_end];
    if header_slice.windows(4).any(|w| w == b"webm") {
        res.doctype = Some("webm".into());
    } else if header_slice.windows(8).any(|w| w == b"matroska") {
        res.doctype = Some("matroska".into());
    }

    let Some(seg_el) = els.iter().find(|e| e.id == ID_SEGMENT) else {
        res.reason = "no Segment element".into();
        return res;
    };
    res.webm = matches!(res.doctype.as_deref(), Some("webm") | Some("matroska"));

    let seg_limit = if seg_el.unknown_size {
        buf.len()
    } else {
        (seg_el.body_start + seg_el.body_len).min(buf.len())
    };
    let scan_end = (seg_el.body_start + DEFAULT_MAX_SCAN_BYTES).min(seg_limit);
    let mut pos = seg_el.body_start;
    let mut steps = 0usize;

    while pos < scan_end && steps < 4096 {
        let Some((id, id_len)) = read_vint_id(buf, pos) else {
            pos += 1;
            steps += 1;
            continue;
        };
        if id == ID_CLUSTER {
            res.has_cluster = true;
            res.cluster_bytes_offset = Some(pos);
            break;
        }
        if id == ID_INFO {
            res.saw_info = true;
        }
        if id == ID_TRACKS {
            res.saw_tracks = true;
        }
        let Some((size_val, size_len, unknown_size)) = read_vint_size(buf, pos + id_len) else {
            break;
        };
        if unknown_size {
            break;
        }
        let body_start = pos + id_len + size_len;
        let step = size_val
            .unwrap_or(0)
            .min(scan_end.saturating_sub(body_start));
        pos = body_start + step;
        steps += 1;
    }

    if !res.has_cluster {
        res.reason = "no media Cluster found (header-only or truncated remnant)".into();
        return res;
    }
    res.valid = res.webm;
    res.reason = if res.valid {
        format!(
            "valid WebM container with media (Info:{}, Tracks:{})",
            if res.saw_info { "y" } else { "n" },
            if res.saw_tracks { "y" } else { "n" }
        )
    } else {
        format!("sold as webm but doctype is {:?}", res.doctype)
    };
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_minimal_webm_with_cluster() {
        let mut buf = Vec::new();
        // EBML header: 1A 45 DF A3, size 0x88 (8 bytes), DocType 42 82 84 "webm"
        buf.extend_from_slice(&[0x1a, 0x45, 0xdf, 0xa3, 0x87, 0x42, 0x82, 0x84]);
        buf.extend_from_slice(b"webm");
        // Segment unknown size: 18 53 80 67 01 FF FF FF FF FF FF FF
        buf.extend_from_slice(&[
            0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        ]);
        // Cluster: 1F 43 B6 75, size 0x82, 2 dummy bytes
        buf.extend_from_slice(&[0x1f, 0x43, 0xb6, 0x75, 0x82, 0x00, 0x00]);

        let res = check_webm(&buf);
        assert!(res.valid, "reason: {}", res.reason);
        assert!(res.has_cluster);
        assert_eq!(res.doctype.as_deref(), Some("webm"));
    }

    #[test]
    fn rejects_header_only_webm() {
        let mut buf = Vec::new();
        buf.extend_from_slice(&[0x1a, 0x45, 0xdf, 0xa3, 0x87, 0x42, 0x82, 0x84]);
        buf.extend_from_slice(b"webm");
        buf.extend_from_slice(&[
            0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        ]);
        let res = check_webm(&buf);
        assert!(!res.valid);
        assert!(!res.has_cluster);
    }
}
