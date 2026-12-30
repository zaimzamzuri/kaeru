import type { AgentDid, Vault, Backup, Check, Device, Disk, Drive, Ejected, Far, FarWork, HiddenFolder, Holder, Job, Parcel, Rule, Share, State, Who } from "./types";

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

export const checkNames = (c: Check) => (c.what === "backup" ? `${leaf(c.folder!)}, ${c.date}` : c.what === "folders" ? `${leaf(c.first!)} and ${leaf(c.second!)}` : names((c.places ?? c.files!).map(leaf)));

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
    case "stopped": return said("asleep", c.twins?.extra ? `Stopped. ${size(c.twins.bytes)} of duplicates up to there` : "Stopped");
    case "failed": return said("asks", "It could not go on", c.reason);
  }
  if (c.twins) {
    const { extra, bytes } = c.twins;
    if (extra === 0) return said("happy", "No file is there twice", took);
    return said("awake", `Duplicates take ${size(bytes)}`, `${files(extra)} ${extra === 1 ? "has" : "have"} the same content as another one${took && `, ${took}`}`);
  }
  if (c.what === "backup") {
    const bad = n("wrong") + n("missing") + n("unread");
    return bad === 0
      ? said("happy", `All ${files(c.all.files)} are as they were written`, took)
      : said("asks", `${files(bad)} ${bad === 1 ? "is" : "are"} not as ${bad === 1 ? "it was" : "they were"} written`, "The next backup copies what is damaged again");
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

/** What a search for programs says. */
export function whoSays(w: Who): { mood: "happy" | "asks" | "awake" | "asleep"; title: string; about: string } {
  const n = w.holders.length;
  const title = n === 0 ? "" : n === 1 ? `${w.holders[0].name} uses it` : `${n} programs use it`;
  const about = w.looked > 0 ? `${files(w.looked)} looked at` : "";
  switch (w.state) {
    case "looking": return { mood: "awake", title: title || "Looks who uses it", about };
    case "stopped": return { mood: "asleep", title: title || "Stopped before the end", about };
    case "failed": return { mood: "asks", title: "It could not look", about: w.reason };
    case "done": return n > 0 ? { mood: "asks", title, about } : { mood: "happy", title: "No program was found that uses it", about };
  }
}

/** What to do about a program that holds something. */
export function helps(h: Holder): string {
  switch (h.kind) {
    case "explorer": return "Close the windows of Explorer that show this folder.";
    case "mine": return "This is Kaeru itself. Pause the copy in Transfers.";
    case "service": return "A service. It lets go by itself most of the time, so wait a moment and look again.";
    case "system": return "A part of Windows, or a program of an administrator. Kaeru leaves it alone.";
    case "app": return h.window ? "Close it, and save your work there first." : "It has no window. Its own menu or the place where it was started can end it.";
  }
}

export const driveName = (d: Drive) => `${drive(d.root)}${d.label && ` ${d.label}`}`;
export const driveKind = (d: Drive) => `${d.usb ? "USB, " : ""}${d.spins === null ? "" : d.spins ? "hard disk, " : "SSD, "}${d.format}`;

export function ejectSays(e: Ejected, what: string): string {
  switch (e.state) {
    case "gone": return `${what} can be pulled out now.`;
    case "still_there": return `Leave ${what} in for now. Windows has not let it go yet.`;
    case "busy": return `Kaeru itself is copying there: ${names(e.jobs)}. It can pause for this, and goes on when the drive is back.`;
    case "kept": return `Leave ${what} in for now. ${e.why}${e.by ? ` ${e.by.name === "System" ? "A part of Windows itself" : e.by.name} still uses it.` : ""}`;
  }
}

export const hiddenSays = (f: HiddenFolder) => ({
  hidden: "Hidden", shown: "Shown for now", away: `${f.drive} is not connected`, gone: "It is not there any more", another: "Another folder has this name now",
})[f.is];

export const isOver = (s: State) => s === "completed" || s === "problems" || s === "cancelled" || s === "failed";
export const isAtWork = (s: State) => s === "scanning" || s === "running" || s === "stopping";
export const needsYou = (j: Job) => j.state === "waiting_answer" || j.state === "failed" || j.state === "problems";

export function stateText(job: Job): string {
  const does = { copy: ["Copying", "Copied"], move: ["Moving", "Moved"], backup: ["Backing up", "Backed up"], restore: ["Restoring", "Restored"] }[job.work];
  switch (job.state) {
    case "queued": return "Waits for its turn";
    case "scanning": return job.work === "backup" ? "Looks for what has changed" : "Looks at the files";
    case "running": return job.now?.phase === "arranging" ? "Puts the new date together" : job.now?.phase === "checking" ? "Checks the copy" : does[0];
    case "stopping": return "Stopping";
    case "paused": return "Paused";
    case "waiting_device": return "Waits for the drive";
    case "waiting_space": return "Waits for room";
    case "waiting_answer": return "Needs your answer";
    case "completed": return does[1];
    case "problems": return "Finished with problems";
    case "cancelled": return "Cancelled";
    case "failed": return "Failed";
  }
}

/** The name of a key, as the desktop program understands it. Null: it cannot be used, or it only goes with others. */
export function keyName(code: string): string | null {
  const found = code.match(/^(?:Key([A-Z])|Digit([0-9])|(F[0-9]{1,2}|Space|Insert|Delete|Home|End|PageUp|PageDown))$/);
  return found ? (found[1] ?? found[2] ?? found[3]) : null;
}

/** `E:` or `\\server\share`. */
export const drive = (path: string) => path.match(/^([a-z]:|\\\\[^\\]+\\[^\\]+)/i)?.[1] ?? path;
export const leaf = (path: string) => path.replace(/\\+$/, "").split("\\").at(-1) || path;

/** The day of a date, as people say it. */
export function day(at: number, now = Date.now()): string {
  const start = (ms: number) => new Date(ms).setHours(0, 0, 0, 0);
  const ago = Math.round((start(now) - start(at)) / 86_400_000);
  if (ago === 0) return "Today";
  if (ago === 1) return "Yesterday";
  return new Date(at).toLocaleDateString(undefined, ago > 300 ? { day: "numeric", month: "short", year: "numeric" } : { weekday: "short", day: "numeric", month: "short" });
}
/** The same inside of a sentence. */
export const smallDay = (at: number, now = Date.now()) => day(at, now).replace(/^(Today|Yesterday)$/, (d) => d.toLowerCase());
export const clock = (at: number) => new Date(at).toLocaleTimeString(undefined, { timeStyle: "short" });
export const long = (at: number) => new Date(at).toLocaleString(undefined, { dateStyle: "full", timeStyle: "short" });

export const EVERY: [number, string][] = [[0, "Only when I say so"], [15, "Every 15 minutes"], [30, "Every 30 minutes"], [60, "Every hour"], [180, "Every 3 hours"], [360, "Every 6 hours"], [1440, "Every day"], [10_080, "Every week"]];
export const every = (n: number) => EVERY.find(([m]) => m === n)?.[1] ?? `Every ${n.toLocaleString()} minutes`;

/** How a backup is doing. It never says that something is safe while it is not. */
export function backupSays(b: Backup, job: Job | null): { mood: "happy" | "asks" | "awake" | "asleep"; title: string; about: string } {
  const last = b.done !== null && b.dates.length > 0 ? `Last backup ${smallDay(b.done)}, ${clock(b.done)}` : "";
  const said = (mood: "happy" | "asks" | "awake" | "asleep", title: string, about = last) => ({ mood, title, about });
  if (job && !isOver(job.state)) {
    if (job.state === "waiting_device") return said("asleep", `Waits for ${b.drive}`);
    if (job.state === "waiting_space") return said("asks", `${b.drive} is full`, job.reason);
    return said(isAtWork(job.state) ? "awake" : "asleep", stateText(job));
  }
  if (b.tidying) return said("awake", "Removes old dates");
  if (job?.state === "problems") {
    const n = job.tally.failed.files + job.tally.busy.files;
    return said("asks", `${files(n)} could not be backed up`, "Of these, the last version that could be read is kept.");
  }
  if (job?.state === "failed" || b.problem) return said("asks", "The last backup did not work", b.problem || job!.reason);
  if (!last) return said("asleep", b.here ? "No backup yet" : `${b.drive} is not connected`, b.here ? "" : "No backup yet");
  if (!b.here) return said("asleep", `${b.drive} is not connected`);
  const missed = b.dates[0].missed;
  if (missed > 0) return said("happy", last, `${files(missed)} not in it: only in the cloud, or never readable`);
  return said("happy", last, b.next !== null ? `The next one ${b.next <= Date.now() ? "soon" : `${day(b.next).toLowerCase() === "today" ? "" : `${day(b.next)} `}at ${clock(b.next)}`}` : b.sources.length > 0 ? every(0) : "From another computer, for restoring");
}

/** From 0 to 1. Null: nobody knows how much there is. */
export const farPart = (w: FarWork): number | null => (["sending", "fetching", "checking"].includes(w.phase) && w.what !== "learn" && w.all > 0 ? Math.min(w.done / w.all, 0.999) : null);

/** How a backup far away is doing. It never says that something is safe while it is not. */
export function farSays(f: Far): { mood: "happy" | "asks" | "awake" | "asleep"; title: string; about: string } {
  const at = (ms: number) => (ms <= Date.now() + 60_000 ? "soon" : `${day(ms) === "Today" ? "" : `${ms - Date.now() < 86_400_000 * 2 && new Date(ms).getDate() !== new Date().getDate() ? "tomorrow" : day(ms)} `}at ${clock(ms)}`);
  const none = f.dates.length === 0;
  const last = none ? "Nothing is safe there yet" : `Last backup ${smallDay(f.done ?? f.dates[0].at)}, ${clock(f.done ?? f.dates[0].at)}`;
  const said = (mood: "happy" | "asks" | "awake" | "asleep", title: string, about = last) => ({ mood, title, about });
  const w = f.work;
  if (w) {
    if (w.stopping) return said("asleep", "Stopping");
    if (w.what === "restore") return said("awake", w.phase === "looking" ? "Looks what is there" : "Brings files back");
    if (w.what === "plan") return said("awake", "Looks what is there");
    if (w.what === "check") return said("awake", "Reads everything there");
    if (w.what === "learn") return said("awake", "Learns what is there");
    return said("awake", { looking: "Looks for what has changed", sending: "Sends", listing: "Writes the list", tidying: "Removes old dates", fetching: "Fetches", checking: "Looks whether all is there" }[w.phase], none ? "Nothing is safe there before this is done" : last);
  }
  if (f.sources.length === 0) return said("asleep", "Opened, for restoring", none ? "" : `The last date is from ${smallDay(f.dates[0].at)}, ${clock(f.dates[0].at)}${f.dates[0].computer ? `, from ${f.dates[0].computer}` : ""}`);
  const next = f.waits === "metered" ? "It waits for a connection that is not metered" : f.waits === "battery" ? "It waits for the plug" : f.next !== null ? `The next one ${at(f.next)}` : every(0);
  if (f.problem) return said("asks", none ? "Nothing is safe there yet" : `It is behind. ${last}`, `${f.problem} ${f.next !== null ? `It tries again ${at(f.next)}.` : ""}`.trim());
  if (none) return said("asleep", last, next);
  const lost = [f.last.missed.length > 0 && `${files(f.last.missed.length)} could not be read`, f.last.online > 0 && `${files(f.last.online)} only in the cloud, not in it`, f.last.links > 0 && `${f.last.links.toLocaleString()} links not in it`, f.last.note].filter(Boolean).join(". ");
  return said(f.last.missed.length > 0 || f.dates[0].broken ? "asks" : "happy", last, lost ? `${lost}. ${next}` : next);
}

/** What an estimate says about the time, in the words of somebody who waits. */
export const lasts = (ms: number) => (ms < 60_000 ? "Less than a minute" : `About ${ms < 3_600_000 ? `${Math.round(ms / 60_000)} min` : time(Math.round(ms / 60_000) * 60_000)}`);

const and = (all: string[]) => (all.length > 1 ? `${all.slice(0, -1).join(", ")} and ${all.at(-1)}` : (all[0] ?? ""));

/** How a shared folder is doing. It says with whom it is the same, because somebody can be away. */
export function shareSays(s: Share): { mood: "happy" | "asks" | "awake" | "asleep"; title: string; about: string } {
  const said = (mood: "happy" | "asks" | "awake" | "asleep", title: string, about = "") => ({ mood, title, about });
  const here = s.partners.filter((p) => p.connected && p.taken).map((p) => p.name);
  const away = s.partners.filter((p) => p.taken && !p.connected).map((p) => p.name);
  switch (s.state) {
    case "off": return said("asleep", "Switched off");
    case "paused": return said("asleep", "Paused");
    case "missing": return said("asks", "The folder is not there", s.why);
    case "looking": return s.reading.of > 0 ? said("awake", "Reads the files for the first time", `${size(s.reading.bytes)} of ${size(s.reading.of)}`) : said("awake", "Looks at the files");
    case "waiting": return said("asleep", s.why || "Waits for the others", s.same ? `The same ${smallDay(s.same)}, ${clock(s.same)}` : "");
    case "comparing": return said("awake", "Compares");
    case "ready": return said("awake", "Ready", "Nothing was copied yet");
    case "busy": return said("awake", s.get.files > 0 && s.send.files > 0 ? "Fetches and sends" : s.send.files > 0 ? "Sends" : s.get.files > 0 ? "Fetches" : "At work");
    case "same": return said("happy", `The same as on ${and(here)}`, away.length > 0 ? `${and(away)} ${away.length === 1 ? "is" : "are"} away and will catch up` : "");
    case "trouble": return said("asks", `${files(s.problems)} not in step`);
  }
}

/** From 0 to 1: how much of everything is where it has to be. Null: nobody knows yet. */
export function sharePart(s: Share): number | null {
  if (s.state === "looking") return s.reading.of > 0 ? Math.min(s.reading.bytes / s.reading.of, 0.999) : null;
  const all = s.here.bytes + s.get.bytes;
  return s.state === "busy" && all > 0 ? Math.min(Math.max(0, 1 - Math.max(s.get.bytes, s.send.bytes) / all), 0.999) : null;
}

export const deviceSays = (d: Device) =>
  d.paused ? "Paused" : d.connected ? "Connected" : d.seen ? `Away since ${smallDay(d.seen)}, ${clock(d.seen)}` : "Not seen yet";

/** A code as it is written: capital letters in groups of four. */
export const asCode = (typed: string) => (typed.toUpperCase().replace(/[^A-Z0-9]/g, "").slice(0, 12).match(/.{1,4}/g) ?? []).join("-");

/** How it is with something that is sent once. */
export function parcelSays(p: Parcel): string {
  const all = `${files(p.files)}, ${size(p.bytes)}`;
  const long = p.ended ? `, ${smallDay(p.ended)}, ${clock(p.ended)}` : "";
  switch (p.stage) {
    case "counting": return `Looks at the files, ${all} so far`;
    case "asked": return p.out ? `Waits for ${p.name}. ${all}` : all;
    case "going": return p.why || (p.out ? "On its way" : p.now ? `Fetches ${leaf(p.now)}` : "Fetches the files");
    case "done": return `${p.out ? "It is there" : "It is here"}. ${all}${long}`;
    case "refused": return p.out ? `${p.name} said no${long}` : `You said no${long}`;
    case "stopped": return `Stopped. ${p.why}`.trim();
  }
}

const LOOKS: [string, RegExp][] = [
  ["picture", /\.(jpe?g|png|gif|webp|avif|bmp|ico|svg)$/i],
  ["film", /\.(mp4|m4v|webm|mov|mkv)$/i],
  ["sound", /\.(mp3|m4a|ogg|oga|opus|flac|wav)$/i],
  ["pdf", /\.pdf$/i],
  ["text", /\.(txt|md|csv|tsv|json|xml|ya?ml|toml|ini|cfg|conf|log|srt|vtt|html?|css|jsx?|tsx?|py|rs|go|java|c|h|cpp|cs|php|rb|sh|bat|ps1|sql|env)$/i],
];
export type Looks = "picture" | "film" | "sound" | "pdf" | "text";
/** How Kaeru can show a file itself. null: only its own program can. */
export const looks = (name: string) => (LOOKS.find(([, of]) => of.test(name))?.[0] ?? null) as Looks | null;

/** The last part of a path in a vault. */
export const inner = (path: string) => path.slice(path.lastIndexOf("/") + 1);

/** How a vault is, in a few words. */
export function vaultSays(v: Vault): { mood: "happy" | "asks" | "awake" | "asleep"; title: string; about: string } {
  const w = v.work;
  if (w) {
    const title = w.stopping ? "Stops" : { add: "Puts files in", take: "Brings files out", remove: "Removes files" }[w.what];
    const left = w.left === null ? "" : `, ${time(w.left)} left`;
    return { mood: "awake", title, about: w.what === "remove" ? `${w.files.toLocaleString()} so far` : `${size(w.done)} of ${size(w.all)}${w.speed > 0 ? `, ${size(w.speed)}/s` : ""}${left}` };
  }
  if (v.state === "closing") {
    const held = v.copies.filter((c) => c.held);
    const by = [...new Set(held.flatMap((c) => c.held!))];
    const wrong = v.copies.find((c) => c.problem);
    if (wrong) return { mood: "asks", title: "Cannot be locked yet", about: `${inner(wrong.path)} could not go back into it: ${wrong.problem}` };
    if (held.length === 0) return { mood: "asks", title: "Is about to be locked", about: "" };
    return { mood: "asks", title: `Waits for ${by.join(", ") || "a program"}`, about: `${held.map((c) => inner(c.path)).join(", ")} ${held.length === 1 ? "is" : "are"} still open there. It locks as soon as you close ${held.length === 1 ? "it" : "them"}.` };
  }
  if (v.state === "open") {
    const { idle, lock } = v.wishes;
    const alone = idle > 0 ? `after ${idle === 1 ? "a minute" : idle % 60 === 0 ? (idle === 60 ? "an hour" : `${idle / 60} hours`) : `${idle} minutes`} without use` : "";
    const both = [alone, lock ? "with the screen" : ""].filter(Boolean).join(" and ");
    return { mood: "happy", title: "Open", about: both ? `Locks by itself ${both}` : "Stays open until you lock it" };
  }
  if (!v.here) return { mood: "asleep", title: "Not here", about: `Is ${v.drive} connected, and the vault still in ${v.path}?` };
  if (v.waiting.length > 0) return { mood: "asks", title: "Locked", about: `${v.waiting.length === 1 ? `A changed copy of ${inner(v.waiting[0])} goes` : `Changed copies of ${v.waiting.length} files go`} into it when you open it` };
  return { mood: "asleep", title: "Locked", about: v.path };
}

/** What a disk says about itself, in a few words. */
export function diskSays(d: Disk): { title: string; facts: string[]; why: string[] } {
  const title = { healthy: "Healthy", warning: "Look after it", failing: "Copy everything off it now", unknown: "It does not say how it is" }[d.health];
  const facts = [
    d.celsius !== null && `${d.celsius} °C`,
    d.written !== null && `${size(d.written)} written`,
    d.hours !== null && `on for ${d.hours.toLocaleString()} hours`,
    d.sudden !== null && d.sudden > 0 && `lost its power ${d.sudden.toLocaleString()} times`,
  ].filter((f) => f !== false);
  const e = d.errors;
  const noted = e ? [`Windows noted ${e.count === 1 ? "an error" : `${e.count.toLocaleString()} errors`} in the last 30 days. ${when(e.last)}: ${e.what}.`] : [];
  return { title, facts, why: [...d.why, ...noted] };
}
export const diskKind = (d: Disk) => [d.spins === null ? "" : d.spins ? "hard disk" : "SSD", d.bus, size(d.size)].filter(Boolean).join(", ");

/** What an agent did, and how it came out. */
export function agentDid(e: AgentDid): { what: string; how: string; mood: "" | "good" | "bad" } {
  const how = { looked: "", denied: "turned away", allowed: "you said yes", refused: "you said no", lapsed: "nobody answered", failed: "did not work" }[e.how];
  const looked: Record<string, string> = { overview: "looked around", jobs: "looked at the copies", saved_copies: "looked at the saved copies" };
  const what = e.how === "looked" && e.about === "" ? (looked[e.tool] ?? e.tool) : e.how === "looked" && e.tool === "list_folder" ? `looked into ${e.about}` : e.how === "denied" ? `wanted ${e.about}` : e.how === "looked" ? e.about : `asked to ${e.about.charAt(0).toLowerCase()}${e.about.slice(1)}`;
  return { what: e.times > 1 ? `${what} (${e.times.toLocaleString()} times)` : what, how, mood: e.how === "allowed" ? "good" : e.how === "denied" || e.how === "failed" ? "bad" : "" };
}

/** The rules of a drive. Empty: there are none. */
export const ruleSays = (r?: Rule) => (r ? [r.limit > 0 && `at most ${r.limit} MB a second`, r.alone && "one thing at a time", r.verify && "everything is read again"].filter(Boolean).join(", ") : "");
