use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::UNIX_EPOCH;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardVisualKey, Visual};
use symphonia::core::probe::Hint;

const THUMB_MAX_PX: u32 = 320;
const THUMB_JPEG_QUALITY: u8 = 85;
const FULL_MAX_PX: u32 = 800;
const FULL_JPEG_QUALITY: u8 = 88;
const MEM_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
const MEM_CACHE_MAX_ITEMS: usize = 2_000;

const SIDECAR_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "webp"];
const SIDECAR_STEM_KEYWORDS: &[&str] = &[
    "cover",
    "folder",
    "front",
    "artwork",
    "albumart",
    "albumartsmall",
    "album",
    "thumb",
];
const SIDECAR_SUBDIRS: &[&str] = &["Artwork", "artwork", "Scans", "scans", "Art", "art"];
const TRANSPARENT_FOLDER_NAMES: &[&str] = &[
    "stereo",
    "multichannel",
    "sacd",
    "dsd",
    "dsd64",
    "dsd128",
    "dsd256",
    "flac",
    "alac",
    "wav",
    "aiff",
    "pcm",
    "hi-res",
    "hires",
    "master",
    "vinyl",
    "digital",
    "audio",
    "music",
    "tracks",
    "bonus",
    "deluxe",
    "remaster",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtworkSize {
    Thumb,
    Full,
}

impl ArtworkSize {
    pub fn as_str(self) -> &'static str {
        match self {
            ArtworkSize::Thumb => "thumb",
            ArtworkSize::Full => "full",
        }
    }
}

/// 64-bit FNV-1a hash formatted as 16 lowercase hexadecimal characters.
pub fn fnv64_hex(data: &[u8]) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &byte in data {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Validate content-addressed hash before mapping to cache filenames.
pub fn is_valid_hash(hash: &str) -> bool {
    hash.len() == 16 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Mirrors VMNexus's transparent folder detector so multi-disc / format subfolders
/// (`CD1`, `Disc 2`, `Stereo`, `SACD`, `24bit 96kHz`) climb to their parent album folder.
pub fn is_transparent_folder_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return false;
    }

    let lower = trimmed.to_ascii_lowercase();
    if TRANSPARENT_FOLDER_NAMES.contains(&lower.as_str()) {
        return true;
    }

    let compact: String = lower
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '_' | '.'))
        .collect();

    if compact.starts_with("cd") && compact[2..].chars().all(|c| c.is_ascii_digit()) && compact.len() > 2
    {
        return true;
    }
    if compact.starts_with("disc")
        && compact[4..].chars().all(|c| c.is_ascii_digit())
        && compact.len() > 4
    {
        return true;
    }
    if compact.starts_with("disk")
        && compact[4..].chars().all(|c| c.is_ascii_digit())
        && compact.len() > 4
    {
        return true;
    }
    if lower.contains("khz")
        || lower.contains("bit")
        || lower.starts_with("24-96")
        || lower.starts_with("24-192")
        || lower.starts_with("24-88")
        || lower.starts_with("24-48")
        || lower.starts_with("24-44")
        || lower.starts_with("16-44")
    {
        return true;
    }

    false
}

fn is_supported_image_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .map(|ext| SIDECAR_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
            .unwrap_or(false)
}

fn find_sidecar_in_single_dir(dir: &Path) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let mut images: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| is_supported_image_file(p))
        .collect();
    images.sort();

    // Match normalized file stem against prioritized VMNexus sidecar keywords.
    for keyword in SIDECAR_STEM_KEYWORDS {
        if let Some(found) = images.iter().find(|path| {
            let norm: String = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .collect();
            norm.contains(keyword)
        }) {
            return Some(found.clone());
        }
    }

    // Second pass: check Artwork/ / Scans/ / Art/ subdirectories and pick first sorted image.
    for sub in SIDECAR_SUBDIRS {
        let subdir = dir.join(sub);
        if subdir.is_dir() {
            if let Ok(sub_entries) = fs::read_dir(&subdir) {
                let mut sub_images: Vec<PathBuf> = sub_entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| is_supported_image_file(p))
                    .collect();
                sub_images.sort();
                if let Some(first) = sub_images.into_iter().next() {
                    return Some(first);
                }
            }
        }
    }

    None
}

