//! Video jobs (ADR 29): transcode, cut and thumbnail, run as tasks of the
//! machine pool, never pinned to a machine.
//!
//! A **preset** is data the operator declares in `[[studio.videos.presets]]`:
//! what kind of job it is and its codecs, quality, size and needs. A person
//! picks a preset and a source (a bundle of the pool by its SHA-256, and a
//! file in it) and, for a cut or a thumbnail, the times. [`job_request`]
//! builds the program's arguments from those typed values alone, each from
//! a closed list or a range, as FFmpeg 9.1 documents them
//! (<https://ffmpeg.org/ffmpeg.html>, <https://ffmpeg.org/ffmpeg-codecs.html>);
//! there is no free command line. The container image is the operator's
//! (`[studio.videos] image`), with `ffmpeg` as its entry point or named by
//! `program`.

use super::images::valid_slug;
use crate::pool::{
    ContainerSpec, Digest, GpuRequest, Input, Priority, RetryPolicy, TaskRequest, TaskSpec,
};
use serde::{Deserialize, Serialize};

/// The kind of task a video job is, in the pool.
pub const TASK_KIND: &str = "studio-video";
/// Where the source is unpacked, in the task's scratch directory.
pub const SOURCE_DIR: &str = "in";
/// Where the result is written, and kept as the task's artifacts.
pub const OUTPUT_DIR: &str = "out";
/// The scratch directory, inside the container.
const WORK: &str = "/work";
/// The longest a job may take: a day.
pub const TIMEOUT_MAX_MINUTES: u64 = 24 * 60;

/// What a preset does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    /// Encode the whole source again.
    Transcode,
    /// Keep a part of the source, from `start_ms` to `end_ms`.
    Cut,
    /// One still image at `at_ms`.
    Thumbnail,
}

/// The video codec of a preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VideoCodec {
    /// H.264 with libx264.
    H264,
    /// H.265 with libx265.
    H265,
    /// AV1 with SVT-AV1.
    Av1,
    /// VP9 with libvpx.
    Vp9,
    /// H.264 on an NVIDIA GPU (NVENC); the preset must ask for a GPU.
    H264Nvenc,
    /// H.265 on an NVIDIA GPU (NVENC); the preset must ask for a GPU.
    HevcNvenc,
    /// The source's video, unchanged.
    Copy,
}

/// The audio codec of a preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioCodec {
    /// AAC, FFmpeg's own encoder.
    Aac,
    /// Opus with libopus.
    Opus,
    /// The source's audio, unchanged.
    Copy,
    /// No audio.
    None,
}

/// The file a transcode or a cut writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Container {
    /// MP4, with its index first so it plays while it downloads.
    Mp4,
    /// Matroska.
    Mkv,
    /// WebM: VP9 or AV1, with Opus or no audio.
    Webm,
}

impl Container {
    fn extension(self) -> &'static str {
        match self {
            Container::Mp4 => "mp4",
            Container::Mkv => "mkv",
            Container::Webm => "webm",
        }
    }
}

/// The encoder's speed, from fastest to smallest file. Mapped to each
/// encoder's own scale.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Speed {
    /// The fastest.
    Fastest,
    /// Fast.
    Fast,
    /// The encoder's default balance.
    #[default]
    Medium,
    /// Slow, smaller.
    Slow,
    /// The slowest, smallest.
    Slowest,
}

impl Speed {
    /// x264 and x265's preset.
    fn x26x(self) -> &'static str {
        match self {
            Speed::Fastest => "veryfast",
            Speed::Fast => "fast",
            Speed::Medium => "medium",
            Speed::Slow => "slow",
            Speed::Slowest => "veryslow",
        }
    }

    /// SVT-AV1's preset, 0 (slowest) to 13.
    fn svt(self) -> &'static str {
        match self {
            Speed::Fastest => "12",
            Speed::Fast => "10",
            Speed::Medium => "8",
            Speed::Slow => "5",
            Speed::Slowest => "2",
        }
    }

    /// NVENC's preset, p1 (fastest) to p7.
    fn nvenc(self) -> &'static str {
        match self {
            Speed::Fastest => "p1",
            Speed::Fast => "p3",
            Speed::Medium => "p4",
            Speed::Slow => "p6",
            Speed::Slowest => "p7",
        }
    }

    /// libvpx's `-cpu-used`, 0 (slowest) to 8.
    fn vpx(self) -> &'static str {
        match self {
            Speed::Fastest => "8",
            Speed::Fast => "5",
            Speed::Medium => "3",
            Speed::Slow => "1",
            Speed::Slowest => "0",
        }
    }
}

