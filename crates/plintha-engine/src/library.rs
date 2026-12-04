use crate::artwork::ArtworkStore;
use crate::{EngineError, TrackInfo};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs::File;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTagKey};
use symphonia::core::probe::Hint;
use walkdir::WalkDir;

const AUDIO_EXTENSIONS: &[&str] = &["flac", "wav", "mp3", "ogg", "m4a", "aac", "alac"];
const PREWARM_WORKERS: usize = 4;
const PREWARM_BATCH_SIZE: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breadcrumb {
    pub name: String,
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderEntry {
    pub name: String,
    pub path: String,
    pub artwork_hash: Option<String>,
    pub track_count: usize,
    pub subfolder_count: usize,
    pub subtitle: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrowseListing {
    pub path: String,
    pub music_dir: String,
    pub library_version: u64,
    pub breadcrumbs: Vec<Breadcrumb>,
    pub folders: Vec<FolderEntry>,
    pub tracks: Vec<TrackInfo>,
    pub total_subtree_tracks: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumEntry {
    pub id: String,
    pub album: String,
    pub artist: String,
    pub folder_path: String,
    pub artwork_hash: Option<String>,
    pub track_count: usize,
    pub sample_rate_hz: Option<u32>,
    pub bits_per_sample: Option<u32>,
}

pub fn is_supported_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|ext| AUDIO_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn probe_track(path: &Path) -> Result<TrackInfo, EngineError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| EngineError::Decode(e.to_string()))?;

    let mut title: Option<String> = None;
    let mut artist: Option<String> = None;
    let mut album: Option<String> = None;

    if let Some(meta_rev) = probed.format.metadata().current() {
        extract_tags(meta_rev.tags(), &mut title, &mut artist, &mut album);
    }
    if let Some(meta) = probed.metadata.get() {
        if let Some(meta_rev) = meta.current() {
            extract_tags(meta_rev.tags(), &mut title, &mut artist, &mut album);
        }
    }

    let track = probed
        .format
        .default_track()
        .ok_or_else(|| EngineError::Decode("no default audio track found".into()))?;

    let params = &track.codec_params;
    let duration_secs = match (params.n_frames, params.sample_rate) {
        (Some(frames), Some(sr)) if sr > 0 => Some(frames as f64 / sr as f64),
        _ => None,
    };

    let fallback_title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track")
        .to_string();

    Ok(TrackInfo {
        path: path.display().to_string(),
        title: title.unwrap_or(fallback_title),
        artist,
        album,
        sample_rate_hz: params.sample_rate,
        channels: params.channels.map(|c| c.count()),
        bits_per_sample: params.bits_per_sample,
        duration_secs,
        artwork_hash: None,
    })
}

fn extract_tags(
    tags: &[symphonia::core::meta::Tag],
    title: &mut Option<String>,
    artist: &mut Option<String>,
    album: &mut Option<String>,
) {
    for tag in tags {
        match tag.std_key {
            Some(StandardTagKey::TrackTitle) if title.is_none() => {
                *title = Some(tag.value.to_string());
            }
            Some(StandardTagKey::Artist) if artist.is_none() => {
                *artist = Some(tag.value.to_string());
            }
            Some(StandardTagKey::Album) if album.is_none() => {
                *album = Some(tag.value.to_string());
            }
            _ => {}
        }
    }
}

pub fn scan_directory(root: &Path) -> Vec<TrackInfo> {
    if !root.exists() {
        return Vec::new();
    }

    let mut tracks = Vec::new();
    for entry in WalkDir::new(root).follow_links(true).into_iter().flatten() {
        let path = entry.path();
        if path.is_file() && is_supported_audio(path) {
            if let Ok(info) = probe_track(path) {
                tracks.push(info);
            }
        }
    }

    tracks.sort_by(|a, b| a.path.cmp(&b.path));
    tracks
}

pub fn sanitize_rel_path(raw: &str) -> Result<String, EngineError> {
    let normalized = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() {
            continue;
        }
        if seg == "." || seg == ".." {
            return Err(EngineError::InvalidPath(format!(
                "path must not contain '.' or '..' segments: {raw}"
            )));
        }
        parts.push(seg);
    }
    Ok(parts.join("/"))
}

