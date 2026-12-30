# zerus-client-media

Voice and round video capture for the Tauri client's `media` and `video`
features (`client/src-tauri`). The recordings stay in Rust: the voice driver in
`client/core` hands them to the voice composer, and the webview only gets the
controls' state, the level and raw preview frames.

| Part | Platforms | What it does |
| --- | --- | --- |
| `Recorder` | all (cpal) | Microphone capture as 16 kHz mono PCM through the core's `PcmConverter`, the level about 30 times a second, Qt's 120 s limit and texts |
| `video::linux` | Linux (`video`) | Round video through GStreamer: PipeWire's camera where it runs, otherwise V4L2; H.264 and AAC encoders found at run time |
| `video::macos` | macOS (`video`) | Round video through AVFoundation: a capture session feeding an AVAssetWriter |
| `video::windows` | Windows (`video`) | Round video through Media Foundation: a source reader and a sink writer |

Every recorder follows Qt's `RoundVideoRecorder`: H.264 at 700 kbit/s and 24
fps in MP4, the camera format closest to 640x480 at 15 fps or more, a stop at
59 s or 10 MiB less 128 KiB, a square 240 px JPEG preview and a 160 px poster
of at most 8 KiB. The microphone feeds both the AAC track and the PCM the
speech computer transcribes, so nothing is decoded afterwards.

## Windows microphone startup

Voice and round video share one WASAPI input worker. The eight-second
startup budget covers format lookup, opening the stream and receiving the
first audio buffer. The desktop pins the selected capture endpoint and
asks a short-lived copy of the running executable for its format. That role
runs before GUI startup, reads only the endpoint ID over a pipe, and never
opens a capture stream. The original process checks the returned ID, sample
rate, channel count and sample type before starting the microphone.

The format query has a four-second timeout within the startup budget.
If Windows stalls during format discovery, the cancellable runner ends
and waits for that child. A new explicit recording can then try the same
input or another microphone. No fallback or automatic retry is attempted.
Only the first audio buffer puts the composer in Recording. Cancellation
or timeout closes the callback gate.

On stop, the recorder waits up to one second for device release. If a
driver stalls inside stream construction or teardown, another attempt
reports that the device is busy until the original worker exits. The caller
can still use the composer. Zerus never restarts Windows Audio or force-stops
a driver thread.

The device tests simulate stalls without using a microphone. On Windows,
include the synthetic Media Foundation round trip while excluding the
separate live format check.

```sh
cargo test --locked --manifest-path client/media/Cargo.toml --features video --lib -- --include-ignored --skip consecutive_format_checks_release_the_device_without_recording
```

On a private Windows desktop, set `ZERUS_TEST_FORMAT_APP` to an absolute
path to the matching media-enabled Windows executable. The following test
checks cancellation, queries up to two real inputs and repeats the first. It never records.
The output distinguishes available, timed out and refused inputs. A pass
proves that each check settled and released the slot, even if Windows
cannot supply a format.

```sh
cargo test --locked --manifest-path client/media/Cargo.toml --lib consecutive_format_checks_release_the_device_without_recording -- --ignored --nocapture
```

## Deviations from Qt

- **Windows AAC is 96 kbit/s, not 64.** Media Foundation's AAC encoder accepts
  only 96, 128, 160 or 192 kbit/s (`MF_MT_AUDIO_AVG_BYTES_PER_SECOND` of 12000,
  16000, 20000 or 24000), so the Windows audio track uses the lowest, 96 kbit/s.
  Linux and macOS keep Qt's 64 kbit/s. Do not set the Windows rate back to 64:
  the sink writer refuses the media type.

## Building

Linux needs the ALSA development package for any build of this crate, and the
GStreamer development packages for `--features video`. At run time, Linux
video needs an H.264 encoder (x264, OpenH264 or VA-API), an AAC encoder
(`avenc_aac`, `fdkaacenc` or `voaacenc`), `mp4mux` and `jpegenc`;
`video_reason()` names what is missing. `tests/video_linux.rs` records a test
pattern and a test tone, so it opens no camera or microphone.