/// `[[studio.videos.presets]]`: one kind of job people may run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preset {
    /// Its id ([`valid_slug`]).
    pub id: String,
    /// The name people read.
    pub name: String,
    /// What it does.
    pub kind: JobKind,
    /// The video codec (not for a thumbnail).
    #[serde(default)]
    pub video: Option<VideoCodec>,
    /// The quality: the constant rate factor (0 to 51 for H.264, H.265 and
    /// NVENC, 0 to 63 for AV1 and VP9; lower is better). The encoder's own
    /// default when absent.
    #[serde(default)]
    pub quality: Option<u32>,
    /// The encoder's speed.
    #[serde(default)]
    pub speed: Speed,
    /// The tallest the result may be, in pixels, keeping the aspect ratio
    /// (not with `video = "copy"`).
    #[serde(default)]
    pub max_height: Option<u32>,
    /// The audio codec (not for a thumbnail).
    #[serde(default)]
    pub audio: Option<AudioCodec>,
    /// The audio's bit rate, in kbit/s (32 to 512).
    #[serde(default)]
    pub audio_kbps: Option<u32>,
    /// The file it writes (not for a thumbnail).
    #[serde(default)]
    pub container: Option<Container>,
    /// Processors it asks the scheduler for, in thousandths.
    #[serde(default = "default_cpu")]
    pub cpu_millis: u64,
    /// Memory it asks for, in MiB.
    #[serde(default = "default_memory")]
    pub memory_mb: u64,
    /// Scratch disk it asks for, in MiB.
    #[serde(default = "default_disk")]
    pub disk_mb: u64,
    /// GPUs it asks for (0 or 1); NVENC needs one.
    #[serde(default)]
    pub gpus: u32,
    /// The longest it may run, in minutes.
    #[serde(default = "default_timeout")]
    pub timeout_minutes: u64,
}

fn default_cpu() -> u64 {
    2000
}
fn default_memory() -> u64 {
    2048
}
fn default_disk() -> u64 {
    10 * 1024
}
fn default_timeout() -> u64 {
    120
}

impl Preset {
    /// Checks the preset's own rules.
    ///
    /// # Errors
    ///
    /// A sentence that says what is wrong, without the preset's place.
    pub fn validate(&self) -> Result<(), String> {
        if !valid_slug(&self.id) {
            return Err(
                "id is not a valid id: a lowercase letter, then lowercase letters, digits and -"
                    .into(),
            );
        }
        if self.name.trim().is_empty() || self.name.chars().count() > 120 {
            return Err("name must have 1 to 120 characters".into());
        }
        let thumbnail = self.kind == JobKind::Thumbnail;
        match (thumbnail, self.video, self.audio, self.container) {
            (true, None, None, None) => {}
            (true, ..) => return Err("a thumbnail takes no video, audio or container".into()),
            (false, Some(_), Some(_), Some(_)) => {}
            (false, ..) => return Err("video, audio and container are required".into()),
        }
        let video = self.video;
        if let Some(quality) = self.quality {
            let max = match video {
                Some(VideoCodec::Av1 | VideoCodec::Vp9) => 63,
                Some(VideoCodec::Copy) => {
                    return Err("quality does not apply to video = \"copy\"".into())
                }
                // A thumbnail's JPEG quality, 2 (best) to 31.
                None => 31,
                _ => 51,
            };
            if quality > max || (thumbnail && quality < 2) {
                return Err(format!(
                    "quality must be from {} to {max}",
                    u32::from(thumbnail) * 2
                ));
            }
        }
        if let Some(height) = self.max_height {
            if video == Some(VideoCodec::Copy) {
                return Err("max_height does not apply to video = \"copy\"".into());
            }
            if !(16..=8640).contains(&height) || height % 2 != 0 {
                return Err("max_height must be an even number from 16 to 8640".into());
            }
        }
        if let Some(kbps) = self.audio_kbps {
            if !matches!(self.audio, Some(AudioCodec::Aac | AudioCodec::Opus)) {
                return Err("audio_kbps applies only to aac and opus".into());
            }
            if !(32..=512).contains(&kbps) {
                return Err("audio_kbps must be from 32 to 512".into());
            }
        }
        if self.container == Some(Container::Webm) {
            let video_ok = matches!(video, Some(VideoCodec::Vp9 | VideoCodec::Av1));
            let audio_ok = matches!(self.audio, Some(AudioCodec::Opus | AudioCodec::None));
            if !video_ok || !audio_ok {
                return Err("webm takes vp9 or av1 video, and opus or no audio".into());
            }
        }
        let nvenc = matches!(video, Some(VideoCodec::H264Nvenc | VideoCodec::HevcNvenc));
        if self.gpus > 1 || (nvenc && self.gpus != 1) {
            return Err("gpus must be 0 or 1, and 1 for an NVENC codec".into());
        }
        if self.cpu_millis == 0 || self.memory_mb == 0 || self.disk_mb == 0 {
            return Err("cpu_millis, memory_mb and disk_mb must be more than 0".into());
        }
        if !(1..=TIMEOUT_MAX_MINUTES).contains(&self.timeout_minutes) {
            return Err(format!(
                "timeout_minutes must be from 1 to {TIMEOUT_MAX_MINUTES}"
            ));
        }
        Ok(())
    }
}

