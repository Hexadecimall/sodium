//! Kitty graphics protocol — APC extraction (`ESC _ G ... ST`), query (`a=q`)
//! + ACK responses (`\x1b_Gi=...;OK\x1b\\`), direct (`t=d`) / file (`t=f`) /
//! temp-file (`t=t`) transfer, PNG/RGB/RGBA decoding, and GPU `gpui::RenderImage`
//! caching for inline terminal images.

use std::collections::HashMap;
use std::sync::Arc;

use gpui::RenderImage;

const MAX_APC_BYTES: usize = 32 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 16_384;
const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;

/// Ordered stream segments produced by [`ApcFilter`] so Kitty graphics APCs
/// execute at the exact stream cursor position relative to surrounding VT bytes.
pub enum StreamSegment {
    Bytes(Vec<u8>),
    Apc(Vec<u8>),
}

#[derive(Default)]
pub struct ApcFilter {
    state: ApcState,
    buf: Vec<u8>,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum ApcState {
    #[default]
    Normal,
    SawEsc,
    InApc,
    ApcSawEsc,
}

impl ApcFilter {
    pub fn filter_segments(&mut self, input: &[u8]) -> Vec<StreamSegment> {
        let mut segments = Vec::new();
        let mut cur_bytes = Vec::with_capacity(input.len());

        for &b in input {
            match self.state {
                ApcState::Normal => {
                    if b == 0x1b {
                        self.state = ApcState::SawEsc;
                    } else {
                        cur_bytes.push(b);
                    }
                }
                ApcState::SawEsc => {
                    if b == b'_' {
                        if !cur_bytes.is_empty() {
                            segments.push(StreamSegment::Bytes(std::mem::take(&mut cur_bytes)));
                        }
                        self.state = ApcState::InApc;
                        self.buf.clear();
                    } else if b == 0x1b {
                        // Stay in SawEsc so `ESC ESC _` still enters APC cleanly.
                        cur_bytes.push(0x1b);
                    } else {
                        cur_bytes.push(0x1b);
                        cur_bytes.push(b);
                        self.state = ApcState::Normal;
                    }
                }
                ApcState::InApc => {
                    if b == 0x1b {
                        self.state = ApcState::ApcSawEsc;
                    } else if b == 0x07 {
                        segments.push(StreamSegment::Apc(std::mem::take(&mut self.buf)));
                        self.state = ApcState::Normal;
                    } else if self.buf.len() < MAX_APC_BYTES {
                        self.buf.push(b);
                    } else {
                        // Guard against unterminated APC swallowing all future output.
                        self.buf.clear();
                        self.state = ApcState::Normal;
                    }
                }
                ApcState::ApcSawEsc => {
                    if b == b'\\' {
                        segments.push(StreamSegment::Apc(std::mem::take(&mut self.buf)));
                        self.state = ApcState::Normal;
                    } else if b == 0x1b {
                        // Stay in ApcSawEsc so `ESC ESC \` terminates cleanly.
                        if self.buf.len() < MAX_APC_BYTES {
                            self.buf.push(0x1b);
                        }
                    } else {
                        if self.buf.len() + 2 <= MAX_APC_BYTES {
                            self.buf.push(0x1b);
                            self.buf.push(b);
                        }
                        self.state = ApcState::InApc;
                    }
                }
            }
        }
        if !cur_bytes.is_empty() {
            segments.push(StreamSegment::Bytes(cur_bytes));
        }
        segments
    }
}

struct DecodedImage {
    width: u32,
    height: u32,
    render_image: Arc<RenderImage>,
}

pub struct Placement {
    pub image_id: u32,
    pub cell_col: usize,
    pub cell_row: usize,
    pub cols: Option<u32>,
    pub rows: Option<u32>,
}

struct PendingChunk {
    explicit_id: u32,
    data: Vec<u8>,
    format: String,
    transmission: String,
    compression: String,
    action: String,
    width: u32,
    height: u32,
    cols: Option<u32>,
    rows: Option<u32>,
    quiet: u8,
}

#[derive(Default)]
pub struct KittyGraphics {
    images: HashMap<u32, DecodedImage>,
    pending: HashMap<u32, PendingChunk>,
    active_pending_id: Option<u32>,
    pub placements: Vec<Placement>,
    next_auto_id: u32,
}

fn parse_control_data(s: &str) -> HashMap<&str, &str> {
    s.split(',')
        .filter_map(|kv| kv.split_once('='))
        .collect()
}

fn build_render_image(width: u32, height: u32, mut rgba: Vec<u8>) -> Option<Arc<RenderImage>> {
    // GPUI's RenderImage atlas expects BGRA pixel order.
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
    let buf = image::RgbaImage::from_raw(width, height, rgba)?;
    let frame = image::Frame::new(buf);
    Some(Arc::new(RenderImage::new(vec![frame])))
}

fn push_ack(responses: &mut Vec<u8>, image_id: u32, quiet: u8, ok: bool, err_msg: &str) {
    if quiet >= 2 || (ok && quiet >= 1) {
        return;
    }
    if image_id == 0 {
        return;
    }
    let resp = if ok {
        format!("\x1b_Gi={image_id};OK\x1b\\")
    } else {
        format!("\x1b_Gi={image_id};{err_msg}\x1b\\")
    };
    responses.extend_from_slice(resp.as_bytes());
}

impl KittyGraphics {
    pub fn handle_apc(
        &mut self,
        payload: &[u8],
        cursor_row: usize,
        cursor_col: usize,
        responses: &mut Vec<u8>,
    ) {
        if payload.first() != Some(&b'G') {
            return;
        }
        let Ok(text) = std::str::from_utf8(&payload[1..]) else {
            return;
        };
        let (control, data) = match text.split_once(';') {
            Some((c, d)) => (c, d.as_bytes()),
            None => (text, &[][..]),
        };
        let kv = parse_control_data(control);

        let action = kv.get("a").copied().unwrap_or("t");
        let explicit_id: u32 = kv.get("i").and_then(|v| v.parse().ok()).unwrap_or(0);
        let quiet: u8 = kv.get("q").and_then(|v| v.parse().ok()).unwrap_or(0);
        let more = kv.get("m").copied() == Some("1");

        // Query action (`a=q`): Kitty clients (`kitten icat`, `fastfetch`, `chafa`,
        // `yazi`) send a tiny test payload with `a=q` and expect `OK` back.
        if action == "q" {
            let id = if explicit_id != 0 { explicit_id } else { 1 };
            push_ack(responses, id, quiet, true, "");
            return;
        }

        match action {
            "d" => {
                let target = kv.get("d").copied().unwrap_or("a");
                match target {
                    "i" | "I" if explicit_id != 0 => {
                        self.placements.retain(|p| p.image_id != explicit_id);
                        if target == "I" {
                            self.images.remove(&explicit_id);
                        }
                    }
                    "a" | "A" | _ => {
                        self.placements.clear();
                        if target == "A" || explicit_id == 0 {
                            self.images.clear();
                        }
                    }
                }
                return;
            }
            "p" => {
                if self.images.contains_key(&explicit_id) {
                    self.push_placement_raw(
                        explicit_id,
                        cursor_row,
                        cursor_col,
                        kv.get("c").and_then(|v| v.parse().ok()),
                        kv.get("r").and_then(|v| v.parse().ok()),
                    );
                    push_ack(responses, explicit_id, quiet, true, "");
                } else {
                    push_ack(responses, explicit_id, quiet, false, "ENOENT:image not found");
                }
                return;
            }
            _ => {}
        }

        // Per Kitty graphics spec, continuation chunks (`m=1`/`m=0`) omit `i=`;
        // match them to `active_pending_id` instead of minting a fresh ID.
        let image_id = if explicit_id != 0 {
            explicit_id
        } else if let Some(active_id) = self.active_pending_id {
            active_id
        } else {
            self.next_auto_id = self.next_auto_id.wrapping_add(1).max(1);
            self.next_auto_id
        };

        let Ok(mut chunk) =
            base64::Engine::decode(&base64::engine::general_purpose::STANDARD, data)
        else {
            self.active_pending_id = None;
            push_ack(responses, explicit_id, quiet, false, "EINVAL:bad base64");
            return;
        };

        let (
            ack_id,
            raw_bytes,
            format,
            transmission,
            compression,
            final_action,
            w,
            h,
            cols,
            rows,
            final_quiet,
        ) = if more {
            let entry = self.pending.entry(image_id).or_insert_with(|| PendingChunk {
                explicit_id,
                data: Vec::new(),
                format: kv.get("f").copied().unwrap_or("32").to_string(),
                transmission: kv.get("t").copied().unwrap_or("d").to_string(),
                compression: kv.get("o").copied().unwrap_or("").to_string(),
                action: action.to_string(),
                width: kv.get("s").and_then(|v| v.parse().ok()).unwrap_or(0),
                height: kv.get("v").and_then(|v| v.parse().ok()).unwrap_or(0),
                cols: kv.get("c").and_then(|v| v.parse().ok()),
                rows: kv.get("r").and_then(|v| v.parse().ok()),
                quiet,
            });
            if entry.data.len().saturating_add(chunk.len()) > MAX_DECODED_BYTES {
                self.pending.remove(&image_id);
                self.active_pending_id = None;
                push_ack(responses, explicit_id, quiet, false, "EFBIG:too large");
                return;
            }
            entry.data.append(&mut chunk);
            self.active_pending_id = Some(image_id);
            return;
        } else if let Some(mut prior) = self.pending.remove(&image_id) {
            if self.active_pending_id == Some(image_id) {
                self.active_pending_id = None;
            }
            prior.data.append(&mut chunk);
            (
                if explicit_id != 0 { explicit_id } else { prior.explicit_id },
                prior.data,
                prior.format,
                prior.transmission,
                prior.compression,
                prior.action,
                prior.width,
                prior.height,
                prior.cols,
                prior.rows,
                prior.quiet,
            )
        } else {
            self.active_pending_id = None;
            (
                explicit_id,
                chunk,
                kv.get("f").copied().unwrap_or("32").to_string(),
                kv.get("t").copied().unwrap_or("d").to_string(),
                kv.get("o").copied().unwrap_or("").to_string(),
                action.to_string(),
                kv.get("s").and_then(|v| v.parse().ok()).unwrap_or(0),
                kv.get("v").and_then(|v| v.parse().ok()).unwrap_or(0),
                kv.get("c").and_then(|v| v.parse().ok()),
                kv.get("r").and_then(|v| v.parse().ok()),
                quiet,
            )
        };

        // Support direct (`t=d`), file (`t=f`), and temp-file (`t=t`) transfers
        // with strict size + symlink + temp-dir validation so untrusted PTY bytes
        // can never delete arbitrary files or hang on devices/UNC paths.
        let mut bytes = match transmission.as_str() {
            "d" => raw_bytes,
            "f" | "t" => {
                let Ok(path_str) = std::str::from_utf8(&raw_bytes) else {
                    push_ack(responses, ack_id, final_quiet, false, "EINVAL:bad path");
                    return;
                };
                let trimmed = path_str.trim();
                if trimmed.starts_with(r"\\") || trimmed.starts_with("//") {
                    push_ack(responses, ack_id, final_quiet, false, "EPERM:unc path denied");
                    return;
                }
                let path = std::path::PathBuf::from(trimmed);
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    push_ack(responses, ack_id, final_quiet, false, "ENOENT:stat failed");
                    return;
                };
                if !meta.file_type().is_file() || meta.len() > MAX_DECODED_BYTES as u64 {
                    push_ack(responses, ack_id, final_quiet, false, "EINVAL:invalid file");
                    return;
                }
                let Ok(file_bytes) = std::fs::read(&path) else {
                    push_ack(responses, ack_id, final_quiet, false, "ENOENT:read failed");
                    return;
                };
                if transmission == "t" {
                    // Kitty spec: only unlink regular temp files under temp_dir
                    // whose filename contains `tty-graphics-protocol`.
                    let temp_canon = std::fs::canonicalize(std::env::temp_dir()).ok();
                    let file_canon = std::fs::canonicalize(&path).ok();
                    let name_ok = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.contains("tty-graphics-protocol"));
                    if name_ok {
                        if let (Some(tc), Some(fc)) = (temp_canon, file_canon) {
                            if fc.starts_with(&tc) {
                                let _ = std::fs::remove_file(&path);
                            }
                        }
                    }
                }
                file_bytes
            }
            _ => {
                push_ack(responses, ack_id, final_quiet, false, "ENOTSUP:transmission");
                return;
            }
        };

