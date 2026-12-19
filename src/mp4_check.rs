#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mp4Summary {
    pub has_ftyp: bool,
    pub has_moov: bool,
    pub has_mdat: bool,
    pub mdat_bytes: u64,
    pub has_h264: bool,
    pub has_aac: bool,
    pub file_bytes: u64,
}

pub fn inspect_mp4(bytes: &[u8]) -> Result<Mp4Summary, String> {
    if bytes.is_empty() {
        return Err("empty MP4 input".into());
    }
    let mut summary = Mp4Summary {
        file_bytes: bytes.len() as u64,
        ..Default::default()
    };
    walk_boxes(bytes, &mut summary, 0)?;
    Ok(summary)
}

fn walk_boxes(data: &[u8], summary: &mut Mp4Summary, depth: usize) -> Result<(), String> {
    if depth > 32 {
        return Err("MP4 box nesting is too deep".into());
    }

    let mut offset = 0usize;
    while offset < data.len() {
        let remaining = data.len() - offset;
        if remaining < 8 {
            return Err(format!("truncated box header at offset {offset}"));
        }

        let size32 = u32::from_be_bytes([
            data[offset],
            data[offset + 1],
            data[offset + 2],
            data[offset + 3],
        ]) as u64;
        let kind = [
            data[offset + 4],
            data[offset + 5],
            data[offset + 6],
            data[offset + 7],
        ];

        let (box_size, header_len) = if size32 == 1 {
            if remaining < 16 {
                return Err(format!("truncated 64-bit box at offset {offset}"));
            }
            let large = u64::from_be_bytes([
                data[offset + 8],
                data[offset + 9],
                data[offset + 10],
                data[offset + 11],
                data[offset + 12],
                data[offset + 13],
                data[offset + 14],
                data[offset + 15],
            ]);
            if large < 16 {
                return Err(format!(
                    "invalid 64-bit box size {large} at offset {offset}"
                ));
            }
            (large, 16usize)
        } else if size32 == 0 {
            (remaining as u64, 8usize)
        } else {
            if size32 < 8 {
                return Err(format!("invalid box size {size32} at offset {offset}"));
            }
            (size32, 8usize)
        };

        let box_end = offset as u64 + box_size;
        if box_end > data.len() as u64 {
            return Err(format!("box at offset {offset} extends past container end"));
        }
        let box_end = box_end as usize;
        let payload = &data[offset + header_len..box_end];

        match &kind {
            b"ftyp" => summary.has_ftyp = true,
            b"moov" => {
                summary.has_moov = true;
                walk_boxes(payload, summary, depth + 1)?;
            }
            b"trak" | b"mdia" | b"minf" | b"stbl" => {
                walk_boxes(payload, summary, depth + 1)?;
            }
            b"mdat" => {
                summary.has_mdat = true;
                summary.mdat_bytes = summary.mdat_bytes.saturating_add(payload.len() as u64);
            }
            b"stsd" => {
                if payload.len() < 8 {
                    return Err(format!("stsd box at offset {offset} is too small"));
                }
                walk_boxes(&payload[8..], summary, depth + 1)?;
            }
            b"avc1" | b"avc3" | b"avcC" => summary.has_h264 = true,
            b"mp4a" | b"esds" | b"aac " => summary.has_aac = true,
            _ => {}
        }

        offset = box_end;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len());
        out.extend(((8 + payload.len()) as u32).to_be_bytes());
        out.extend_from_slice(kind);
        out.extend(payload);
        out
    }

    fn stsd(entries: &[u8]) -> Vec<u8> {
        let mut payload = vec![0u8; 4];
        payload.extend(1u32.to_be_bytes());
        payload.extend(entries);
        bx(b"stsd", &payload)
    }

    fn video_trak() -> Vec<u8> {
        let stbl = bx(b"stbl", &stsd(&bx(b"avc1", &[])));
        let minf = bx(b"minf", &stbl);
        let mdia = bx(b"mdia", &minf);
        bx(b"trak", &mdia)
    }

    fn audio_trak() -> Vec<u8> {
        let stbl = bx(b"stbl", &stsd(&bx(b"mp4a", &[])));
        let minf = bx(b"minf", &stbl);
        let mdia = bx(b"mdia", &minf);
        bx(b"trak", &mdia)
    }

    #[test]
    fn valid_video_only_mp4() {
        let mut file = bx(b"ftyp", b"isom\0\0\0\0isomavc1");
        file.extend(bx(b"moov", &video_trak()));
        file.extend(bx(b"mdat", b"video-data"));

        let summary = inspect_mp4(&file).unwrap();
        assert!(summary.has_ftyp);
        assert!(summary.has_moov);
        assert!(summary.has_mdat);
        assert_eq!(summary.mdat_bytes, 10);
        assert!(summary.has_h264);
        assert!(!summary.has_aac);
        assert_eq!(summary.file_bytes, file.len() as u64);
    }

    #[test]
    fn valid_video_and_audio_mp4() {
        let mut moov_payload = video_trak();
        moov_payload.extend(audio_trak());
        let mut file = bx(b"ftyp", b"isom\0\0\0\0isommp42");
        file.extend(bx(b"moov", &moov_payload));
        file.extend(bx(b"mdat", b"0123456789abcdef"));

        let summary = inspect_mp4(&file).unwrap();
        assert!(summary.has_moov);
        assert!(summary.has_mdat);
        assert_eq!(summary.mdat_bytes, 16);
        assert!(summary.has_h264);
        assert!(summary.has_aac);
    }

    #[test]
    fn handles_64_bit_largesize_boxes() {
        let payload = b"large";
        let mut mdat = Vec::new();
        mdat.extend(1u32.to_be_bytes());
        mdat.extend(b"mdat");
        mdat.extend((16u64 + payload.len() as u64).to_be_bytes());
        mdat.extend(payload);

        let mut file = bx(b"ftyp", b"isom");
        file.extend(mdat);

        let summary = inspect_mp4(&file).unwrap();
        assert!(summary.has_mdat);
        assert_eq!(summary.mdat_bytes, payload.len() as u64);
    }

    #[test]
    fn rejects_corrupt_boxes() {
        assert!(inspect_mp4(&[]).is_err());
        assert!(inspect_mp4(&[0, 0, 0]).is_err());
        assert!(inspect_mp4(&[0, 0, 0, 4, b'f', b't', b'y', b'p']).is_err());

        let mut oversized = Vec::new();
        oversized.extend(100u32.to_be_bytes());
        oversized.extend(b"ftyp");
        assert!(inspect_mp4(&oversized).is_err());

        let mut bad_large = Vec::new();
        bad_large.extend(1u32.to_be_bytes());
        bad_large.extend(b"mdat");
        bad_large.extend(12u64.to_be_bytes());
        assert!(inspect_mp4(&bad_large).is_err());

        let mut nested_truncated = bx(b"moov", &bx(b"trak", &[]));
        nested_truncated.truncate(nested_truncated.len() - 2);
        assert!(inspect_mp4(&nested_truncated).is_err());
    }
}
