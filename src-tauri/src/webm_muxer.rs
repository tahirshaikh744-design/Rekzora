use std::io::{self, Seek, SeekFrom, Write};

/// Pure-Rust streaming EBML/WebM muxer (`V_VP8` video + optional `A_OPUS` audio).
/// Uses an unknown-size Segment and unknown-size Clusters flushed at ~1s boundaries,
/// enforcing strictly monotonic non-decreasing Cluster & block timestamps so all
/// normal and crash-recovered `.webm` files play reliably in WebView2, VLC, and WMP.
/// Reserves an 11-byte `Duration` slot inside `Info` that is patched on clean finish.
pub struct WebmMuxer<W: Write> {
    writer: W,
    header_written: bool,
    width: u32,
    height: u32,
    has_audio: bool,
    cluster_open: bool,
    cluster_start_ms: u64,
    last_block_ts_ms: u64,
    bytes_written: u64,
    clusters_written: u64,
    duration_value_offset: Option<u64>,
}

fn encode_vint_size(val: u64) -> Vec<u8> {
    for len in 1..=8usize {
        let max_val = (1u64 << (7 * len)) - 2; // reserve all-ones for unknown size
        if val <= max_val {
            let mut out = vec![0u8; len];
            let mut v = val;
            for i in (0..len).rev() {
                out[i] = (v & 0xff) as u8;
                v >>= 8;
            }
            out[0] |= 1u8 << (8 - len);
            return out;
        }
    }
    // Unbounded fallback (unknown size marker)
    vec![0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]
}

fn ebml_id_bytes(id: u32) -> Vec<u8> {
    if id <= 0xff {
        vec![id as u8]
    } else if id <= 0xffff {
        vec![(id >> 8) as u8, (id & 0xff) as u8]
    } else if id <= 0xff_ffff {
        vec![
            ((id >> 16) & 0xff) as u8,
            ((id >> 8) & 0xff) as u8,
            (id & 0xff) as u8,
        ]
    } else {
        id.to_be_bytes().to_vec()
    }
}

fn ebml_element(id: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = ebml_id_bytes(id);
    out.extend_from_slice(&encode_vint_size(payload.len() as u64));
    out.extend_from_slice(payload);
    out
}

fn ebml_uint(id: u32, val: u64) -> Vec<u8> {
    let bytes = if val == 0 {
        vec![0]
    } else {
        let b = val.to_be_bytes();
        let first = b.iter().position(|&x| x != 0).unwrap_or(7);
        b[first..].to_vec()
    };
    ebml_element(id, &bytes)
}

fn ebml_float64(id: u32, val: f64) -> Vec<u8> {
    ebml_element(id, &val.to_be_bytes())
}

fn ebml_str(id: u32, s: &str) -> Vec<u8> {
    ebml_element(id, s.as_bytes())
}

/// Standard RFC 7845 OpusHead (19 bytes): 48 kHz stereo, pre-skip 312 samples.
fn opus_head_48k_stereo() -> [u8; 19] {
    let mut h = [0u8; 19];
    h[0..8].copy_from_slice(b"OpusHead");
    h[8] = 1; // version
    h[9] = 2; // channels
    h[10..12].copy_from_slice(&312u16.to_le_bytes());
    h[12..16].copy_from_slice(&48000u32.to_le_bytes());
    h[16..18].copy_from_slice(&0i16.to_le_bytes());
    h[18] = 0; // channel mapping family
    h
}

impl<W: Write> WebmMuxer<W> {
    pub fn new(writer: W, width: u32, height: u32, has_audio: bool) -> Self {
        Self {
            writer,
            header_written: false,
            width,
            height,
            has_audio,
            cluster_open: false,
            cluster_start_ms: 0,
            last_block_ts_ms: 0,
            bytes_written: 0,
            clusters_written: 0,
            duration_value_offset: None,
        }
    }

    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    pub fn clusters_written(&self) -> u64 {
        self.clusters_written
    }

    pub fn writer_mut(&mut self) -> &mut W {
        &mut self.writer
    }

    fn write_all_counted(&mut self, data: &[u8]) -> io::Result<()> {
        self.writer.write_all(data)?;
        self.bytes_written += data.len() as u64;
        Ok(())
    }