fn compute_rel_dir(track_path: &Path, root: &Path, canonical_root: &Path) -> String {
    let parent = track_path.parent().unwrap_or(root);
    let rel = parent
        .strip_prefix(canonical_root)
        .or_else(|_| parent.strip_prefix(root))
        .unwrap_or_else(|_| Path::new(""));

    let mut segs = Vec::new();
    for comp in rel.components() {
        if let Component::Normal(s) = comp {
            segs.push(s.to_string_lossy().into_owned());
        }
    }
    segs.join("/")
}

fn album_lookup_key(artist: Option<&str>, album: Option<&str>) -> Option<String> {
    let a = artist.map(str::trim).filter(|s| !s.is_empty())?;
    let b = album.map(str::trim).filter(|s| !s.is_empty())?;
    Some(format!(
        "{}|{}",
        a.to_ascii_lowercase(),
        b.to_ascii_lowercase()
    ))
}

fn propagate_ancestors(rep_map: &mut HashMap<String, String>, rel_dir: &str, hash: &str) {
    if rel_dir.is_empty() {
        return;
    }
    // Walk up to 3 ancestor directories so Artist / Genre / Disc folders render covers O(1)
    let mut cur: &str = rel_dir;
    for _ in 0..3 {
        let Some(pos) = cur.rfind('/') else {
            break;
        };
        let parent = &cur[..pos];
        if parent.is_empty() {
            break;
        }
        rep_map
            .entry(parent.to_string())
            .or_insert_with(|| hash.to_string());
        cur = parent;
    }
}

pub struct LibraryIndex {
    music_dir: PathBuf,
    canonical_root: PathBuf,
    version: u64,
    tracks: Vec<TrackInfo>,
    track_rel_dirs: Vec<String>,
    dir_artwork: HashMap<String, String>,
    folder_rep_artwork: HashMap<String, String>,
    album_artwork: HashMap<String, String>,
}

impl LibraryIndex {
    pub fn scan(music_dir: &Path, artwork: &ArtworkStore, version: u64) -> Self {
        let canonical_root = music_dir
            .canonicalize()
            .unwrap_or_else(|_| music_dir.to_path_buf());
        let tracks = scan_directory(&canonical_root);
        let track_rel_dirs: Vec<String> = tracks
            .iter()
            .map(|t| compute_rel_dir(Path::new(&t.path), music_dir, &canonical_root))
            .collect();

        let mut index = Self {
            music_dir: music_dir.to_path_buf(),
            canonical_root,
            version,
            tracks,
            track_rel_dirs,
            dir_artwork: HashMap::new(),
            folder_rep_artwork: HashMap::new(),
            album_artwork: HashMap::new(),
        };

        // Fast synchronous warm pass: populate cached hashes from fresh folder_map records
        // without touching audio/image decoders.
        let mut unique_dirs: BTreeSet<String> = BTreeSet::new();
        for rel in &index.track_rel_dirs {
            unique_dirs.insert(rel.clone());
        }
        let mut warm_updates = Vec::new();
        for rel in unique_dirs {
            let abs = if rel.is_empty() {
                index.canonical_root.clone()
            } else {
                index.canonical_root.join(&rel)
            };
            if let Some(Some(hash)) = artwork.get_cached_folder_hash_if_fresh(&abs, &rel) {
                warm_updates.push((rel, Some(hash)));
            }
        }
        if !warm_updates.is_empty() {
            // Preserve caller's initial version on initial scan; only update maps.
            let saved_ver = index.version;
            index.apply_folder_artwork(&warm_updates);
            index.version = saved_ver;
        }

        index
    }

    pub fn music_dir(&self) -> &Path {
        &self.music_dir
    }

