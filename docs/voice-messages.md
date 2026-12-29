# Persistent voice messages

## Starting a Codex conversation by voice

On desktop, finish the startup prompts in a new Codex session. As soon as
the terminal accepts its first message, **Voice** can start the conversation.
You can use a speech profile or, when available, confirm **Codex / Direct
audio**. No introductory text is needed. The first recording appears in
Activity and follows the conversation once Codex confirms it.

The session computer must support first voice messages. An older host,
a resumed session or a fork still needs a confirmed conversation. If a
different prompt starts the conversation while you record, Zerus keeps the
preview and will not send it to the new destination.

## Direct Codex audio preview

On the computer that runs Codex, enable **Settings → Voice input → Direct
audio for new Codex sessions (preview)** or run `hgs voice codex-direct enable`.
Use `status` to inspect the preference and `disable` to remove it. It starts
off. Changing this setting does not restart a session. Start a fresh tracked
Codex session on Linux, macOS or Windows and complete its normal startup and hook
review. At the first prompt or later, use **Stop and preview** and choose
**Codex / Direct audio** from the recording menu in the editor. Check the
computer, account and model in the confirmation for each recording.

An existing speech choice remains selected. With no saved selection, direct
audio can be offered first. The choice of direct audio belongs to that
recording. The model receives the WAV with a short display label. Codex may
include it in subsequent context. There may be no transcript. Zerus keeps
the playable original. Video stays in Zerus and only its sound can go to the
model. Draft dictation still needs a speech profile.

The preview covers the built-in ChatGPT route for `gpt-6.3-astra` with
confirmed audio input. It requires a compatible native executable and launch
arguments. Custom endpoints (including Routim), resumed terminals, other
models and Claude Code retain the existing recognition path. Existing
processing profiles can always be used instead. No recording switches
destinations automatically after a send.

On Windows, use a native `codex.exe` on PATH that supports `--remote` and
`--remote-auth-token-env`. A Node or batch launcher keeps the normal terminal
and speech profiles. Sign in to Codex with ChatGPT on the computer running the
session. A Windows client viewing a session on another computer uses the
capabilities of that session's host.

A supervised Codex App Server owns the thread and communicates over stdio.
On Linux and macOS the display connects through a private Unix socket. On
Windows the supervisor binds an exclusive loopback port for one display. It
checks the connecting process against the live child handle and verifies a
per-launch bearer before upgrading the connection. The bearer goes only to
the display environment. The voice worker uses a separate local named pipe
bound to the supervisor PID, process creation time and run generation.
Only the display client writes to the terminal. Zerus discards the private server's standard error stream so that
tool diagnostics cannot overwrite the composer. Protocol errors still travel
through the server connection. The voice worker supplies only a
stored request ID. The supervisor checks the account, model, session, queue,
terminal draft and original bytes before reserving a single offer. Cancellation
is available while waiting. A matching turn receipt and an exact user item
echo prove native submission. This does not prove model comprehension.
Losing that proof after an offer leaves delivery uncertain. Restart, polling
and repeated submission of the same ID cannot issue a second offer.

## Video messages and recording controls

Owner direction (2026-10-16, zerus-eo7j): video messages retain the recording
in conversation history and deliver its recognized speech to the agent.

When switching sessions the newest composer takes priority. If the selection
changes while the desktop checks it, Zerus refreshes the binding automatically.
Each successful binding returns the current controls even when reopening the
same conversation. Automatic retries only refresh the selected session. They
cannot start capture, change the speech provider or resend audio.

Desktop controls (owner revision 2026-10-17, zerus-0dwp) start recording with a
normal click on **Voice** or **Video**. The adjacent icon immediately to its right
switches microphone/camera mode without opening a device and remembers the mode
on this computer. During recording, Space follows the main button. The sending
mode in **Settings > Voice input > Sending recordings** applies to new recordings
on this device. The setting preserves the existing preview preference.

- **Automatically** (default) starts a three-second countdown when you finish
  a single recording in an empty editor. No further Send click is needed.
- **After review** keeps a preview until you press **Send**.

Sending a saved draft starts immediately after any required confirmation.
This includes pressing **Send** or Enter after stopping an automatic countdown.
Zerus still checks the recipient and provider and saves the delivery attempt
before contacting the service.

