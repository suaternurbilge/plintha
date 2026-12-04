use crate::{EngineError, TrackInfo};
use std::fs::File;
use std::path::Path;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTagKey};
use symphonia::core::probe::Hint;
use walkdir::WalkDir;

const AUDIO_EXTENSIONS: &[&str] = &["flac", "wav", "mp3", "ogg", "m4a", "aac", "alac"];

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