    pub fn canonical_root(&self) -> &Path {
        &self.canonical_root
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn tracks(&self) -> &[TrackInfo] {
        &self.tracks
    }

    pub fn track_artwork_for_path(&self, path: &str) -> Option<String> {
        self.tracks
            .iter()
            .find(|t| t.path == path)
            .and_then(|t| t.artwork_hash.clone())
    }

    /// Apply newly resolved folder artwork hashes across `dir_artwork`, direct tracks,
    /// `album_artwork`, and up to 3 ancestor directories. Returns true if anything changed.
    pub fn apply_folder_artwork(&mut self, updates: &[(String, Option<String>)]) -> bool {
        let mut changed = false;

        for (rel_dir, maybe_hash) in updates {
            let Some(hash) = maybe_hash else {
                continue;
            };
            if self.dir_artwork.get(rel_dir) != Some(hash) {
                self.dir_artwork.insert(rel_dir.clone(), hash.clone());
                changed = true;
            }
            propagate_ancestors(&mut self.folder_rep_artwork, rel_dir, hash);
        }

        // Propagate folder hashes to contained tracks and populate album map
        for (i, track) in self.tracks.iter_mut().enumerate() {
            let rel = &self.track_rel_dirs[i];
            if let Some(hash) = self.dir_artwork.get(rel) {
                if track.artwork_hash.as_ref() != Some(hash) {
                    track.artwork_hash = Some(hash.clone());
                    changed = true;
                }
                if let Some(akey) = album_lookup_key(track.artist.as_deref(), track.album.as_deref()) {
                    self.album_artwork.entry(akey).or_insert_with(|| hash.clone());
                }
            }
        }

        // Fallback pass: fill tracks lacking folder art from matching album_artwork
        for track in &mut self.tracks {
            if track.artwork_hash.is_none() {
                if let Some(akey) = album_lookup_key(track.artist.as_deref(), track.album.as_deref()) {
                    if let Some(hash) = self.album_artwork.get(&akey) {
                        track.artwork_hash = Some(hash.clone());
                        changed = true;
                    }
                }
            }
        }

        if changed {
            self.version = self.version.saturating_add(1);
        }
        changed
    }

    pub fn unresolved_folders(
        &self,
        artwork: &ArtworkStore,
    ) -> Vec<(String, PathBuf, Vec<PathBuf>)> {
        let mut by_dir: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        for (i, track) in self.tracks.iter().enumerate() {
            let rel = &self.track_rel_dirs[i];
            let list = by_dir.entry(rel.clone()).or_default();
            if list.len() < 3 {
                list.push(PathBuf::from(&track.path));
            }
        }

        by_dir
            .into_iter()
            .filter_map(|(rel, samples)| {
                let abs = if rel.is_empty() {
                    self.canonical_root.clone()
                } else {
                    self.canonical_root.join(&rel)
                };
                if artwork.get_cached_folder_hash_if_fresh(&abs, &rel).is_some() {
                    None
                } else {
                    Some((rel, abs, samples))
                }
            })
            .collect()
    }

    pub fn browse(&self, requested_rel_path: &str) -> Result<BrowseListing, EngineError> {
        let current = sanitize_rel_path(requested_rel_path)?;

        let mut breadcrumbs = vec![Breadcrumb {
            name: "Library".into(),
            path: String::new(),
        }];
        if !current.is_empty() {
            let mut acc = String::new();
            for seg in current.split('/') {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(seg);
                breadcrumbs.push(Breadcrumb {
                    name: seg.to_string(),
                    path: acc.clone(),
                });
            }
        }

        #[derive(Default)]
        struct FolderAccum {
            track_count: usize,
            nested_dirs: BTreeSet<String>,
            first_artist: Option<String>,
            first_album: Option<String>,
        }

        let prefix = if current.is_empty() {
            String::new()
        } else {
            format!("{current}/")
        };

        let mut child_map: HashMap<String, FolderAccum> = HashMap::new();
        let mut direct_tracks = Vec::new();
        let mut total_subtree_tracks = 0usize;

        for (i, track) in self.tracks.iter().enumerate() {
            let rel = &self.track_rel_dirs[i];
            if rel == &current {
                total_subtree_tracks += 1;
                direct_tracks.push(track.clone());
                continue;
            }

            let remainder = if current.is_empty() {
                if rel.is_empty() {
                    continue;
                }
                rel.as_str()
            } else if let Some(rest) = rel.strip_prefix(&prefix) {
                rest
            } else {
                continue;
            };

            total_subtree_tracks += 1;
            let (child_name, deeper) = match remainder.split_once('/') {
                Some((head, tail)) => (head, Some(tail)),
                None => (remainder, None),
            };

            let entry = child_map.entry(child_name.to_string()).or_default();
            entry.track_count += 1;
            if let Some(tail) = deeper {
                let first_nested = tail.split('/').next().unwrap_or(tail);
                if !first_nested.is_empty() {
                    entry.nested_dirs.insert(first_nested.to_string());
                }
            }
            if entry.first_artist.is_none() {
                entry.first_artist = track.artist.clone();
            }
            if entry.first_album.is_none() {
                entry.first_album = track.album.clone();
            }
        }

        let mut folders: Vec<FolderEntry> = child_map
            .into_iter()
            .map(|(name, accum)| {
                let child_path = if current.is_empty() {
                    name.clone()
                } else {
                    format!("{current}/{name}")
                };
                let artwork_hash = self
                    .dir_artwork
                    .get(&child_path)
                    .or_else(|| self.folder_rep_artwork.get(&child_path))
                    .cloned();
                let subtitle = match (accum.first_artist, accum.first_album) {
                    (Some(a), Some(b)) if a != name && b != name => Some(format!("{a} · {b}")),
                    (Some(a), _) if a != name => Some(a),
                    (_, Some(b)) if b != name => Some(b),
                    _ => None,
                };
                FolderEntry {
                    name,
                    path: child_path,
                    artwork_hash,
                    track_count: accum.track_count,
                    subfolder_count: accum.nested_dirs.len(),
                    subtitle,
                }
            })
            .collect();

        folders.sort_by(|a, b| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });

        Ok(BrowseListing {
            path: current,
            music_dir: self.music_dir.display().to_string(),
            library_version: self.version,
            breadcrumbs,
            folders,
            tracks: direct_tracks,
            total_subtree_tracks,
        })
    }