/// `[studio.videos]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideosSettings {
    /// The container image with FFmpeg in it, as a profile of the pool
    /// allows it (`jrottenberg/ffmpeg:9.1-ubuntu2404`, whose entry point is
    /// `ffmpeg`).
    #[serde(default)]
    pub image: Option<String>,
    /// The program to run in the image, when its entry point is not
    /// `ffmpeg` (`ffmpeg` or `/usr/local/bin/ffmpeg`).
    #[serde(default)]
    pub program: Option<String>,
    /// The `[pool.profiles.<name>]` video jobs run under.
    #[serde(default)]
    pub profile: Option<String>,
    /// What people may run.
    #[serde(default)]
    pub presets: Vec<Preset>,
}

impl VideosSettings {
    /// Whether video jobs can run: an image, a profile and a preset.
    #[must_use]
    pub fn configured(&self) -> bool {
        self.image.is_some() && self.profile.is_some() && !self.presets.is_empty()
    }

    /// Checks every preset, and that ids are unique.
    ///
    /// # Errors
    ///
    /// A sentence that names the key at fault.
    pub fn validate(&self) -> Result<(), String> {
        let mut seen = std::collections::BTreeSet::new();
        for (index, preset) in self.presets.iter().enumerate() {
            preset
                .validate()
                .map_err(|error| format!("studio.videos.presets[{index}]: {error}"))?;
            if !seen.insert(preset.id.as_str()) {
                return Err(format!(
                    "studio.videos.presets[{index}].id \"{}\" is used twice",
                    preset.id
                ));
            }
        }
        if let Some(program) = &self.program {
            if program.is_empty()
                || program.starts_with('-')
                || program.chars().any(char::is_whitespace)
            {
                return Err("studio.videos.program must be a program's name or path".into());
            }
        }
        Ok(())
    }
}

/// Where a job's source comes from: a bundle of the pool, and the file in
/// it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// The bundle's SHA-256, in hexadecimal.
    pub bundle: String,
    /// The file in the bundle, as a relative path.
    pub file: String,
}

/// `POST /api/v1/studio/videos`: a preset applied to a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VideoRequest {
    /// The preset's id.
    pub preset: String,
    /// The source.
    pub source: Source,
    /// For a cut: where it starts, in milliseconds.
    #[serde(default)]
    pub start_ms: Option<u64>,
    /// For a cut: where it ends, in milliseconds.
    #[serde(default)]
    pub end_ms: Option<u64>,
    /// For a thumbnail: the moment, in milliseconds.
    #[serde(default)]
    pub at_ms: Option<u64>,
}

/// Whether `file` may name a source: a relative path, without `..`, a
/// leading `-`, `%`, `:`, `\` or control characters, at most 255 bytes.
#[must_use]
pub fn valid_source_file(file: &str) -> bool {
    !file.is_empty()
        && file.len() <= 255
        && !file.starts_with(['/', '-'])
        && !file
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        && !file
            .chars()
            .any(|c| c.is_control() || matches!(c, '%' | ':' | '\\'))
}