/// Find sidecar artwork in `dir`, climbing once to parent when `dir` is a transparent
/// subfolder (e.g. `Stereo`, `SACD`, `CD1`) inside `music_root`.
pub fn find_sidecar_artwork(dir: &Path, music_root: &Path) -> Option<PathBuf> {
    if let Some(found) = find_sidecar_in_single_dir(dir) {
        return Some(found);
    }

    let folder_name = dir.file_name().and_then(|s| s.to_str())?;
    if !is_transparent_folder_name(folder_name) {
        return None;
    }

    let parent = dir.parent()?;
    if !parent.starts_with(music_root) {
        return None;
    }

    find_sidecar_in_single_dir(parent)
}

fn pick_preferred_visual(visuals: &[Visual]) -> Option<&[u8]> {
    if let Some(front) = visuals
        .iter()
        .find(|v| v.usage == Some(StandardVisualKey::FrontCover) && !v.data.is_empty())
    {
        return Some(&front.data);
    }
    visuals
        .iter()
        .find(|v| !v.data.is_empty())
        .map(|v| v.data.as_ref())
}

fn synchsafe_u32(bytes: &[u8]) -> u32 {
    ((u32::from(bytes[0]) & 0x7f) << 21)
        | ((u32::from(bytes[1]) & 0x7f) << 14)
        | ((u32::from(bytes[2]) & 0x7f) << 7)
        | (u32::from(bytes[3]) & 0x7f)
}

fn extract_image_from_apic(payload: &[u8]) -> Option<Vec<u8>> {
    if payload.len() < 6 {
        return None;
    }
    let encoding = payload[0];
    let mut idx = 1;

    // MIME type (null-terminated ASCII)
    while idx < payload.len() && payload[idx] != 0 {
        idx += 1;
    }
    idx += 1; // skip null
    if idx >= payload.len() {
        return None;
    }

    // Picture type (1 byte)
    idx += 1;
    if idx >= payload.len() {
        return None;
    }

    // Description (terminated by 0 or 0x00 0x00 for UTF-16)
    if encoding == 1 || encoding == 2 {
        while idx + 1 < payload.len() {
            if payload[idx] == 0 && payload[idx + 1] == 0 {
                idx += 2;
                break;
            }
            idx += 2;
        }
    } else {
        while idx < payload.len() && payload[idx] != 0 {
            idx += 1;
        }
        if idx < payload.len() {
            idx += 1;
        }
    }

    if idx >= payload.len() {
        return None;
    }

    let img_slice = &payload[idx..];
    if img_slice.len() > 8 {
        return Some(img_slice.to_vec());
    }
    None
}

fn extract_id3_apic(id3: &[u8]) -> Option<Vec<u8>> {
    if id3.len() < 10 || &id3[0..3] != b"ID3" {
        return None;
    }
    let version = id3[3];
    let flags = id3[5];
    let tag_size = synchsafe_u32(&id3[6..10]) as usize;
    let end = (10 + tag_size).min(id3.len());
    let mut pos = 10usize;

    // Skip extended header if present (v2.3/v2.4 bit 6)
    if version >= 3 && (flags & 0x40) != 0 && pos + 4 <= end {
        let ext_size = if version == 4 {
            synchsafe_u32(&id3[pos..pos + 4]) as usize
        } else {
            u32::from_be_bytes([id3[pos], id3[pos + 1], id3[pos + 2], id3[pos + 3]]) as usize + 4
        };
        pos = pos.saturating_add(ext_size);
    }

    let mut fallback: Option<Vec<u8>> = None;
    while pos + 10 <= end {
        let frame_id = &id3[pos..pos + 4];
        if frame_id[0] == 0 {
            break;
        }
        let frame_size = if version == 4 {
            synchsafe_u32(&id3[pos + 4..pos + 8]) as usize
        } else {
            u32::from_be_bytes([id3[pos + 4], id3[pos + 5], id3[pos + 6], id3[pos + 7]]) as usize
        };
        pos += 10;
        if frame_size == 0 || pos + frame_size > end {
            break;
        }
        let payload = &id3[pos..pos + frame_size];
        pos += frame_size;

        if frame_id == b"APIC" {
            if let Some(bytes) = extract_image_from_apic(payload) {
                // Check picture type after encoding + null-terminated MIME if possible:
                // byte after first 0 after index 1 is picture_type (3 == FrontCover).
                let is_front = payload[1..]
                    .iter()
                    .position(|&b| b == 0)
                    .and_then(|z| payload.get(1 + z + 1))
                    .map(|&ptype| ptype == 3)
                    .unwrap_or(false);
                if is_front {
                    return Some(bytes);
                }
                if fallback.is_none() {
                    fallback = Some(bytes);
                }
            }
        }
    }
    fallback
}

