import type { Check, Job, State } from "./types";

/** As Windows counts: 1 KB is 1,024 bytes. The same as `size` in the engine. */
export function size(bytes: number): string {
  const names = ["B", "KB", "MB", "GB", "TB"];
  let n = 0;
  while (bytes >= 999.5 && n < names.length - 1) [bytes, n] = [bytes / 1024, n + 1];
  return `${n === 0 || bytes >= 99.5 ? Math.round(bytes) : bytes.toFixed(1)} ${names[n]}`;
}

export function time(ms: number): string {
  const s = Math.round(ms / 1000);
  const two = (n: number) => String(Math.floor(n)).padStart(2, "0");
  if (s < 60) return `${s} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min ${two(s % 60)} s`;
  if (s < 86_400) return `${Math.floor(s / 3600)} h ${two((s % 3600) / 60)} min`;
  return `${Math.floor(s / 86_400)} ${s < 172_800 ? "day" : "days"} ${Math.floor((s % 86_400) / 3600)} h`;
}

export const when = (ms: number) =>
  new Date(ms).toLocaleString(undefined, {
    dateStyle: new Date(ms).toDateString() === new Date().toDateString() ? undefined : "medium",
    timeStyle: "short",
  });
export const files = (n: number) => `${n.toLocaleString()} ${n === 1 ? "file" : "files"}`;
export const names = (all: string[]) => (all.length > 1 ? `${all[0]} and ${all.length - 1} more` : (all[0] ?? ""));

/** From 0 to 1. Null as long as nobody knows how much there is. Never 1 before it is over. */
export function part(job: Job): number | null {
  if (job.state === "completed") return 1;
  const all = job.tally.all.bytes;
  if (!job.scanned || all === 0) return null;
  return Math.min(job.settled / all, 0.999);
}
export const percent = (p: number) => `${Math.floor(p * 100)} %`;

export const checkNames = (c: Check) => (c.what === "folders" ? `${leaf(c.first!)} and ${leaf(c.second!)}` : names(c.files!.map(leaf)));

/** What a check says, in a few words. */
export function verdict(c: Check): { mood: "happy" | "asks" | "awake" | "asleep"; title: string; about: string } {
  const n = (kind: keyof Check["counts"]) => c.counts[kind] ?? 0;
  const said = (mood: "happy" | "asks" | "awake" | "asleep", title: string, about = "") => ({ mood, title, about });
  const took = c.active >= 1000 ? `${size(c.done.bytes)} in ${time(c.active)}` : "";
  const are = (k: number, one: string, more: string) => (c.all.files === 1 ? one : `${files(k)} ${k === 1 ? one.replace(/^It /, "") : more}`);
  switch (c.state) {
    case "queued": return said("asleep", "Waits for its turn");
    case "looking": return said("awake", "Looks at the files");
    case "running": return said("awake", c.what === "folders" ? "Compares" : "Reads");
    case "stopped": return said("asleep", "Stopped");
    case "failed": return said("asks", "It could not go on", c.reason);
  }
  if (c.what === "folders") {
    const other = n("different") + n("only_first") + n("only_second") + n("unread") + n("missing");
    const how = c.content ? "every byte was compared" : "by name, size and time";
    return other === 0
      ? said("happy", "Both folders are the same", `${files(n("same"))}, ${how}`)
      : said("asks", "The folders are different", `${n("same").toLocaleString()} the same, ${other.toLocaleString()} not, ${how}`);
  }
  if (n("wrong") > 0) return said("asks", are(n("wrong"), "It does not match", "do not match"), took);
  if (n("missing") > 0) return said("asks", are(n("missing"), "It is not there", "are not there"), took);
  if (n("unread") > 0) return said("asks", are(n("unread"), "It could not be read", "could not be read"), took);
  if (c.promised > 0 && n("match") === 0) return said("asks", "None of these files has this sum", took);
  if (n("match") > 0) return said("happy", c.all.files === 1 ? "It matches" : n("sum") === 0 ? `All ${files(n("match"))} match` : are(n("match"), "It matches", "match"), took);
  return said("happy", `${files(c.all.files)} read`, took);
}

export const isOver = (s: State) => s === "completed" || s === "problems" || s === "cancelled" || s === "failed";
export const isAtWork = (s: State) => s === "scanning" || s === "running" || s === "stopping";
export const needsYou = (j: Job) => j.state === "waiting_answer" || j.state === "failed" || j.state === "problems";

export function stateText(job: Job): string {
  const move = job.work === "move";
  switch (job.state) {
    case "queued": return "Waits for its turn";
    case "scanning": return "Looks at the files";
    case "running": return job.now?.phase === "checking" ? "Checks the copy" : move ? "Moving" : "Copying";
    case "stopping": return "Stopping";
    case "paused": return "Paused";
    case "waiting_device": return "Waits for the drive";
    case "waiting_space": return "Waits for room";
    case "waiting_answer": return "Needs your answer";
    case "completed": return move ? "Moved" : "Copied";
    case "problems": return "Finished with problems";
    case "cancelled": return "Cancelled";
    case "failed": return "Failed";
  }
}

/** `E:` or `\\server\share`. */
export const drive = (path: string) => path.match(/^([a-z]:|\\\\[^\\]+\\[^\\]+)/i)?.[1] ?? path;
export const leaf = (path: string) => path.replace(/\\+$/, "").split("\\").at(-1) || path;
