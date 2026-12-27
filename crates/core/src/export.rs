//! What can be exported: formats, sizes, rates and quality.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Format { Mp4H264, Mp4Hevc, MovProRes, Webm, Gif, Mp3, Wav, M4a }
impl Format {
    /// What the export window offers. H.265 is not a file type of its own but a
    /// choice within MP4, see `codec_hint`.
    pub const SHOWN: [Format; 7] = [Format::Mp4H264, Format::MovProRes, Format::Webm, Format::Gif, Format::Mp3, Format::Wav, Format::M4a];
    pub fn label(self) -> &'static str {
        match self { Format::Mp4H264 | Format::Mp4Hevc => "MP4", Format::MovProRes => "ProRes", Format::Webm => "WebM", Format::Gif => "GIF", Format::Mp3 => "MP3", Format::Wav => "WAV", Format::M4a => "M4A" }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Format::Mp4H264 | Format::Mp4Hevc => "For watching, sharing and uploading.",
            Format::MovProRes => "Very large, near-lossless. For more editing in another program.",
            Format::Webm => "Open format for the web. Slow to make.",
            Format::Gif => "Short silent loop. Keep it under about 15 seconds.",
            Format::Mp3 => "Sound only, small.",
            Format::Wav => "Sound only, uncompressed.",
            Format::M4a => "Sound only, better quality than MP3 at the same size.",
        }
    }
    pub fn is_mp4(self) -> bool { matches!(self, Format::Mp4H264 | Format::Mp4Hevc) }
    /// The trade-off between the two ways to compress an MP4.
    pub fn codec_hint(self) -> &'static str {
        if self == Format::Mp4Hevc { "About 40% smaller files at a similar quality. Slower to export, and some older devices, browsers and apps cannot play it." }
        else { "Plays almost everywhere, so it is the safe choice for sharing. Larger files." }
    }
    pub fn ext(self) -> &'static str {
        match self { Format::Mp4H264 | Format::Mp4Hevc => "mp4", Format::MovProRes => "mov", Format::Webm => "webm", Format::Gif => "gif", Format::Mp3 => "mp3", Format::Wav => "wav", Format::M4a => "m4a" }
    }
    pub fn has_video(self) -> bool { !matches!(self, Format::Mp3 | Format::Wav | Format::M4a) }
    pub fn has_audio(self) -> bool { self != Format::Gif }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Quality { Fast, Balanced, Best }
impl Quality {
    /// What the choice changes: the effort, not the size. Only ProRes has a size per step.
    pub fn hint(self, f: Format) -> &'static str {
        match (self, f == Format::MovProRes) {
            (Quality::Fast, false) => "Quickest to export. Busy scenes can look rougher.",
            (Quality::Balanced, false) => "A good picture in reasonable time.",
            (Quality::Best, false) => "Takes longer over each picture for a cleaner result. About the same file size.",
            (Quality::Fast, true) => "ProRes 422 LT: the smallest ProRes files.",
            (Quality::Balanced, true) => "ProRes 422: the usual choice for editing.",
            (Quality::Best, true) => "ProRes 422 HQ: closest to the original, and the largest files.",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExportSettings {
    pub format: Format,
    /// Short edge: 720, 1080, 1440, 2160 (or smaller for GIF).
    pub short_edge: u32,
    pub fps: u32,
    pub quality: Quality,
    /// Use the graphics card's encoder when there is one.
    pub hardware: bool,
    /// Bring the loudness to -14 LUFS, what YouTube and Spotify play at.
    pub normalize: bool,
    /// Leave about a quarter of the machine free.
    pub gentle: bool,
}
impl Default for ExportSettings {
    fn default() -> Self { ExportSettings { format: Format::Mp4H264, short_edge: 1080, fps: 30, quality: Quality::Balanced, hardware: true, normalize: false, gentle: false } }
}
pub const SHORT_EDGES: [(u32, &str); 4] = [(720, "720p"), (1080, "1080p"), (1440, "1440p"), (2160, "4K")];
pub const FPS: [u32; 6] = [24, 30, 50, 60, 120, 240];
pub const MAX_SECONDS: f64 = 25_200.0;
pub const MAX_GIF_SECONDS: f64 = 60.0;

impl ExportSettings {
    pub fn sanitize(&mut self) {
        if !SHORT_EDGES.iter().any(|s| s.0 == self.short_edge) { self.short_edge = 1080; }
        if !FPS.contains(&self.fps) { self.fps = 30; }
    }
    /// The real frame size and rate: GIFs are kept small, they have no other way to be.
    pub fn frame(&self, aspect: &str) -> (u32, u32, u32) {
        let (short, fps) = if self.format == Format::Gif { (self.short_edge.min(480), self.fps.min(20)) } else { (self.short_edge, self.fps) };
        let (w, h) = crate::model::frame_size(aspect, short);
        (w, h, fps)
    }
    /// Target bits per second for H.264 (the same table as Kutforge 4), scaled
    /// for frame rates over 60 and for H.265.
    pub fn video_bitrate(&self) -> u64 {
        let base = match self.short_edge { 720 => 5_000_000, 1080 => 8_000_000, 1440 => 16_000_000, _ => 35_000_000 };
        // Half as much again for each doubling beyond 60: neighbours differ less.
        let base = match self.fps { 0..=60 => base, 61..=120 => base * 3 / 2, _ => base * 9 / 4 };
        match self.format { Format::Mp4Hevc | Format::Webm => base * 6 / 10, _ => base }
    }
    pub fn audio_bitrate(&self) -> u64 { match self.format { Format::Wav | Format::MovProRes => 1_536_000, Format::Gif => 0, Format::Mp3 => 256_000, _ => 192_000 } }
    pub fn estimate_bytes(&self, seconds: f64, aspect: &str, sound: bool) -> u64 {
        let (w, h, fps) = self.frame(aspect);
        let px = (w * h) as f64 * fps as f64;
        let v = match self.format { Format::MovProRes => px * 2.4, Format::Gif => px * 1.6, f if f.has_video() => self.video_bitrate() as f64, _ => 0.0 };
        let a = if sound { self.audio_bitrate() as f64 } else { 0.0 };
        ((v + a) * seconds / 8.0) as u64
    }
}