    pub fn write_header(&mut self) -> io::Result<()> {
        if self.header_written {
            return Ok(());
        }
        // 1. EBML Header (DocType = "webm")
        let mut ebml_body = Vec::new();
        ebml_body.extend(ebml_uint(0x4286, 1)); // EBMLVersion
        ebml_body.extend(ebml_uint(0x42f7, 1)); // EBMLReadVersion
        ebml_body.extend(ebml_uint(0x42f2, 4)); // EBMLMaxIDLength
        ebml_body.extend(ebml_uint(0x42f3, 8)); // EBMLMaxSizeLength
        ebml_body.extend(ebml_str(0x4282, "webm")); // DocType
        ebml_body.extend(ebml_uint(0x4287, 4)); // DocTypeVersion
        ebml_body.extend(ebml_uint(0x4285, 2)); // DocTypeReadVersion
        let ebml_hdr = ebml_element(0x1a45_dfa3, &ebml_body);
        self.write_all_counted(&ebml_hdr)?;

        // 2. Segment (unknown size for live streaming & crash resilience)
        self.write_all_counted(&[
            0x18, 0x53, 0x80, 0x67, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        ])?;

        // 3. Info (TimecodeScale = 1ms + fixed 11-byte Duration float64 slot)
        let mut info_body = Vec::new();
        info_body.extend(ebml_uint(0x2ad7b1, 1_000_000));
        info_body.extend(ebml_str(0x4d80, "Rekzora"));
        info_body.extend(ebml_str(0x5741, "Rekzora"));
        let dur_rel_in_body = info_body.len() + 3; // after 0x44, 0x89, 0x88
        info_body.extend(ebml_float64(0x4489, 0.0));
        let info_hdr_len =
            ebml_id_bytes(0x1549_a966).len() + encode_vint_size(info_body.len() as u64).len();
        self.duration_value_offset =
            Some(self.bytes_written + info_hdr_len as u64 + dur_rel_in_body as u64);
        let info = ebml_element(0x1549_a966, &info_body);
        self.write_all_counted(&info)?;

        // 4. Tracks
        let mut tracks_body = Vec::new();

        // Track 1: Video (V_VP8 — no CodecPrivate required, universally supported)
        let mut video_settings = Vec::new();
        video_settings.extend(ebml_uint(0xb0, self.width as u64)); // PixelWidth
        video_settings.extend(ebml_uint(0xba, self.height as u64)); // PixelHeight
        video_settings.extend(ebml_uint(0x54b0, self.width as u64)); // DisplayWidth
        video_settings.extend(ebml_uint(0x54ba, self.height as u64)); // DisplayHeight

        let mut v_track = Vec::new();
        v_track.extend(ebml_uint(0xd7, 1)); // TrackNumber
        v_track.extend(ebml_uint(0x73c5, 1)); // TrackUID
        v_track.extend(ebml_uint(0x83, 1)); // TrackType = video
        v_track.extend(ebml_str(0x86, "V_VP8")); // CodecID
        v_track.extend(ebml_element(0xe0, &video_settings));
        tracks_body.extend(ebml_element(0xae, &v_track));

        // Track 2 (optional): Audio (A_OPUS)
        if self.has_audio {
            let mut audio_settings = Vec::new();
            audio_settings.extend(ebml_float64(0xb5, 48000.0));
            audio_settings.extend(ebml_uint(0x9f, 2));

            let mut a_track = Vec::new();
            a_track.extend(ebml_uint(0xd7, 2)); // TrackNumber
            a_track.extend(ebml_uint(0x73c5, 2)); // TrackUID
            a_track.extend(ebml_uint(0x83, 2)); // TrackType = audio
            a_track.extend(ebml_str(0x86, "A_OPUS")); // CodecID
            a_track.extend(ebml_uint(0x56aa, 6_500_000)); // CodecDelay (312 samples @ 48kHz)
            a_track.extend(ebml_uint(0x56bb, 80_000_000)); // SeekPreRoll (80ms)
            a_track.extend(ebml_element(0x63a2, &opus_head_48k_stereo())); // CodecPrivate
            a_track.extend(ebml_element(0xe1, &audio_settings));
            tracks_body.extend(ebml_element(0xae, &a_track));
        }

        let tracks = ebml_element(0x1654_ae6b, &tracks_body);
        self.write_all_counted(&tracks)?;
        self.writer.flush()?;
        self.header_written = true;
        Ok(())
    }

    fn open_cluster(&mut self, timestamp_ms: u64) -> io::Result<()> {
        let tc_ms = timestamp_ms.max(self.cluster_start_ms);
        // Cluster with unknown size (streaming WebM)
        self.write_all_counted(&[
            0x1f, 0x43, 0xb6, 0x75, 0x01, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        ])?;
        let tc = ebml_uint(0xe7, tc_ms);
        self.write_all_counted(&tc)?;
        self.cluster_open = true;
        self.cluster_start_ms = tc_ms;
        self.clusters_written += 1;
        Ok(())
    }

    /// Write a video (`track_num = 1`) or audio (`track_num = 2`) SimpleBlock.
    /// Enforces monotonically non-decreasing Cluster & block timestamps so
    /// mixed A/V blocks can never create backwards Cluster timecodes.
    pub fn write_block(
        &mut self,
        track_num: u8,
        timestamp_ms: u64,
        keyframe: bool,
        payload: &[u8],
    ) -> io::Result<()> {
        if !self.header_written {
            self.write_header()?;
        }

        let ts = timestamp_ms.max(self.last_block_ts_ms);
        self.last_block_ts_ms = ts;

        let need_new_cluster = !self.cluster_open
            || ts.saturating_sub(self.cluster_start_ms) >= 1000
            || (track_num == 1 && keyframe && ts > self.cluster_start_ms);

        if need_new_cluster {
            self.open_cluster(ts)?;
        }

        let rel_ms = ts
            .saturating_sub(self.cluster_start_ms)
            .min(i16::MAX as u64) as i16;
        let flags: u8 = if keyframe { 0x80 } else { 0x00 };

        let mut block = Vec::with_capacity(4 + payload.len());
        block.push(0x80 | track_num); // TrackNumber VINT
        block.extend_from_slice(&rel_ms.to_be_bytes());
        block.push(flags);
        block.extend_from_slice(payload);

        let el = ebml_element(0xa3, &block); // SimpleBlock
        self.write_all_counted(&el)?;
        if need_new_cluster {
            self.writer.flush()?;
        }
        Ok(())
    }