The automatic countdown starts after saving the draft and obtaining any required
confirmation. For one automatic voice recording, Space or **Finish** puts the
waveform in Activity immediately. The ring and seconds appear inside **Stop**
beside the waveform. The same row stays visible through submission and the
host receipt. Video keeps its countdown in the editor.
Clicking **Stop** or pressing Escape returns the recording to the editor
without sending it. Playing or seeking during the countdown also stops the
send and opens the draft player. During capture, **Stop and preview** and Escape also
keep a preview. The trash button stops capture or the countdown before asking
for confirmation. **Keep draft** retains a preview without restarting
the timer. The time limit always keeps a preview.

A countdown belongs to one send attempt. Selecting another session finishes
an active countdown immediately. Zerus rechecks the original conversation,
draft and provider before sending. If transcription is still running, the
original session keeps the whole message. A failure identifies that session.
Returning to it while sending does not start a second request. Up to four
sends can run at once per editor. Further attempts keep the draft for review.

Switching with a stopped timer or an ordinary preview leaves a draft.
Changing window focus, refreshing status or saving a draft never triggers
an early send. The countdown never survives a restart. Key repeat cannot
start another capture or submit a saved preview.

Switching applications or minimizing the desktop window leaves capture running.
Unmodified Space and Escape stay local to Zerus. **Settings > Voice input >
This device > Global recording shortcuts** offers four choices.

- **Off** is the default.
- **Ctrl+Space to preview** always saves a draft.
- **Ctrl+Alt+Shift+Space to preview** (Control+Option+Shift+Space on macOS)
  retains the original shortcut for people who already enabled it.
- **Send or preview** requests Ctrl+Space for the main action
  and Ctrl+Esc for preview. Selecting this mode explicitly allows sending
  from other apps in automatic mode.

The settings page shows the assigned keys in action order or an error.
Linux negotiates them through the desktop portal. A recording starts only
in Zerus. Global commands require exactly one active recording or countdown.
The preview shortcut also stops a countdown.

The button beside the microphone shows how many recordings are attached to
this draft. Its tooltip and the list header include their total duration.
The editor and toolbar keep the same layout. A check in the status line
means the recording is attached and waiting for **Send**. Open the list to stop the countdown and review
up to five clips above the editor. Each has
playback, transcript and deletion controls. The list stays open when you
cancel a deletion or remove one of several recordings. Removing the last
recording closes the list. Only one transcript expands at a time.
Opening a transcript requests recognition from the selected service
without contacting the agent. Closing the list stops playback. The recording
menu holds provider selection, refresh and details.

Editing text, adding files or recording another clip stops the countdown. Press **Send**
or Enter to send the combined message. Zerus immediately requests the
missing transcripts in recording order. An interrupted speech job is checked
by its saved job ID. A failed transcription keeps all clips, text and files.
Changing the original draft or its recipient invalidates the pending send.
Direct audio remains a standalone mode.

On desktop, the live camera floats above the editor only while recording.
Once saved, a video replaces the camera button with a play button and its
duration. Open it to stop the countdown, play or seek through the video,
or delete it with confirmation. Closing the player stops playback and keeps
the draft. Speech options are in the same menu as for voice recordings.
**Send video** and its automatic countdown share the normal send button.
Adding text or files before or after recording keeps the video for review.
Open the video to request or read its transcript. **Send** or Enter sends the
text, files, transcript and original MP4 together. The speech service receives
only the audio. The agent can access the MP4 as an ordinary attachment.

A combined desktop message contains up to five audio recordings or one
video. The regular message queue or direct send receives one request with
the text, transcript sections, files and original WAVs or MP4.
The 64 KiB text limit includes transcripts. The 32 files and 20 MiB combined
limit include recordings. Activity groups the complete receipt as one message.
When Codex echoes the same submission, Activity keeps the original card
with its text, files and player. A short transcript for a single voice note
appears below the player. Use the transcript button to collapse it or to
open a longer transcript or an individual transcript in a series.
Copying the message includes the text and transcripts without generated labels.
Older clients can read the transcript text and open the attached recordings. A receipt
with incomplete metadata keeps the text visible.