        // Bounded zlib decompression (`o=z`) to prevent zip-bomb OOMs.
        if compression == "z" {
            use std::io::Read;
            let decoder = flate2::read::ZlibDecoder::new(bytes.as_slice());
            let mut limited = decoder.take((MAX_DECODED_BYTES as u64) + 1);
            let mut out = Vec::new();
            if limited.read_to_end(&mut out).is_err() || out.len() > MAX_DECODED_BYTES {
                push_ack(responses, ack_id, final_quiet, false, "EINVAL:zlib failed");
                return;
            }
            bytes = out;
        }

        let decoded = match format.as_str() {
            "100" => image::load_from_memory(&bytes).ok().and_then(|img| {
                let (iw, ih) = (img.width(), img.height());
                if iw == 0 || ih == 0 || iw > MAX_IMAGE_DIM || ih > MAX_IMAGE_DIM {
                    return None;
                }
                let rgba = img.to_rgba8();
                let render_image = build_render_image(iw, ih, rgba.into_raw())?;
                Some(DecodedImage { width: iw, height: ih, render_image })
            }),
            "24" | "32" => {
                let channels: usize = if format == "24" { 3 } else { 4 };
                let expected = (w as usize)
                    .checked_mul(h as usize)
                    .and_then(|px| px.checked_mul(channels));
                let rgba_len = (w as usize)
                    .checked_mul(h as usize)
                    .and_then(|px| px.checked_mul(4));
                match (expected, rgba_len) {
                    (Some(exp), Some(rlen))
                        if w > 0
                            && h > 0
                            && w <= MAX_IMAGE_DIM
                            && h <= MAX_IMAGE_DIM
                            && rlen <= MAX_DECODED_BYTES
                            && bytes.len() >= exp =>
                    {
                        if channels == 4 {
                            bytes.truncate(exp);
                            build_render_image(w, h, bytes).map(|render_image| DecodedImage {
                                width: w,
                                height: h,
                                render_image,
                            })
                        } else {
                            let mut rgba = Vec::with_capacity(rlen);
                            for px in bytes[..exp].chunks_exact(3) {
                                rgba.extend_from_slice(px);
                                rgba.push(255);
                            }
                            build_render_image(w, h, rgba).map(|render_image| DecodedImage {
                                width: w,
                                height: h,
                                render_image,
                            })
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        };

        let Some(decoded) = decoded else {
            push_ack(responses, ack_id, final_quiet, false, "EINVAL:decode failed");
            return;
        };
        self.images.insert(image_id, decoded);

        if final_action == "T" {
            self.push_placement_raw(image_id, cursor_row, cursor_col, cols, rows);
        }
        push_ack(responses, ack_id, final_quiet, true, "");
    }

    fn push_placement_raw(
        &mut self,
        image_id: u32,
        cursor_row: usize,
        cursor_col: usize,
        cols: Option<u32>,
        rows: Option<u32>,
    ) {
        self.placements.push(Placement {
            image_id,
            cell_col: cursor_col,
            cell_row: cursor_row,
            cols,
            rows,
        });
    }

    pub fn image_for(&self, image_id: u32) -> Option<(Arc<RenderImage>, (u32, u32))> {
        let img = self.images.get(&image_id)?;
        Some((img.render_image.clone(), (img.width, img.height)))
    }
}
