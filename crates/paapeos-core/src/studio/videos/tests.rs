use super::*;
use crate::pool::RunnerKind;

const BUNDLE: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn preset(kind: JobKind) -> Preset {
    let media = kind != JobKind::Thumbnail;
    Preset {
        id: "web-720".into(),
        name: "Web, 720p".into(),
        kind,
        video: media.then_some(VideoCodec::H264),
        quality: Some(if media { 23 } else { 3 }),
        speed: Speed::Fast,
        max_height: Some(720),
        audio: media.then_some(AudioCodec::Aac),
        audio_kbps: media.then_some(160),
        container: media.then_some(Container::Mp4),
        cpu_millis: 4000,
        memory_mb: 4096,
        disk_mb: 20_480,
        gpus: 0,
        timeout_minutes: 90,
    }
}

fn settings(presets: Vec<Preset>) -> VideosSettings {
    VideosSettings {
        image: Some("registry.example.org/ffmpeg:9.1".into()),
        program: None,
        profile: Some("studio".into()),
        presets,
    }
}

fn request(preset: &str, file: &str) -> VideoRequest {
    VideoRequest {
        preset: preset.into(),
        source: Source {
            bundle: BUNDLE.into(),
            file: file.into(),
        },
        start_ms: None,
        end_ms: None,
        at_ms: None,
    }
}

#[test]
fn a_transcode_is_built_from_typed_values_only() {
    let args = arguments(
        &preset(JobKind::Transcode),
        &request("web-720", "trip/Day 1.MOV"),
    )
    .unwrap();
    assert_eq!(
        args,
        [
            "-hide_banner",
            "-nostdin",
            "-y",
            "-nostats",
            "-progress",
            "pipe:1",
            "-i",
            "/work/in/trip/Day 1.MOV",
            "-c:v",
            "libx264",
            "-preset",
            "fast",
            "-pix_fmt",
            "yuv420p",
            "-crf",
            "23",
            "-vf",
            "scale=-2:'min(720,ih)'",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-movflags",
            "+faststart",
            "/work/out/Day_1-web-720.mp4",
        ]
    );
}

#[test]
fn a_cut_and_a_thumbnail_take_their_times() {
    let mut cut = request("web-720", "clip.mkv");
    cut.start_ms = Some(61_500);
    cut.end_ms = Some(90_000);
    let args = arguments(&preset(JobKind::Cut), &cut).unwrap();
    let joined = args.join(" ");
    assert!(
        joined.contains("-ss 61.500 -to 90.000 -i /work/in/clip.mkv"),
        "{joined}"
    );
    cut.end_ms = Some(1000);
    assert!(arguments(&preset(JobKind::Cut), &cut)
        .unwrap_err()
        .contains("after"));
    cut.end_ms = None;
    assert!(arguments(&preset(JobKind::Cut), &cut).is_err());

    let mut still = request("web-720", "clip.mkv");
    still.at_ms = Some(5_000);
    let joined = arguments(&preset(JobKind::Thumbnail), &still)
        .unwrap()
        .join(" ");
    assert!(joined.ends_with("-ss 5.000 -i /work/in/clip.mkv -frames:v 1 -q:v 3 -vf scale=-2:'min(720,ih)' -update 1 /work/out/clip-web-720.jpg"), "{joined}");
}

#[test]
fn a_source_cannot_smuggle_an_option_a_protocol_or_a_pattern() {
    for bad in [
        "-f lavfi",
        "../etc/passwd",
        "/etc/passwd",
        "concat:a|b",
        "img%03d.png",
        "a\\b",
        "a\nb",
        "",
        "a//b",
        "./a",
    ] {
        assert!(!valid_source_file(bad), "{bad:?}");
        assert!(arguments(&preset(JobKind::Transcode), &request("web-720", bad)).is_err());
    }
    let mut transcode = request("web-720", "a.mov");
    transcode.at_ms = Some(1);
    assert!(arguments(&preset(JobKind::Transcode), &transcode).is_err());
}