fn extract_dsf_embedded_artwork(track_path: &Path) -> Option<Vec<u8>> {
    let mut file = File::open(track_path).ok()?;
    let mut header = [0u8; 28];
    file.read_exact(&mut header).ok()?;
    if &header[0..4] != b"DSD " {
        return None;
    }
    let metadata_offset = u64::from_le_bytes(header[20..28].try_into().ok()?);
    if metadata_offset == 0 {
        return None;
    }
    file.seek(SeekFrom::Start(metadata_offset)).ok()?;
    // Cap metadata read at 16 MB for safety.
    let mut buf = Vec::new();
    file.take(16 * 1024 * 1024).read_to_end(&mut buf).ok()?;
    extract_id3_apic(&buf)
}

/// Extract embedded album art bytes directly from an audio file (Symphonia visuals or DSF ID3v2).
pub fn extract_embedded_artwork(track_path: &Path) -> Option<Vec<u8>> {
    let ext = track_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "dsf" {
        if let Some(dsf_art) = extract_dsf_embedded_artwork(track_path) {
            return Some(dsf_art);
        }
    }

    let file = File::open(track_path).ok()?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if !ext.is_empty() {
        hint.with_extension(&ext);
    }

    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?;

    if let Some(meta_rev) = probed.format.metadata().current() {
        if let Some(bytes) = pick_preferred_visual(meta_rev.visuals()) {
            return Some(bytes.to_vec());
        }
    }
    if let Some(meta) = probed.metadata.get() {
        if let Some(meta_rev) = meta.current() {
            if let Some(bytes) = pick_preferred_visual(meta_rev.visuals()) {
                return Some(bytes.to_vec());
            }
        }
    }

    None
}

fn encode_resized_jpeg(raw: &[u8], max_px: u32, quality: u8) -> Option<Vec<u8>> {
    let img = image::load_from_memory(raw).ok()?;
    let resized = if img.width() > max_px || img.height() > max_px {
        img.resize(max_px, max_px, FilterType::Triangle)
    } else {
        img
    };
    let rgb = resized.to_rgb8();
    let mut out = Vec::with_capacity(24 * 1024);
    let mut encoder = JpegEncoder::new_with_quality(&mut out, quality);
    encoder.encode_image(&rgb).ok()?;
    Some(out)
}

fn atomic_write_file(target: &Path, bytes: &[u8]) {
    if target.exists() {
        return;
    }
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp_name = format!(
        ".{}.tmp-{}",
        target.file_name().and_then(|s| s.to_str()).unwrap_or("art"),
        std::process::id()
    );
    let tmp_path = target.with_file_name(tmp_name);
    if fs::write(&tmp_path, bytes).is_ok() {
        let _ = fs::rename(&tmp_path, target);
    }
    let _ = fs::remove_file(&tmp_path);
}