/// A time as FFmpeg reads it: seconds with milliseconds, `83.250`.
fn seconds(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// The name of the result: the source's name without its extension, made
/// of safe characters, then the preset's id.
fn output_name(file: &str, preset: &str, extension: &str) -> String {
    let base = file.rsplit('/').next().unwrap_or(file);
    let stem = base.rsplit_once('.').map_or(base, |(stem, _)| stem);
    let mut clean: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(100)
        .collect();
    if clean.is_empty() || clean.starts_with(['_', '-']) {
        clean.insert_str(0, "video");
    }
    format!("{clean}-{preset}.{extension}")
}

/// FFmpeg's arguments for `preset` applied to `request`, built from typed
/// values only.
///
/// # Errors
///
/// A sentence that says which value is wrong.
pub fn arguments(preset: &Preset, request: &VideoRequest) -> Result<Vec<String>, String> {
    if !valid_source_file(&request.source.file) {
        return Err("the source file must be a plain relative path in the bundle".into());
    }
    let mut args: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-y",
        "-nostats",
        "-progress",
        "pipe:1",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    let mut push = |items: &[&str]| args.extend(items.iter().map(ToString::to_string));
    match preset.kind {
        JobKind::Cut => {
            let (Some(start), Some(end)) = (request.start_ms, request.end_ms) else {
                return Err("a cut needs start_ms and end_ms".into());
            };
            if end <= start {
                return Err("end_ms must come after start_ms".into());
            }
            if request.at_ms.is_some() {
                return Err("a cut takes no at_ms".into());
            }
            push(&["-ss", &seconds(start), "-to", &seconds(end)]);
        }
        JobKind::Thumbnail => {
            if request.start_ms.is_some() || request.end_ms.is_some() {
                return Err("a thumbnail takes at_ms, not start_ms or end_ms".into());
            }
            push(&["-ss", &seconds(request.at_ms.unwrap_or(0))]);
        }
        JobKind::Transcode => {
            if request.start_ms.is_some() || request.end_ms.is_some() || request.at_ms.is_some() {
                return Err("a transcode takes no times".into());
            }
        }
    }
    let input = format!("{WORK}/{SOURCE_DIR}/{}", request.source.file);
    push(&["-i", &input]);
    let scale = preset
        .max_height
        .map(|height| format!("scale=-2:'min({height},ih)'"));
    if preset.kind == JobKind::Thumbnail {
        push(&["-frames:v", "1"]);
        let quality = preset.quality.unwrap_or(2).to_string();
        push(&["-q:v", &quality]);
        if let Some(scale) = &scale {
            push(&["-vf", scale]);
        }
        let out = format!(
            "{WORK}/{OUTPUT_DIR}/{}",
            output_name(&request.source.file, &preset.id, "jpg")
        );
        push(&["-update", "1", &out]);
        return Ok(args);
    }
    let (Some(video), Some(audio), Some(container)) =
        (preset.video, preset.audio, preset.container)
    else {
        return Err("the preset has no video, audio or container".into());
    };
    let quality = preset.quality.map(|q| q.to_string());
    match video {
        VideoCodec::Copy => push(&["-c:v", "copy"]),
        VideoCodec::H264 | VideoCodec::H265 => {
            let codec = if video == VideoCodec::H264 {
                "libx264"
            } else {
                "libx265"
            };
            push(&[
                "-c:v",
                codec,
                "-preset",
                preset.speed.x26x(),
                "-pix_fmt",
                "yuv420p",
            ]);
            if let Some(quality) = &quality {
                push(&["-crf", quality]);
            }
        }
        VideoCodec::Av1 => {
            push(&[
                "-c:v",
                "libsvtav1",
                "-preset",
                preset.speed.svt(),
                "-pix_fmt",
                "yuv420p",
            ]);
            if let Some(quality) = &quality {
                push(&["-crf", quality]);
            }
        }
        VideoCodec::Vp9 => {
            push(&[
                "-c:v",
                "libvpx-vp9",
                "-b:v",
                "0",
                "-cpu-used",
                preset.speed.vpx(),
                "-row-mt",
                "1",
            ]);
            push(&["-crf", quality.as_deref().unwrap_or("32")]);
        }
        VideoCodec::H264Nvenc | VideoCodec::HevcNvenc => {
            let codec = if video == VideoCodec::H264Nvenc {
                "h264_nvenc"
            } else {
                "hevc_nvenc"
            };
            push(&[
                "-c:v",
                codec,
                "-preset",
                preset.speed.nvenc(),
                "-rc",
                "vbr",
                "-b:v",
                "0",
            ]);
            if let Some(quality) = &quality {
                push(&["-cq", quality]);
            }
        }
    }
    if let Some(scale) = &scale {
        push(&["-vf", scale]);
    }
    let kbps = format!("{}k", preset.audio_kbps.unwrap_or(128));
    match audio {
        AudioCodec::Aac => push(&["-c:a", "aac", "-b:a", &kbps]),
        AudioCodec::Opus => push(&["-c:a", "libopus", "-b:a", &kbps]),
        AudioCodec::Copy => push(&["-c:a", "copy"]),
        AudioCodec::None => push(&["-an"]),
    }
    if container == Container::Mp4 {
        push(&["-movflags", "+faststart"]);
    }
    let out = format!(
        "{WORK}/{OUTPUT_DIR}/{}",
        output_name(&request.source.file, &preset.id, container.extension())
    );
    push(&[&out]);
    Ok(args)
}

/// The pool task for `request`, under the settings' image, program and
/// profile: its source as an input, its result as artifacts, its needs
/// from the preset. It names no machine.
///
/// # Errors
///
/// A sentence that says what is wrong: the part not configured, an unknown
/// preset, a source that is not a bundle's digest, or a value of
/// [`arguments`].
pub fn job_request(
    settings: &VideosSettings,
    request: &VideoRequest,
) -> Result<TaskRequest, String> {
    let (Some(image), Some(profile)) = (&settings.image, &settings.profile) else {
        return Err("video jobs are not configured: set [studio.videos] image and profile".into());
    };
    let Some(preset) = settings
        .presets
        .iter()
        .find(|preset| preset.id == request.preset)
    else {
        return Err(format!(
            "no preset \"{}\"",
            request
                .preset
                .chars()
                .filter(|c| !c.is_control())
                .take(40)
                .collect::<String>()
        ));
    };
    let digest: Digest = format!("sha256:{}", request.source.bundle)
        .parse()
        .map_err(|_| {
            "source.bundle must be a SHA-256: 64 lowercase hexadecimal digits".to_string()
        })?;
    let mut container = ContainerSpec::new(image);
    container.command.clone_from(&settings.program);
    container.args = arguments(preset, request)?;
    let mut task = TaskRequest::new(
        &format!("video-{}", preset.id),
        TASK_KIND,
        profile,
        TaskSpec::Container(container),
    );
    task.inputs = vec![Input::Bundle {
        digest,
        path: Some(SOURCE_DIR.into()),
    }];
    task.artifacts = Some(OUTPUT_DIR.into());
    task.requirements.cpu_millis = preset.cpu_millis;
    task.requirements.memory_bytes = preset.memory_mb << 20;
    task.requirements.disk_bytes = preset.disk_mb << 20;
    task.requirements.timeout_seconds = preset.timeout_minutes * 60;
    if preset.gpus > 0 {
        task.requirements.gpu = Some(GpuRequest {
            count: preset.gpus,
            vendor: None,
            min_memory_bytes: None,
        });
    }
    task.retry = RetryPolicy::Idempotent;
    task.priority = Priority::Batch;
    Ok(task)
}

/// How far a running job got, read from FFmpeg's `-progress` lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// How much of the source it has written, in milliseconds.
    pub done_ms: u64,
    /// How long the result will be, when known (a cut).
    pub total_ms: Option<u64>,
}

impl Progress {
    /// From 0 to 100, when the total is known.
    #[must_use]
    pub fn percent(&self) -> Option<u8> {
        let total = self.total_ms.filter(|total| *total > 0)?;
        let percent = (self.done_ms.min(total) * 100) / total;
        u8::try_from(percent).ok()
    }
}

/// The last `out_time_us` FFmpeg wrote in `output`, in milliseconds
/// (`out_time_ms` holds microseconds too, a known quirk, and is not used).
#[must_use]
pub fn last_progress(output: &str) -> Option<u64> {
    output
        .lines()
        .rev()
        .find_map(|line| {
            line.trim()
                .strip_prefix("out_time_us=")?
                .trim()
                .parse::<u64>()
                .ok()
        })
        .map(|us| us / 1000)
}

#[cfg(test)]
mod tests;