#[test]
fn every_codec_maps_to_its_encoder() {
    let mut p = preset(JobKind::Transcode);
    let cases = [
        (
            VideoCodec::H265,
            Container::Mkv,
            AudioCodec::Copy,
            "-c:v libx265",
        ),
        (
            VideoCodec::Av1,
            Container::Webm,
            AudioCodec::Opus,
            "-c:v libsvtav1 -preset 10",
        ),
        (
            VideoCodec::Vp9,
            Container::Webm,
            AudioCodec::None,
            "-c:v libvpx-vp9 -b:v 0 -cpu-used 5",
        ),
        (
            VideoCodec::Copy,
            Container::Mkv,
            AudioCodec::Copy,
            "-c:v copy -c:a copy",
        ),
    ];
    for (video, container, audio, expected) in cases {
        p.video = Some(video);
        p.container = Some(container);
        p.audio = Some(audio);
        p.audio_kbps = matches!(audio, AudioCodec::Aac | AudioCodec::Opus).then_some(96);
        p.max_height = (video != VideoCodec::Copy).then_some(720);
        p.quality = (video != VideoCodec::Copy).then_some(30);
        assert!(p.validate().is_ok(), "{video:?}: {:?}", p.validate());
        let joined = arguments(&p, &request("web-720", "a.mov"))
            .unwrap()
            .join(" ");
        assert!(joined.contains(expected), "{joined}");
    }
    p.video = Some(VideoCodec::H264Nvenc);
    p.container = Some(Container::Mp4);
    p.audio = Some(AudioCodec::Aac);
    p.quality = Some(30);
    assert!(p.validate().unwrap_err().contains("gpus"));
    p.gpus = 1;
    assert!(p.validate().is_ok());
    let joined = arguments(&p, &request("web-720", "a.mov"))
        .unwrap()
        .join(" ");
    assert!(
        joined.contains("-c:v h264_nvenc -preset p3 -rc vbr -b:v 0 -cq 30"),
        "{joined}"
    );
}

#[test]
fn presets_are_checked() {
    let mut p = preset(JobKind::Transcode);
    p.container = Some(Container::Webm);
    assert!(p.validate().unwrap_err().contains("webm"));
    p = preset(JobKind::Transcode);
    p.quality = Some(52);
    assert!(p.validate().is_err());
    p = preset(JobKind::Thumbnail);
    p.video = Some(VideoCodec::H264);
    assert!(p.validate().is_err());
    p = preset(JobKind::Transcode);
    p.video = Some(VideoCodec::Copy);
    assert!(p.validate().unwrap_err().contains("copy"));
    let twice = settings(vec![preset(JobKind::Cut), preset(JobKind::Cut)]);
    assert!(twice.validate().unwrap_err().contains("twice"));
}

#[test]
fn a_job_is_a_pool_task_that_names_no_machine() {
    let settings = settings(vec![preset(JobKind::Transcode)]);
    let task = job_request(&settings, &request("web-720", "a.mov")).unwrap();
    assert!(task.validate().is_ok(), "{:?}", task.validate());
    assert_eq!(task.kind, TASK_KIND);
    assert_eq!(task.profile, "studio");
    assert_eq!(task.artifacts.as_deref(), Some("out"));
    assert_eq!(task.requirements.cpu_millis, 4000);
    assert_eq!(task.requirements.memory_bytes, 4096 << 20);
    assert_eq!(task.requirements.timeout_seconds, 90 * 60);
    assert!(task.requirements.labels.is_empty());
    assert!(matches!(&task.inputs[0], Input::Bundle { path: Some(path), .. } if path == "in"));
    let TaskSpec::Container(container) = &task.spec else {
        panic!("a container")
    };
    assert_eq!(container.image, "registry.example.org/ffmpeg:9.1");
    assert_eq!(container.command, None);
    let tasked = crate::pool::Task::new(
        crate::pool::TaskId(1),
        task.clone(),
        task.requirements.clone(),
        "op",
        1,
    );
    assert!(!RunnerKind::Cluster.takes(&tasked));
    let mut bad = request("web-720", "a.mov");
    bad.source.bundle = "nope".into();
    assert!(job_request(&settings, &bad)
        .unwrap_err()
        .contains("SHA-256"));
    assert!(job_request(&settings, &request("other", "a.mov"))
        .unwrap_err()
        .contains("no preset"));
    assert!(
        job_request(&VideosSettings::default(), &request("web-720", "a.mov"))
            .unwrap_err()
            .contains("not configured")
    );
}

#[test]
fn progress_is_read_from_the_last_report() {
    let output = "frame=10\nout_time_us=1500000\nout_time_ms=1500000\nprogress=continue\nout_time_us=3000000\nprogress=continue\n";
    assert_eq!(last_progress(output), Some(3000));
    assert_eq!(last_progress("nothing"), None);
    let progress = Progress {
        done_ms: 3000,
        total_ms: Some(12_000),
    };
    assert_eq!(progress.percent(), Some(25));
    assert_eq!(
        Progress {
            done_ms: 1,
            total_ms: None
        }
        .percent(),
        None
    );
}