fn dir_mtime_secs(dir: &Path) -> u64 {
    fs::metadata(dir)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FolderArtRecord {
    mtime_secs: u64,
    artwork_hash: Option<String>,
}

struct MemCache {
    map: HashMap<String, Arc<[u8]>>,
    order: VecDeque<String>,
    total_bytes: usize,
    max_bytes: usize,
    max_items: usize,
}

impl MemCache {
    fn new(max_bytes: usize, max_items: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: VecDeque::new(),
            total_bytes: 0,
            max_bytes,
            max_items,
        }
    }

    fn get(&self, key: &str) -> Option<Arc<[u8]>> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: String, val: Arc<[u8]>) {
        if let Some(old) = self.map.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(old.len());
        }
        self.total_bytes = self.total_bytes.saturating_add(val.len());
        self.map.insert(key.clone(), val);
        self.order.push_back(key);

        while (self.total_bytes > self.max_bytes || self.map.len() > self.max_items)
            && !self.order.is_empty()
        {
            if let Some(evict_key) = self.order.pop_front() {
                if let Some(removed) = self.map.remove(&evict_key) {
                    self.total_bytes = self.total_bytes.saturating_sub(removed.len());
                }
            }
        }
    }
}

/// Content-addressed, two-tier (RAM + persistent disk JPEG) artwork store with
/// positive and negative folder-mtime caching.
pub struct ArtworkStore {
    cache_dir: PathBuf,
    mem: RwLock<MemCache>,
    folder_map: Mutex<HashMap<String, FolderArtRecord>>,
}

