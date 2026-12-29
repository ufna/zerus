import { expect, it } from "vitest";
import { forMessageCopy, splitRecordings } from "./composed-message";
import { activityText } from "./activity-virtual";
import { buildTranscript, createTranscriptProjection } from "./transcript";
import type { ActivityItem } from "./types";

const id = "77777777-0000-4000-8000-000000000022";
const words = ["Добавь сравнение.", "Сохрани лог.\n\nVoice 1\nСпасибо!"];
const original = "Сравни времена запуска.\n\nVoice 1\nОставь это в тексте.";
const text = [original, ...words.map((word,i) => "Voice " + (i+1) + "\n" + word)].join("\n\n");
const attachments = [
  { request_id:id, index:0, mime:"text/plain", bytes:15, name:"example.log", reference:"" },
  ...words.map((word,i) => ({
    request_id:id, index:i+1, mime:"audio/wav", bytes:96044, reference:"",
    name:"zerus-voice-" + id.slice(0,-1) + i + "-" + new TextEncoder().encode(word).length + "-" + "1e".repeat(16) + ".wav",
  })),
];
const [item] = buildTranscript([{type:"UserPromptSubmit",at:123,detail:text,attachments}],{ agent:"codex" }) as ActivityItem[];

it("keeps typed words, one normal attachment and two playable recordings on one user row", () => {
  const view = splitRecordings(item)!;
  expect(view.item.body).toBe(original);
  expect(view.item.attachments?.map(file => file.name)).toEqual(["example.log"]);
  expect(view.clips.map(clip => clip.transcript)).toEqual(words);
  expect(view.clips[0].waveform).toHaveLength(64);
  expect(view.clips[1].duration_ms).toBe(3000);
  expect(view.clips[1].file).toMatchObject({request_id:id,index:2});
  expect(item.body).toBe(text);
  const copied = [original, ...words].join("\n\n");
  expect(forMessageCopy(item).body).toBe(copied);
  expect(activityText([item])).toContain(copied + "\nexample.log");
  expect(activityText([item])).not.toContain("zerus-voice-");
});

const scope = { run_id:"run", conversation_id:"conversation" };
const receipt = { ...scope, type:"UserPromptSubmit", source:"hgs_delivery", message_id:id, at:123, codex_terminal:true };
const prompt = (raw: string) => ({ type:"UserPromptSubmit", seq:10, at:123.5, run_id:scope.run_id,
  codex_activity_turn:"native", detail:raw, message_text:raw, message_text_truncated:false });

it("keeps an image and a voice note together across the terminal handoff and a reopen", () => {
  const files = [{...attachments[0], reference:"[Image #1]", mime:"image/png", name:"pasted-image.png"}, attachments[1]];
  const detail = "[Image #1] \n\nVoice 1\n" + words[0];
  const dir = "/fixture/attachments/message-A123/";
  const raw = detail.replace("[Image #1]", `[Image #1] (Inspect the attached image at "${dir}01-pasted-image.png")`)
    + `\n\nRead the attached file at "${dir}02-${files[1].name}"`;
  const page = { ...receipt, detail, attachments:files, submitted_text:raw };
  const summary = { ...scope, agent:"codex", attachment_messages:[page] };
  const entry = { ...scope, request_id:id, text:detail, preview:detail, queued_at:123, attachments:files };
  const live = createTranscriptProjection();
  const options = { terminalScope:scope, terminalOnly:[entry] };
  live.build([], scope, [], [], [], options);
  for (const rows of [
    live.build([prompt(raw)], summary, [], [], [], options),
    live.build([prompt(raw)], summary),
    createTranscriptProjection().build([], { ...summary, message_events:[prompt(raw)] }),
    buildTranscript([prompt(raw)], summary),
  ]) {
    expect(rows).toMatchObject([{body:detail, receiptHint:"Submitted to terminal", codexBusyMatch:{body:raw}}]);
    const parts = splitRecordings(rows[0] as ActivityItem)!;
    expect(parts.item.attachments).toMatchObject([{index:0, request_id:id, image:true}]);
    expect(parts.clips).toMatchObject([{transcript:words[0], file:{index:1, request_id:id}}]);
  }
  for (const change of [{message_id:"independent"}, {request_id:"independent"}, {message_text_truncated:true}]) {
    expect(buildTranscript([{...prompt(raw), ...change}], summary)).toHaveLength(2);
  }
  expect(buildTranscript([prompt(raw), {...prompt(raw),seq:11}], summary)).toHaveLength(3);
  for (const other of [raw.replace("02-", "03-"), raw.replace("A123", "B123"), raw + " extra", raw.replace("[Image #1]", "other")]) {
    const incomplete = { ...summary, attachment_messages:[{ ...page, submitted_text:other }] };
    expect(buildTranscript([prompt(other)], incomplete)).toHaveLength(2);
  }
});

it("recognizes ordered unnumbered files and recordings on Windows without dropping typed labels", () => {
  const raw = text + attachments.map((file, i) => "\n\nRead the attached file at " +
    JSON.stringify("C:\\fixture\\attachments\\message-ABC\\0" + (i+1) + "-" + file.name)).join("");
  const page = { ...receipt, detail:text, submitted_text:raw, attachments };
  const rows = buildTranscript([prompt(raw)], { ...scope, attachment_messages:[page] });
  expect(rows).toMatchObject([{body:text, codexBusyMatch:{body:raw}}]);
  expect(forMessageCopy(rows[0] as ActivityItem).body).toBe([original, ...words].join("\n\n"));
});

it("never hides text for a partial receipt, malformed suffix or unrelated file", () => {
  expect(splitRecordings({...item,bodyTruncated:true})).toBeUndefined();
  expect(splitRecordings({...item,body:text.slice(0,-1)})).toBeUndefined();
  expect(splitRecordings({...item,attachments:item.attachments?.slice(0,2)})).toBeUndefined();
  expect(splitRecordings({...item,attachments:item.attachments?.slice(0,1)})).toBeUndefined();
  expect(splitRecordings({...item,kind:"agent"})).toBeUndefined();
  expect(forMessageCopy({...item,bodyTruncated:true}).body).toBe(text);
});

it("groups only a complete video receipt with the exact UTF-8 suffix and valid duration", () => {
  const size = new TextEncoder().encode(words[0]).length;
  const video = {...attachments[1], mime:"video/mp4", name:`zerus-video-${id}-${size}-999.mp4`};
  const detail = original + "\n\nVideo 1\n" + words[0];
  const split = (file = video, body = detail) => splitRecordings(buildTranscript([{
    type:"UserPromptSubmit",at:123,detail:body,attachments:[attachments[0],file],
  }],{ agent:"codex" })[0] as ActivityItem);
  const view = split()!;
  expect(view.item.body).toBe(original);
  expect(view.item.attachments?.map(file => file.name)).toEqual(["example.log"]);
  expect(view.clips).toMatchObject([{id, transcript:words[0], duration_ms:999, file:{request_id:id,index:1,mime:"video/mp4"}}]);
  expect(split({...video, mime:"audio/wav"})).toBeUndefined();
  expect(split({...video, bytes:10*1024*1024+1})).toBeUndefined();
  expect(split({...video, name:video.name.replace("999.mp4","60001.mp4")})).toBeUndefined();
  expect(split(video, detail.slice(0,-1))).toBeUndefined();
  expect(split(video, detail.replace("Video 1", "Voice 1"))).toBeUndefined();
});