    pub fn direct_tracks(&self, requested_rel_path: &str) -> Result<Vec<TrackInfo>, EngineError> {
        let current = sanitize_rel_path(requested_rel_path)?;
        Ok(self
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| (self.track_rel_dirs[i] == current).then(|| t.clone()))
            .collect())
    }

    pub fn subtree_tracks(&self, requested_rel_path: &str) -> Result<Vec<TrackInfo>, EngineError> {
        let current = sanitize_rel_path(requested_rel_path)?;
        if current.is_empty() {
            return Ok(self.tracks.clone());
        }
        let prefix = format!("{current}/");
        Ok(self
            .tracks
            .iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let rel = &self.track_rel_dirs[i];
                if rel == &current || rel.starts_with(&prefix) {
                    Some(t.clone())
                } else {
                    None
                }
            })
            .collect())
    }

    pub fn albums(&self) -> Vec<AlbumEntry> {
        struct AlbumAccum {
            album: String,
            artist: String,
            folder_path: String,
            artwork_hash: Option<String>,
            track_count: usize,
            sample_rate_hz: Option<u32>,
            bits_per_sample: Option<u32>,
        }

        let mut grouped: HashMap<String, AlbumAccum> = HashMap::new();
        for (i, track) in self.tracks.iter().enumerate() {
            let rel_dir = &self.track_rel_dirs[i];
            let fallback_album = rel_dir
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty())
                .unwrap_or("Single Tracks");
            let album_name = track
                .album
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(fallback_album)
                .to_string();
            let artist_name = track
                .artist
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Unknown Artist")
                .to_string();

            let key = format!(
                "{}|{}",
                album_name.to_ascii_lowercase(),
                artist_name.to_ascii_lowercase()
            );

            let resolved_art = track
                .artwork_hash
                .clone()
                .or_else(|| self.dir_artwork.get(rel_dir).cloned())
                .or_else(|| {
                    album_lookup_key(track.artist.as_deref(), track.album.as_deref())
                        .and_then(|ak| self.album_artwork.get(&ak).cloned())
                });

            let entry = grouped.entry(key).or_insert_with(|| AlbumAccum {
                album: album_name,
                artist: artist_name,
                folder_path: rel_dir.clone(),
                artwork_hash: resolved_art.clone(),
                track_count: 0,
                sample_rate_hz: track.sample_rate_hz,
                bits_per_sample: track.bits_per_sample,
            });
            entry.track_count += 1;
            if entry.artwork_hash.is_none() {
                entry.artwork_hash = resolved_art;
            }
        }

        let mut list: Vec<AlbumEntry> = grouped
            .into_iter()
            .map(|(id, a)| AlbumEntry {
                id,
                album: a.album,
                artist: a.artist,
                folder_path: a.folder_path,
                artwork_hash: a.artwork_hash,
                track_count: a.track_count,
                sample_rate_hz: a.sample_rate_hz,
                bits_per_sample: a.bits_per_sample,
            })
            .collect();

        list.sort_by(|a, b| {
            a.album
                .to_ascii_lowercase()
                .cmp(&b.album.to_ascii_lowercase())
                .then_with(|| a.artist.to_ascii_lowercase().cmp(&b.artist.to_ascii_lowercase()))
        });
        list
    }
}