For a reviewed standalone recording, Activity shows the message on host acceptance. The elapsed time describes
progress and never enables recovery. A missing provider requires a choice or
refresh. When acceptance is unknown, Check queries the original request.
Retry requires a verified refusal. Unconfirmed delivery of recognized text
to the agent remains a separate warning and never triggers another send.

Android controls follow Telegram Android
[`f32ffeec763f`](https://github.com/DrKLO/Telegram/blob/f32ffeec763f0bdbf4bec25b52d654f77bff733d/TMessagesProj/src/main/java/org/telegram/ui/Components/ChatActivityEnterView.java#L3059-L3220).
A short press switches microphone/camera mode without opening a device. Holding
starts the selected capture after a short threshold. Releasing an owned,
unlocked recording requests sending by default. A left drag cancels and an upward
drag locks. A locked recording continues after release, with separate
Stop/preview, Send and Cancel controls.

On Android, **Preview before sending** in Voice settings retains both audio
and video for review and a separate **Send** on release. The device-local
preference defaults off and is captured at recording start. Changing this
setting cannot send an existing recording.
On both platforms,
system cancellation, lost focus, navigation, permission callbacks and capture
limits cannot submit. Completed, explicitly stopped recordings retain a preview. Provider discovery cannot
silently resume a deferred send, and cold-context confirmation remains explicit.

Video recordings use ordinary MP4 files displayed through a circular viewport.
Their audio is extracted from the same recording on a background worker and
converted to the existing mono 16 kHz PCM16 speech input. For a standalone video, one durable message UUID
owns original video, derived audio, transcription, provider pin and delivery
state. Acceptance saves both media before acknowledging; recognition and native
delivery continue without the originating client. Only recognized text enters
native agent input. Original media remain available in archived history.

Video is limited to 60 seconds and 10 MiB; ordinary audio keeps its 120-second
limit. The additive `voice_video` capability permits an optional `video` on
`voice_submit`. Clients require that capability from both relay and conversation
computer before uploading video. Older audio-only payloads stay unchanged, and
older clients can play the retained audio of a video message. Video metadata
uses attachment index 1 beside the unchanged audio index 0. Pending and uncertain
delivery identities are never replayed. Playback starts only after a tap; lists
use bounded posters and retain at most one active media player per client.

Voice records a separate audio draft. Stopping recording makes it available for
playback, discard or **Send voice**; it does not change the typed draft. Sending
authorizes recognition and delivery of the recognized text to the selected
conversation. The original recording and expandable transcript remain together
in conversation history on desktop and Android.

Capture depends on local microphone permission and storage, not on provider
discovery. Clients open the microphone first and refresh available speech
computers asynchronously. An unsuccessful or delayed refresh must not stop
capture, discard its preview or send anything. The capture limit remains
120 seconds even when no provider has responded.

The preview keeps its intended conversation and selected speech machine/profile.
Versioned profiles additionally pin `profile_revision`. Refreshing discovery or
editing settings cannot silently change that pin: a changed profile requires
explicit reselection. The queued voice worker passes the pin through ASR
acceptance, where a mismatch fails before audio is sent to the provider.
Discovery must not replace an unavailable explicit selection with another
provider. On desktop, Zerus checks the saved speech computer first when
the choice includes a machine, profile and revision. The conversation
computer must verify its route. Other computers load separately and cannot
replace the selection. Older CLIs use the full discovery request.

Finishing a single automatic voice or video recording in an empty editor can start
the three-second countdown while that exact choice is still being checked.
The draft must be saved and the conversation must require no confirmation.
Only a matching service confirmed by the end of the countdown can receive
the recording. Video also requires confirmed video support on the conversation
computer. Switching sessions ends the countdown immediately and uses
the same check. If verification is still pending, the recording stays in
preview. Once ready, the editor offers **Send**. A provider reply never
starts or extends the countdown, submits audio or undoes a cancellation.
Without a versioned choice, finishing before discovery still keeps a preview.

## Android recording gesture

When the editor has no text or attachments, its trailing Send action becomes a
microphone or camera. Tap to switch modes, hold to record, release to send,
slide left to cancel, or slide up to lock. Stop a locked capture to retain a
preview without sending. A compact **Pending**
card identifies the unsent preview, with playback and seeking followed by Delete
and Send icon buttons. The buttons retain accessible **Discard** and **Send voice
message** / **Send video message** names and 48 dp touch targets; deletion still requires confirmation.
Provider settings appear only when the preview needs provider recovery, and a
recording for a different conversation identifies that original destination.
Text or attachments restore the ordinary Send action.

Recording keeps the text draft read-only and disables attachment changes. During
a hold, the empty editor displays a single recording row: a red indicator, a
captured-audio timer with tenths, and a left chevron with **Slide to cancel**. Narrow
layouts use **Cancel** when the full phrase cannot fit at the current font size,
while accessibility retains the complete swipe instruction. The
hint follows the left drag and fades; the underlying editor and the trailing
48 dp pointer/focus/semantics node remain mounted. Explicit Record, Stop and
Cancel actions support accessibility, and Space or Escape on a hardware keyboard
stops into the preview. A permission result requires a fresh recording action. Losing
the pointer or leaving the composer must end capture without submission; a late
release or permission callback must never start another recording or affect a
newer one. Capture stays pinned to its original conversation and provider.
Canceled or claimed Android pointer input cannot send or switch modes; canceling
a second click on a locked recording leaves that capture running.

Round-video capture opens a large live circular preview over the conversation,
with a progress ring and remaining-time countdown. The timer follows captured
media statistics and the camera's actual 59-second recording limit; a file-size
limit can finish earlier. The preview adapts to the available viewport above
the retained composer and keyboard. Locked recording exposes camera switching,
Cancel, Stop and, when preview-before-send is off, Send. Stop always retains the
preview. The same-window layer preserves the held pointer and window focus;
release or cancellation starts a short fade and shrink without delaying camera
Finalize or cleanup. Covered history stays out of accessibility and does not
accrue visible-read progress until the closing animation has finished.

The recording-screen behavior was inspected in Telegram Android's
[InstantCameraView](https://github.com/DrKLO/Telegram/blob/f32ffeec763f0bdbf4bec25b52d654f77bff733d/TMessagesProj/src/main/java/org/telegram/ui/Components/InstantCameraView.java#L620-L635)
and its [opening/closing animation](https://github.com/DrKLO/Telegram/blob/f32ffeec763f0bdbf4bec25b52d654f77bff733d/TMessagesProj/src/main/java/org/telegram/ui/Components/InstantCameraView.java#L881-L943).
The Compose implementation is original Zerus code; no Telegram source is copied.

A retained preview shares the available height with the editor above the open
keyboard. Scroll the preview to reach playback, Discard and Send. In a short
expanded editor, Collapse moves beside Attach so each action keeps its 48 dp
target. The text, selection, expanded state and input session remain in place.

Haptic feedback is scoped to one capture. A confirmed microphone start and an
explicit stop or cancellation each request a short `KEYBOARD_TAP`; duplicate and
late callbacks cannot replay it. The terminal pulse waits until the microphone
has stopped and released. Permission prompts and a failed start are
silent. Feedback uses the Android view API without flags that override user
settings and cannot prevent audio capture or persistence if unavailable.

The interaction was checked against Telegram Android's
[recording row](https://github.com/DrKLO/Telegram/blob/f2908b14133bbffbf7ab04f641ecb5bfaf533242/TMessagesProj/src/main/java/org/telegram/ui/Components/ChatActivityEnterView.java#L9742-L9766)
and [recording feedback](https://github.com/DrKLO/Telegram/blob/f2908b14133bbffbf7ab04f641ecb5bfaf533242/TMessagesProj/src/main/java/org/telegram/messenger/MediaController.java#L4706-L5005).
Zerus implements these interactions in its existing Compose components with the explicit Stop/preview path described above.

## Message presentation

Audio and video use one compact media block with aligned metadata and icon
controls. Recognized text is collapsed behind its transcript icon. Android's
recording menu contains status checks, cancellation and unsent recovery actions;
errors remain visible. A clock marks uploading or processing, one accent-colored
check confirms native submission, and an exclamation marks failure or unconfirmed
delivery. Cancelled delivery explicitly says **Not sent**, without a close/delete
cross beside the timestamp. Tap the time/status capsule for its plain-language
explanation; it has a 48 dp touch target in both media presentations. There are no
read/completion ticks. An unfamiliar state remains unconfirmed.

Saved drafts contains retained previews and recordings that still need delivery
or recovery review. Confirmed submitted recordings stay in conversation history,
including local playback and transcript, and are excluded from Saved drafts even
after restart. This changes presentation only: no receipt or media is deleted,
and no request is replayed. Terminal local copies can still be removed explicitly
from the message-status dialog, with confirmation. The existing 100-receipt bound
is unchanged.

Android round videos sit directly in the conversation with compact duration,
time and delivery indicators. Their transcript icon opens a text card with a
small circular poster and the existing seekable derived-audio player; the large
video is replaced while the exact recognized text is visible. The up-arrow
returns to the circle. Each message remembers its own disclosure state. Changing
this view never opens media or submits a message; it stops only that recording's
current player, preserving playback of other messages.

The visual reference is Telegram Android's
[ChatMessageCell](https://github.com/DrKLO/Telegram/blob/f32ffeec763f0bdbf4bec25b52d654f77bff733d/TMessagesProj/src/main/java/org/telegram/ui/Cells/ChatMessageCell.java#L29109-L29143),
which groups media time with clock, check and error glyphs. Zerus uses its own UI components
and state model; no Telegram source is copied.

## Authority and processing

The conversation computer owns each voice message. It retains its original WAV and optional MP4 atomically,
target identity, selected speech machine/profile and workflow state before
acknowledging acceptance. Processing continues independently of the client.
The speech machine may be another configured computer, resolved and verified by
its stable machine UUID from the conversation computer. Client SSH aliases are
never interpreted as server-side routes.

An installed per-user service runs `hgs voice worker`: `hgs-voice.service` on
Linux, `com.hgdev.hgs-voice` on macOS. On Linux a submission starts that
service; otherwise it starts a detached worker, unless a worker already runs or
the service's worker waits to take over. The service's own worker (the process
launchd or systemd reports for the job or unit; only when systemd cannot
answer does the unit's control group decide) never exits because another
worker holds the worker lock, which would make the service manager start it
again every 10 seconds: it waits for the lock, and a detached worker hands over
to it between rounds.

The workflow states are `queued`, `transcribing`, `ready`, `waiting_agent`,
`delivering`, `submitted`, `failed`, `cancelled` and `uncertain`. The same message
UUID survives every transition. Speech profiles deliver recognized text to the
agent and keep the original audio as a voice-history attachment. Direct audio
delivers the WAV after confirmation. Native input receipts prevent replay after ambiguous
delivery. Voice messages are processed in order for each conversation; an
ordinary typed message can be sent while recognition is pending.

Original audio is retained with voice-message history rather than the short-lived
ASR job. Relay payloads and attachment download chunks keep their existing short
retention. Cancellation stops pending delivery where possible and preserves the
original recording and any available transcript for review. It cannot undo a
native message that has already been delivered. Native dialogs, permission
prompts, compaction and changed conversation identities never receive implicit
confirmation from the voice worker.

## Additive v1 transport

Desktop invokes `hgs [@host] voice <session> --json`. The fixed JSON request
contains `action`, `request_id`, `expected_run_id` and
`expected_conversation_id`.

For a fresh Codex prompt, desktop requires the live inspection's
`first_voice_can_send` and the exact first-input checks. It adds
`first_session_id` to each request, keeps `expected_conversation_id` empty,
and requires `voice_first_v1` from provider discovery. Only one recording can
occupy this session and run's first prompt. Refusals and status checks retain
the original identity. The mobile relay still requires a bound conversation.

For recognized text, the submitted receipt waits for the matching native
input acknowledgement and main SessionStart. The worker reports this as
`delivering` and never replays input. For direct audio the launch supervisor
binds its verified unused thread when reserving the offer. Both paths move
the recording and its history index together, retaining the original UUID.

Supported actions follow.

* `profiles`: returns `computers`, each containing `machine_id`, `name`,
  `profiles`, `available` and an optional `reason`. Computers are queried
  concurrently, but their transport processes start one at a time: on macOS a
  query started in between could inherit another's pipes and hold that request
  open until it ends itself.
* `submit`: also contains `speech: {machine_id, profile_id}` and
  `audio: {format: "pcm_s16le", sample_rate: 16000, channels: 1, data_base64}`.
  Recording duration is bounded to 120 seconds. On the first submission, the
  request UUID is the permanent message UUID. Optional `video` contains `format: "mp4"`, `data_base64`,
  `duration_ms` (100–60000), `width` and `height` (16–1920), and optional
  `poster_base64` (JPEG, at most 8192 decoded bytes). Video requests use at most
  10 MiB MP4 and 60 seconds PCM; audio/video duration may differ by at most
  one second. The full video envelope is bounded to 19 MiB; audio-only limits
  stay unchanged. `profiles.features` advertises `voice_video`; native help
  includes `voice-video-v1`. Video metadata returns attachment index 1 and
  its exact byte count, dimensions, duration and optional poster.
  `speech.profile_revision` is an optional exact configuration revision returned
  by provider discovery. Older clients and unversioned providers may omit it.
* `status` and `cancel`: also contain `message_id`. Each operation has a new
  request UUID while retaining the original message UUID.

Android uses `voice_profiles`, `voice_submit`, `voice_status` and `voice_cancel`
inside the existing relay envelope. `computer_id` identifies the conversation
computer; `session` is its exact session name. The envelope's `payload` is the
native request without `action`. Its `request_id` matches the outer request UUID.

A definitive refusal before durable native acceptance returns `schema: 1` and
`rejection`, instead of `message`. Its exact fields are `schema: 1`,
`state: "rejected_before_acceptance"`, the current operation `request_id`, original
`message_id`, `run_id`, `conversation_id`, immutable `intent`, `payload_sha256`,
positive monotonic `generation`, UUID `retry_token`, `code` and bounded `detail`.
Codes cover native admission's `route_unavailable`, `storage_full` and `queue_full`.
`intent` retains the exact speech computer/profile/revision, PCM format/rate/channels
and canonical WAV byte count/SHA-256, plus optional MP4 format/duration/dimensions/
byte count/SHA-256 and poster SHA-256. Proofs are bounded to 4096 bytes. These are
private admission receipts; native delivery receipts and agent adapters are unchanged.
This extension requires actual JSON integers for numeric proof fields and its outer
response schema. It preserves the native API's nonempty even PCM range, 2–3840000
bytes (canonical WAV 46–3840044 bytes); capture controls keep their existing minimum.
Ordinary legacy envelopes retain their existing validation rules.

The refusal and its operation receipt commit atomically before returning. The saved
barrier blocks the original request even if its route recovers or an old envelope
arrives later. Explicit resubmission uses a fresh operation `request_id`, the original
`message_id`, the current `rejection` proof, and exactly the original target, speech
pins and media. Only the current generation/token can admit that same native message.
Accepted messages take precedence over stale refusals and repeated operation IDs
cannot change their body. The native store keeps at most 10000 refusal barriers and
40000 admission operations; exhaustion fails closed. Barriers are not expired into
permission for delayed envelopes to execute.

Desktop returns a proven refused recording to preview; Android's existing Return to
recording action retains its native ID and proof. Provider changes are disabled for
that resubmission. Each client saves the consumed refusal generation before uploading.
After a lost retry, a status copy at that same generation is **not** fresh authority:
the in-flight retry might still execute. Only a strictly newer refusal or the accepted
native message settles that attempt. Restart and reconnect never resend audio.
Status-not-found, later agent replies, ordinary transport errors and provider discovery
failures remain unconfirmed; they cannot authorize a new message identity or replay.
No earlier unstructured remote failure is retroactively classified as definitive.

Canonical history reconciles older voice provenance with a separate durable
metadata cursor, independent of the newest 100-message inspection preview and
the voice change-feed import cursor. Each pass uses at most 100 metadata rows
and a 512 KiB page budget (one oversized metadata row can make progress),
checkpoints progress, and revisits older rows when outgoing native evidence or the history source generation changes. An in-progress bounded sweep
finishes before adopting a newer generation, so continuous native updates cannot
starve older rows. Index recreation starts a fresh sweep. Candidate lookups use indexed time or exact binding keys, stop at
65 rows, and refuse over-budget or ambiguous matches across batch boundaries.
Existing transcript, source-file identity and exact native binding proofs remain
required; neither journal files nor complete provider transcripts are rescanned
for this voice reconciliation pass.

Message responses have `schema: 1` and `message`, containing `id`, `run_id`,
`conversation_id`, `created_at`, monotonic `revision`, `state`, and `audio`.
Optional fields are `transcript`, `error_code`, `error` and `video`. Audio metadata uses
`request_id` equal to the message UUID, `index: 0`, `name: "voice.wav"`,
`mime: "audio/wav"`, `bytes`, `duration_ms` and an additive `waveform` array.
The same array appears in the history audio attachment. It contains exactly
64 integers from 0 through 255, computed from the original mono PCM16 samples.

For `N` samples, bin `i` (0 through 63) starts at `floor(i*N/64)` and ends
exclusively at `max(start+1, floor((i+1)*N/64))`. Very short clips therefore
reuse a sample for an otherwise empty bin. Each bin's amplitude is
`floor(sqrt(floor(sum(sample*sample)/sample_count)))`, using signed samples and
integer arithmetic. Let `peak` be the largest bin amplitude. If it is zero,
all 64 output values are zero; otherwise each output value is
`floor((255*amplitude + floor(peak/2))/peak)`. This normalization keeps quiet
recordings visible while preserving their relative RMS envelope. Empty audio
also produces 64 zeros. No random or synthesized speech pattern is used.

New messages persist waveform metadata with acceptance. The independent voice
worker backfills retained older messages in indexed batches of at most four
recordings per pass, reading at most 15,360,176 bytes of original WAV data per
pass and one recording at a time. Each successful backfill increments the
existing message revision and history change sequence; it never repeats ASR or
native delivery. Invalid legacy audio is marked privately and skipped so it
cannot block later recordings. Inspection and history read stored metadata
without reading audio. Older hosts or records awaiting backfill can omit the
field; clients should use a neutral playback placeholder until it arrives.

History exposes `source: "hgs_voice"`, `type: "UserMessage"`, `message_id` and
`request_id` equal to the voice UUID, `voice` containing the authoritative
message, and `attachments` containing its audio metadata. `detail` is the
transcript when available. Inspect exposes these rows in `voice_messages`.
Existing `attachment_read` retrieves the original, including while recognition
is pending, with exact conversation/archive authorization. Processing revisions
update the same history card. Text equality alone cannot identify a voice
message or associate it with a native user prompt.

Desktop Activity merges the inspection window (up to 100 recordings and
256 KiB) with the composer's pending recordings by voice UUID. It keeps the
latest revision at the original recording time while the two sources update
independently. A matching native transcript folds into the player only with
a unique journal sequence, provider source and message ID, or an exact Codex
terminal request receipt in the same run and conversation. Ambiguous matches
remain visible. Switching conversations clears the display's recording cache.

`submitted` confirms that the native application admitted the recognized text;
it does not prove delivery to the model, reading or completion. The recording's
status says **Accepted by native app**. If OpenCode still reports the exact
bound message as `queued` or `not_delivered`, clients retain that native text
row alongside the playable recording. Existing status details or tooltips explain
native admission and where to find queue status, without adding persistent text
or height to ordinary recording cards. This deliberately permits temporary
duplicate text rather than merging inspection-only queue state into durable
voice history. After Stop the row
shows **Not delivered**; desktop retains its existing **Remove** action only
with the reported permission and explicit confirmation for that exact message,
run and conversation. Phones offer no queue removal. Removal or accepted native
history returns to the ordinary recording display; stored media, receipts,
drafts and replay authority are unchanged. Neither queue status authorizes
resending the recording. Wrong-message/source/target matches and ambiguous
bindings never authorize suppressing a native queue row.

The first implementation sends from live primary conversations with verified
native identity. Archived conversations retain playback; child-agent recording
is disabled until it has a separately scoped delivery contract.