    pub fn finish(&mut self) -> io::Result<()> {
        self.writer.flush()
    }
}

impl<W: Write + Seek> WebmMuxer<W> {
    /// Patch the reserved `Duration` (0x4489, float64 in ms) inside `Info`
    /// so players display accurate length and seek smoothly.
    pub fn patch_duration(&mut self, duration_ms: u64) -> io::Result<()> {
        self.writer.flush()?;
        if let Some(off) = self.duration_value_offset {
            let end_pos = self.writer.seek(SeekFrom::End(0))?;
            self.writer.seek(SeekFrom::Start(off))?;
            self.writer.write_all(&(duration_ms as f64).to_be_bytes())?;
            self.writer.seek(SeekFrom::Start(end_pos))?;
            self.writer.flush()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::webm_check::{check_webm, read_vint_id, read_vint_size};

    #[test]
    fn muxer_output_passes_webm_check_and_monotonic_clusters() {
        let mut buf = Vec::new();
        {
            let mut muxer = WebmMuxer::new(&mut buf, 1280, 720, true);
            muxer.write_header().unwrap();
            // Deliberately interleave out-of-order audio/video timestamps
            muxer.write_block(1, 0, true, &[0x10, 0x02, 0x00]).unwrap();
            muxer
                .write_block(2, 1000, true, &[0xf8, 0xff, 0xfe])
                .unwrap();
            muxer
                .write_block(1, 33, false, &[0x11, 0x02, 0x00])
                .unwrap();
            muxer
                .write_block(2, 1020, true, &[0xf8, 0xff, 0xfe])
                .unwrap();
            muxer
                .write_block(1, 2050, true, &[0x10, 0x02, 0x00])
                .unwrap();
            muxer.finish().unwrap();
        }
        let res = check_webm(&buf);
        assert!(res.valid, "webm_check failed: {}", res.reason);
        assert!(res.has_cluster);
        assert!(res.saw_info);
        assert!(res.saw_tracks);

        // Verify Cluster Timecodes are strictly non-decreasing
        let mut cluster_tcs = Vec::new();
        let mut pos = res.cluster_bytes_offset.unwrap();
        while pos + 8 < buf.len() {
            if let Some((id, il)) = read_vint_id(&buf, pos) {
                if id == 0x1f43_b675 {
                    let (_, sl, unk) = read_vint_size(&buf, pos + il).unwrap();
                    assert!(unk);
                    pos += il + sl;
                    continue;
                }
                if id == 0xe7 {
                    let (sz, sl, _) = read_vint_size(&buf, pos + il).unwrap();
                    let sz = sz.unwrap();
                    let mut tc = 0u64;
                    for &b in &buf[pos + il + sl..pos + il + sl + sz] {
                        tc = (tc << 8) | (b as u64);
                    }
                    cluster_tcs.push(tc);
                    pos += il + sl + sz;
                    continue;
                }
                if let Some((Some(sz), sl, _)) = read_vint_size(&buf, pos + il) {
                    pos += il + sl + sz;
                    continue;
                }
            }
            pos += 1;
        }
        assert!(cluster_tcs.len() >= 2);
        for w in cluster_tcs.windows(2) {
            assert!(
                w[1] >= w[0],
                "cluster timecodes moved backwards: {:?}",
                cluster_tcs
            );
        }
    }

    #[test]
    fn muxer_encodes_large_vint_and_patches_duration() {
        // 5-byte VINT check (> 256 MB)
        let v = encode_vint_size(300_000_000);
        assert_eq!(v.len(), 5);
        assert_eq!(v[0] & 0xf8, 0x08); // 5-byte marker bit

        let mut cursor = std::io::Cursor::new(Vec::<u8>::new());
        let dur_off;
        {
            let mut muxer = WebmMuxer::new(&mut cursor, 640, 360, false);
            muxer.write_header().unwrap();
            dur_off = muxer.duration_value_offset.unwrap() as usize;
            muxer.write_block(1, 0, true, &[0x10, 0x02]).unwrap();
            muxer.write_block(1, 2500, false, &[0x11, 0x02]).unwrap();
            muxer.patch_duration(2500).unwrap();
        }
        let buf = cursor.into_inner();
        let patched = f64::from_be_bytes(buf[dur_off..dur_off + 8].try_into().unwrap());
        assert_eq!(patched, 2500.0);
        assert!(check_webm(&buf).valid);
    }
}