/// Spawn a bounded 4-worker background prewarmer mirroring VMNexus's `ArtworkFetchSemaphore(4)`
/// + batched UI notifications so covers appear instantaneously when browsing.
pub fn spawn_artwork_prewarmer(
    index: Arc<RwLock<LibraryIndex>>,
    artwork: Arc<ArtworkStore>,
    on_progress: Option<Arc<dyn Fn(u64) + Send + Sync>>,
) {
    let unresolved = {
        let Ok(guard) = index.read() else {
            return;
        };
        guard.unresolved_folders(&artwork)
    };

    if unresolved.is_empty() {
        return;
    }

    let root = {
        let Ok(guard) = index.read() else {
            return;
        };
        guard.canonical_root().to_path_buf()
    };

    std::thread::spawn(move || {
        let queue = Arc::new(Mutex::new(VecDeque::from(unresolved)));
        let pending_updates = Arc::new(Mutex::new(Vec::<(String, Option<String>)>::new()));
        let workers = PREWARM_WORKERS.min(queue.lock().map(|q| q.len()).unwrap_or(0)).max(1);

        std::thread::scope(|scope| {
            for _ in 0..workers {
                let queue = Arc::clone(&queue);
                let artwork = Arc::clone(&artwork);
                let index = Arc::clone(&index);
                let root = root.clone();
                let pending_updates = Arc::clone(&pending_updates);
                let on_progress = on_progress.clone();

                scope.spawn(move || loop {
                    let next = {
                        let Ok(mut q) = queue.lock() else {
                            break;
                        };
                        q.pop_front()
                    };
                    let Some((rel_dir, abs_dir, sample_tracks)) = next else {
                        break;
                    };

                    let hash = artwork.resolve_folder(&abs_dir, &rel_dir, &root, &sample_tracks);

                    let batch_to_apply = {
                        let Ok(mut batch) = pending_updates.lock() else {
                            continue;
                        };
                        batch.push((rel_dir, hash));
                        if batch.len() >= PREWARM_BATCH_SIZE {
                            Some(std::mem::take(&mut *batch))
                        } else {
                            None
                        }
                    };

                    if let Some(batch) = batch_to_apply {
                        if let Ok(mut idx) = index.write() {
                            if idx.apply_folder_artwork(&batch) {
                                let ver = idx.version();
                                drop(idx);
                                if let Some(cb) = &on_progress {
                                    cb(ver);
                                }
                            }
                        }
                    }
                });
            }
        });

        // Final flush
        if let Ok(mut batch) = pending_updates.lock() {
            if !batch.is_empty() {
                let drained = std::mem::take(&mut *batch);
                if let Ok(mut idx) = index.write() {
                    if idx.apply_folder_artwork(&drained) {
                        let ver = idx.version();
                        drop(idx);
                        if let Some(cb) = &on_progress {
                            cb(ver);
                        }
                    }
                }
            }
        }
        artwork.flush_folder_map();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use std::fs;
    use std::io::Cursor;
    use std::time::UNIX_EPOCH;

    fn make_temp_dir(label: &str) -> PathBuf {
        let uniq = format!(
            "plintha-lib-{label}-{}-{}",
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

    fn write_minimal_wav(path: &Path, sample_rate: u32, num_samples: usize) {
        let mut buf = Vec::new();
        let data_bytes = (num_samples * 2 * 2) as u32;
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&2u16.to_le_bytes()); // stereo
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&(sample_rate * 4).to_le_bytes());
        buf.extend_from_slice(&4u16.to_le_bytes());
        buf.extend_from_slice(&16u16.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        buf.resize(44 + data_bytes as usize, 0);
        fs::write(path, buf).unwrap();
    }

    fn make_png_bytes() -> Vec<u8> {
        let img = ImageBuffer::from_fn(400, 400, |x, y| Rgba([(x % 255) as u8, (y % 255) as u8, 180, 255]));
        let mut cursor = Cursor::new(Vec::new());
        img.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        cursor.into_inner()
    }

    #[test]
    fn browse_is_non_recursive_and_propagates_ancestor_artwork() {
        let root = make_temp_dir("music");
        let cache = make_temp_dir("cache");
        let album_dir = root.join("Pink Floyd").join("Dark Side");
        fs::create_dir_all(&album_dir).unwrap();
        write_minimal_wav(&album_dir.join("01 - Time.wav"), 44_100, 1_024);
        fs::write(album_dir.join("cover.png"), make_png_bytes()).unwrap();

        let artwork = Arc::new(ArtworkStore::new_with_dir(cache.clone()));
        let mut index = LibraryIndex::scan(&root, &artwork, 1);

        // Resolve folder artwork via unresolved list
        let unresolved = index.unresolved_folders(&artwork);
        assert_eq!(unresolved.len(), 1);
        let mut updates = Vec::new();
        for (rel, abs, samples) in unresolved {
            let hash = artwork.resolve_folder(&abs, &rel, index.canonical_root(), &samples);
            updates.push((rel, hash));
        }
        assert!(index.apply_folder_artwork(&updates));

        // Root level: immediate folder "Pink Floyd" inherits cover from grandchild, ZERO tracks leaked
        let root_listing = index.browse("").unwrap();
        assert_eq!(root_listing.folders.len(), 1);
        assert_eq!(root_listing.folders[0].name, "Pink Floyd");
        assert!(root_listing.folders[0].artwork_hash.is_some());
        assert_eq!(root_listing.folders[0].subfolder_count, 1);
        assert!(root_listing.tracks.is_empty());

        // Artist level: immediate folder "Dark Side", ZERO tracks leaked
        let artist_listing = index.browse("Pink Floyd").unwrap();
        assert_eq!(artist_listing.folders.len(), 1);
        assert_eq!(artist_listing.folders[0].name, "Dark Side");
        assert!(artist_listing.folders[0].artwork_hash.is_some());
        assert!(artist_listing.tracks.is_empty());

        // Album level: direct track listed with artwork_hash
        let album_listing = index.browse("Pink Floyd/Dark Side").unwrap();
        assert!(album_listing.folders.is_empty());
        assert_eq!(album_listing.tracks.len(), 1);
        assert!(album_listing.tracks[0].artwork_hash.is_some());

        // Subtree tracks collects recursive tracks for "Play Folder"
        assert_eq!(index.subtree_tracks("Pink Floyd").unwrap().len(), 1);

        // Path traversal blocked
        assert!(matches!(
            index.browse("../etc"),
            Err(EngineError::InvalidPath(_))
        ));

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&cache);
    }
}