impl Default for ArtworkStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ArtworkStore {
    pub fn resolve_default_cache_dir() -> PathBuf {
        if let Ok(explicit) = std::env::var("PLINTHA_CACHE_DIR") {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed).join("v1");
            }
        }
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
            let trimmed = xdg.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed).join("plintha").join("artwork").join("v1");
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let trimmed = home.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed)
                    .join(".cache")
                    .join("plintha")
                    .join("artwork")
                    .join("v1");
            }
        }
        std::env::temp_dir().join("plintha-artwork-v1")
    }

    pub fn new() -> Self {
        Self::new_with_dir(Self::resolve_default_cache_dir())
    }

    pub fn new_with_dir(cache_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&cache_dir);
        let map_path = cache_dir.join("folder_map.json");
        let loaded_map = fs::read(&map_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<HashMap<String, FolderArtRecord>>(&bytes).ok())
            .unwrap_or_default();

        Self {
            cache_dir,
            mem: RwLock::new(MemCache::new(MEM_CACHE_MAX_BYTES, MEM_CACHE_MAX_ITEMS)),
            folder_map: Mutex::new(loaded_map),
        }
    }

    pub fn cache_dir(&self) -> &Path {
        &self.cache_dir
    }

    fn disk_path(&self, hash: &str, size: ArtworkSize) -> PathBuf {
        self.cache_dir.join(format!("{hash}_{}.jpg", size.as_str()))
    }

    fn mem_key(hash: &str, size: ArtworkSize) -> String {
        format!("{hash}_{}", size.as_str())
    }

    /// Decode, downscale into 320px `thumb` and 800px `full` JPEGs, persist on disk,
    /// warm L1 RAM with `thumb`, and return the 16-hex FNV-64 content hash.
    pub fn ingest_raw_bytes(&self, raw: &[u8]) -> Option<String> {
        if raw.is_empty() {
            return None;
        }
        let hash = fnv64_hex(raw);
        let thumb_path = self.disk_path(&hash, ArtworkSize::Thumb);
        let full_path = self.disk_path(&hash, ArtworkSize::Full);

        if thumb_path.exists() && full_path.exists() {
            let mem_k = Self::mem_key(&hash, ArtworkSize::Thumb);
            let already_in_ram = self
                .mem
                .read()
                .map(|m| m.get(&mem_k).is_some())
                .unwrap_or(false);
            if !already_in_ram {
                if let Ok(bytes) = fs::read(&thumb_path) {
                    if let Ok(mut mem) = self.mem.write() {
                        mem.insert(mem_k, Arc::from(bytes));
                    }
                }
            }
            return Some(hash);
        }

        let full_jpeg = encode_resized_jpeg(raw, FULL_MAX_PX, FULL_JPEG_QUALITY)?;
        let thumb_jpeg = encode_resized_jpeg(raw, THUMB_MAX_PX, THUMB_JPEG_QUALITY)?;

        atomic_write_file(&full_path, &full_jpeg);
        atomic_write_file(&thumb_path, &thumb_jpeg);

        if let Ok(mut mem) = self.mem.write() {
            mem.insert(Self::mem_key(&hash, ArtworkSize::Thumb), Arc::from(thumb_jpeg));
        }

        Some(hash)
    }

    /// Pure metadata check returning:
    /// - `Some(Some(hash))`: cached positive hit whose JPEG still exists on disk
    /// - `Some(None)`: cached negative hit (folder has no art & mtime unchanged)
    /// - `None`: stale or unseen folder, needs background resolve
    pub fn get_cached_folder_hash_if_fresh(
        &self,
        abs_dir: &Path,
        rel_dir: &str,
    ) -> Option<Option<String>> {
        let mtime = dir_mtime_secs(abs_dir);
        let guard = self.folder_map.lock().ok()?;
        let rec = guard.get(rel_dir)?;
        if rec.mtime_secs != mtime {
            return None;
        }
        match &rec.artwork_hash {
            Some(hash) => {
                if is_valid_hash(hash) && self.disk_path(hash, ArtworkSize::Thumb).exists() {
                    Some(Some(hash.clone()))
                } else {
                    None
                }
            }
            None => Some(None),
        }
    }

    /// Resolve artwork for a directory: sidecar (incl. transparent grandparent climb)
    /// first, then up to first 3 sample tracks' embedded artwork. Updates positive/negative cache.
    pub fn resolve_folder(
        &self,
        abs_dir: &Path,
        rel_dir: &str,
        music_root: &Path,
        sample_tracks: &[PathBuf],
    ) -> Option<String> {
        if let Some(cached) = self.get_cached_folder_hash_if_fresh(abs_dir, rel_dir) {
            return cached;
        }

        let mtime = dir_mtime_secs(abs_dir);
        let mut resolved: Option<String> = None;

        if let Some(sidecar) = find_sidecar_artwork(abs_dir, music_root) {
            if let Ok(raw) = fs::read(&sidecar) {
                resolved = self.ingest_raw_bytes(&raw);
            }
        }

        if resolved.is_none() {
            for track in sample_tracks.iter().take(3) {
                if let Some(raw) = extract_embedded_artwork(track) {
                    if let Some(hash) = self.ingest_raw_bytes(&raw) {
                        resolved = Some(hash);
                        break;
                    }
                }
            }
        }

        if let Ok(mut guard) = self.folder_map.lock() {
            guard.insert(
                rel_dir.to_string(),
                FolderArtRecord {
                    mtime_secs: mtime,
                    artwork_hash: resolved.clone(),
                },
            );
        }

        resolved
    }

    /// Serve pre-encoded JPEG bytes from L1 RAM cache or L2 disk cache.
    pub fn get_cached_bytes(&self, hash: &str, size: ArtworkSize) -> Option<Arc<[u8]>> {
        if !is_valid_hash(hash) {
            return None;
        }
        let key = Self::mem_key(hash, size);
        if let Ok(mem) = self.mem.read() {
            if let Some(hit) = mem.get(&key) {
                return Some(hit);
            }
        }

        let path = self.disk_path(hash, size);
        let disk_bytes = fs::read(path).ok()?;
        let arc: Arc<[u8]> = Arc::from(disk_bytes);
        if let Ok(mut mem) = self.mem.write() {
            mem.insert(key, arc.clone());
        }
        Some(arc)
    }

    /// Persist folder-to-artwork index atomically so subsequent restarts are instant.
    pub fn flush_folder_map(&self) {
        let Ok(guard) = self.folder_map.lock() else {
            return;
        };
        let Ok(json) = serde_json::to_vec(&*guard) else {
            return;
        };
        let target = self.cache_dir.join("folder_map.json");
        let tmp = self
            .cache_dir
            .join(format!(".folder_map.tmp-{}", std::process::id()));
        if fs::write(&tmp, &json).is_ok() {
            let _ = fs::rename(&tmp, &target);
        }
        let _ = fs::remove_file(&tmp);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use std::io::Cursor;

    fn make_temp_dir(label: &str) -> PathBuf {
        let uniq = format!(
            "plintha-art-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let p = std::env::temp_dir().join(uniq);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn make_rgba_png_bytes(width: u32, height: u32) -> Vec<u8> {
        let img = ImageBuffer::from_fn(width, height, |x, y| {
            Rgba([
                (x % 256) as u8,
                (y % 256) as u8,
                ((x + y) % 256) as u8,
                255,
            ])
        });
        let mut cursor = Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        cursor.into_inner()
    }

    #[test]
    fn fnv64_is_deterministic_and_16_hex() {
        let h1 = fnv64_hex(b"Plintha lossless DSP");
        let h2 = fnv64_hex(b"Plintha lossless DSP");
        let h3 = fnv64_hex(b"Other bytes");
        assert_eq!(h1, h2);
        assert_ne!(h1, h3);
        assert!(is_valid_hash(&h1));
        assert!(!is_valid_hash("../../etc/passwd"));
        assert!(!is_valid_hash("0123456789ABCDEF"));
    }

    #[test]
    fn transparent_folder_detection_matches_vmnexus_rules() {
        for name in ["Stereo", "SACD", "CD1", "CD 2", "Disc 1", "Disk 2", "24bit 96kHz", "24-192", "DSD64"] {
            assert!(is_transparent_folder_name(name), "expected {name} to be transparent");
        }
        for name in ["Dark Side of the Moon", "Pink Floyd", "Abbey Road"] {
            assert!(!is_transparent_folder_name(name), "expected {name} not to be transparent");
        }
    }

    #[test]
    fn sidecar_grandparent_climb_and_thumbnail_downscale() {
        let root = make_temp_dir("climb-music");
        let cache = make_temp_dir("climb-cache");
        let album_dir = root.join("Artist").join("Album");
        let stereo_dir = album_dir.join("Stereo");
        let empty_dir = root.join("EmptyArtist").join("EmptyAlbum");
        fs::create_dir_all(&stereo_dir).unwrap();
        fs::create_dir_all(&empty_dir).unwrap();

        let png = make_rgba_png_bytes(800, 800);
        fs::write(album_dir.join("cover.png"), &png).unwrap();

        let store = ArtworkStore::new_with_dir(cache.clone());
        let hash = store
            .resolve_folder(&stereo_dir, "Artist/Album/Stereo", &root, &[])
            .expect("should climb from Stereo to Album/cover.png");
        assert!(is_valid_hash(&hash));

        let thumb_bytes = store.get_cached_bytes(&hash, ArtworkSize::Thumb).unwrap();
        let full_bytes = store.get_cached_bytes(&hash, ArtworkSize::Full).unwrap();
        let thumb_img = image::load_from_memory(&thumb_bytes).unwrap();
        let full_img = image::load_from_memory(&full_bytes).unwrap();
        assert!(thumb_img.width() <= 320 && thumb_img.height() <= 320);
        assert!(full_img.width() <= 800 && full_img.height() <= 800);

        // Fresh disk/RAM hit on second call
        assert_eq!(
            store.get_cached_folder_hash_if_fresh(&stereo_dir, "Artist/Album/Stereo"),
            Some(Some(hash.clone()))
        );

        // Negative cache for folder without art
        assert_eq!(
            store.resolve_folder(&empty_dir, "EmptyArtist/EmptyAlbum", &root, &[]),
            None
        );
        assert_eq!(
            store.get_cached_folder_hash_if_fresh(&empty_dir, "EmptyArtist/EmptyAlbum"),
            Some(None)
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&cache);
    }
}
