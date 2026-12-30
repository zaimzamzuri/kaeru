/** What the service tells. The names are those of crates/engine/src/{model,engine,run}.rs. */
export type State =
  | "queued" | "scanning" | "running" | "stopping" | "paused" | "waiting_device" | "waiting_space" | "waiting_answer"
  | "completed" | "problems" | "cancelled" | "failed";
export type Work = "copy" | "move" | "backup" | "restore";
export type IfExists = "ask" | "skip" | "replace" | "newer" | "both";
export type Count = { files: number; bytes: number };
export type Tally = Record<"all" | "left" | "done" | "same" | "skipped" | "question" | "busy" | "failed", Count>;
export type Options = { if_exists: IfExists; verify: boolean; limit: number; online: boolean };
export type Now = { name: string; size: number; at: number; phase: "looking" | "copying" | "checking" | "arranging" };
export type Job = {
  id: number; work: Work; state: State; reason: string; names: string[]; sources: string[]; target: string; target_drive: string;
  options: Options; pace: number; created: number; started: number | null; finished: number | null; scanned: boolean; tally: Tally; settled: number;
  now: Now | null; speed: number; average: number; left: number | null; active: number; kept: number; line: number[];
  backup: number | null; date: string;
};
export type Item = {
  id: number; name: string; size: number; modified: number; there: { size: number; modified: number } | null;
  note: string | null; text: string | null; detail: string | null; path: string | null;
};
export type Entry = { at: number; kind: string; text: string };
export type ClipKind = "text" | "link" | "picture" | "files";
export type Clip = {
  id: number; at: number; pinned: boolean; bytes: number; kind: ClipKind; text: string; more: boolean; hidden: boolean;
  from: string | null; program: string | null; width: number; height: number; files: number; rich: boolean;
};
export type Clips = { clips: Clip[]; found: number; all: number; bytes: number };
export type ClipWishes = {
  on: boolean; paused: boolean; count: number; days: number; megabytes: number; pictures: boolean; hide: boolean; skip: string[]; keys: string;
};
/** When hidden folders are hidden again. `idle` is in minutes, 0 means never. */
export type HideWishes = { start: boolean; lock: boolean; ends: boolean; idle: number };
export type HiddenFolder = { id: number; path: string; drive: string; is: "hidden" | "shown" | "away" | "gone" | "another" };
export type Settings = { theme: "system" | "light" | "dark"; options: Options; memory: number; notify: boolean; clipboard: ClipWishes; hide: HideWishes; drives: Record<string, Rule> };
/** Programs with an AI in them: what they may see, what they ask for, and what they did. */
export type AgentAsk = { id: number; at: number; until: number; agent: string; title: string; lines: string[]; warn: string };
export type AgentDid = { at: number; agent: string; tool: string; about: string; how: "looked" | "denied" | "allowed" | "refused" | "lapsed" | "failed"; times: number; job: number | null };
export type Agents = { on: boolean; folders: { id: number; path: string; may: "look" | "change"; there: boolean }[]; requests: AgentAsk[]; log: AgentDid[]; program: string };
/** What holds for everything that goes to one drive or comes from it. */
export type Rule = { limit: number; alone: boolean; verify: boolean };
/** A copy that has a name. `away`: drives that are not connected. */
export type Saved = { id: number; name: string; work: "copy" | "move"; sources: string[]; target: string; target_drive: string; options: Options; away: string[] };
/** How a disk is. Unknown is not healthy: nobody says. */
export type Disk = {
  number: number; name: string; bus: string; size: number; spins: boolean | null; health: "unknown" | "healthy" | "warning" | "failing"; why: string[];
  celsius: number | null; used: number | null; hours: number | null; written: number | null; sudden: number | null; errors: { count: number; last: number; what: string } | null;
};
export type System = { autostart: boolean; menu: boolean; portable: boolean; version: string; data: string; keys_wrong: string | null; folders: string[] };
/** How many of the newest dates of each kind stay. Null: all of them. */
export type Keep = { latest: number; hours: number | null; days: number | null; weeks: number | null; months: number | null };
export type BackupWishes = { every: number; keep: Keep; leave_out: string[]; limit: number; online: boolean };
export type BackupDate = {
  date: string; at: number; files: number; bytes: number; new_files: number; new_bytes: number; gone: number; missed: number; pinned: boolean;
};
export type Backup = {
  id: number; name: string; sources: { name: string; path: string; here: boolean }[]; folder: string; drive: string; here: boolean;
  same_disk: boolean; free: number | null; wishes: BackupWishes; created: number; tried: number | null; done: number | null; problem: string;
  dates: BackupDate[]; next: number | null; job: Job | null; tidying: boolean;
};
/** A place far away. The secret that belongs to it is never told again. */
export type FarPlace =
  | { kind: "folder"; path: string }
  | { kind: "s3"; endpoint: string; region: string; bucket: string; folder: string; key: string }
  | { kind: "ssh"; host: string; user: string; port: number; folder: string; identity: string };
/** `limit` is in megabits a second. `metered` and `battery`: whether it also comes by itself then. */
export type FarWishes = BackupWishes & { metered: boolean; battery: boolean };
export type FarDate = BackupDate & { older: number; broken: boolean; computer: string; sources: { name: string; path: string }[] };
export type FarWork = {
  what: "backup" | "restore" | "plan" | "check" | "learn"; phase: "looking" | "sending" | "listing" | "tidying" | "fetching" | "checking";
  name: string; files: number; all: number; done: number; sent: number; speed: number; left: number | null; began: number; stopping: boolean;
};
/** A backup far away, sealed. `open`: for how many more seconds its password is not needed. */
export type Far = {
  id: number; name: string; where: string; place: FarPlace; sources: { name: string; path: string; here: boolean }[]; wishes: FarWishes;
  created: number; tried: number | null; done: number | null; problem: string; vain: number; next: number | null; waits: "metered" | "battery" | null;
  last: { missed: [string, string][]; sent: number; time: number; note: string; online: number; links: number };
  dates: FarDate[]; stored: number; open: number | null; work: FarWork | null;
  came: { what: FarWork["what"]; at: number; done?: unknown; problem?: string; stopped?: boolean } | null;
};
export type Seen = {
  name: string; path: string; folder: boolean; files: number; size: number; modified: number; missing?: boolean; text?: string | null; old: string | null; link?: string | null;
};
export type Estimate = {
  id: number; state: "counting" | "measuring" | "done" | "stopped" | "failed"; reason: string; files: number; bytes: number; new_files: number;
  new_bytes: number; online: number; unread: number; drive: string; free: number | null; fits: boolean; same_disk: boolean; speed: number | null;
  each: number | null; time: number | null;
};
export type Plan = {
  target_drive: string; free: number | null; same_drive: boolean; one_hard_disk: boolean; hard_disk: boolean; usb: boolean;
};
export type FoundKind = "sum" | "match" | "wrong" | "missing" | "unread" | "same" | "different" | "only_first" | "only_second";
export type Check = {
  id: number; what: "files" | "folders" | "twins" | "backup"; folder?: string; date?: string; places?: string[]; twins?: { groups: number; extra: number; bytes: number }; files?: string[]; sum?: string; first?: string; second?: string; content?: boolean;
  state: "queued" | "looking" | "running" | "stopped" | "done" | "failed"; reason: string; all: Count; done: Count; now: string | null;
  speed: number; remaining: number | null; active: number; counts: Partial<Record<FoundKind, number>>; promised: number; unmet: number;
  finished: number | null;
};
export type Found = {
  name: string; kind: FoundKind; size: number; modified: number; other: { size: number; modified: number } | null;
  sha256: string | null; blake3: string | null; wanted: string | null; text: string | null; detail: string | null;
};
/** Files with the same content. */
export type Twins = { size: number; files: { path: string; modified: number; names: string[] }[] };
export type Holder = {
  pid: number; began: string; name: string; path: string | null; kind: "app" | "explorer" | "mine" | "service" | "system";
  window: boolean; can_end: boolean; files: string[]; count: number;
};
export type Who = {
  id: number; paths: string[]; state: "looking" | "done" | "stopped" | "failed"; reason: string; looked: number; now: string | null;
  hidden: number; holders: Holder[];
};
/** Both ways, only from here to the others, or only from them to here. */
export type SyncWay = "both" | "send" | "take";
export type Partner = {
  id: number; name: string; connected: boolean; taken: boolean; started: boolean; paused: boolean; looked: boolean; way: SyncWay; needs: Count;
};
export type Share = {
  id: number; folder: string; label: string; path: string; way: SyncWay; leave_out: string[]; days: number; paused: boolean; started: boolean;
  looked: boolean; state: "off" | "paused" | "missing" | "looking" | "waiting" | "comparing" | "ready" | "busy" | "same" | "trouble"; why: string; deaf: string;
  here: Count; get: Count; send: Count; small: number; gone: number; old: number; conflicts: number; now: string; down: number; up: number;
  fetched: number; given: number; left_ms: number | null; reading: { files: number; bytes: number; of: number }; problems: number;
  partners: Partner[]; same: number | null; kept: string;
};
/** Another computer. `at` is where it was the last time, `fixed` where the user says it is. */
export type Device = {
  id: number; name: string; mark: string; connected: boolean; paused: boolean; at: string; fixed: string; seen: number | null; speed: number;
  /** Its files come without a question. What is copied here goes there by itself. What it sends goes into the clipboard here. */
  takes: boolean; clips_out: boolean; clips_in: boolean;
};
export type Offer = { device: number; name: string; folder: string; label: string; files: number; bytes: number; known: boolean };
export type SyncWishes = { name: string; port: number; find: boolean; up: number; down: number; minutes: number; quiet: number; inbox: string };
/** Something that is sent once. `inbox`: where it goes if nothing else is chosen. */
export type Parcel = {
  id: number; out: boolean; device: number; name: string; label: string; files: number; bytes: number; here_files: number; here_bytes: number; missed: number;
  stage: "counting" | "asked" | "going" | "done" | "refused" | "stopped"; why: string; to: string; now: string; speed: number; left_ms: number | null; made: number; ended: number | null; inbox?: string;
};
/** Something that was copied on another computer and waits for a click here. */
export type SentClip = { id: number; device: number; name: string; kind: "text" | "link" | "picture"; bytes: number; at: number };
export type Sync = SyncWishes & {
  on: boolean; listening: boolean; why: string; addresses: string[]; mark: string; code: string; code_seconds: number;
  devices: Device[]; shares: Share[]; offers: Offer[]; parcels: Parcel[]; clips: SentClip[]; clipboard: boolean; hears_copies: boolean; inbox_now: string;
};
/** What a phone or a folder may do on the page for phones. */
export type May = "look" | "add" | "change";
export type Guest = { id: number; name: string; may: May; since: number; seen: number; here: boolean };
export type PhoneShare = { id: number; name: string; path: string | null; backup: number | null; may: May; there: boolean };
/** The page for phones in the home network. `picture` is the code as dots, one text of 0 and 1 for each line. */
export type Phone = {
  on: boolean; port: number; days: number; listening: boolean; why: string; addresses: string[]; fingerprint: string | null; bin: boolean;
  wall: { open: boolean; public: boolean } | null; guests: Guest[]; shared: PhoneShare[];
  code: string | null; code_seconds: number | null; link: string | null; picture: string[] | null;
};
/** A readable copy of a file for another program. `held`: the vault should be locked, and these programs still have it open. */
export type VaultCopy = { id: string; path: string; file: string; held: string[] | null; problem: string };
export type VaultWork = { what: "add" | "take" | "remove"; name: string; files: number; all_files: number; all: number; done: number; speed: number; left: number | null; began: number; stopping: boolean };
export type VaultCame = { what: VaultWork["what"]; at: number; problem: string | null; came: { files: number; bytes: number; skipped: number; failed: number; named: [string, string][]; binned: number; stopped: boolean } };
/** A folder that is really locked. `turn` goes up when something in it changes. */
export type Vault = {
  id: string; name: string; path: string; drive: string; here: boolean; added: number; wishes: { lock: boolean; idle: number };
  state: "locked" | "open" | "closing"; left_open: number | null; turn: number | null; copies: VaultCopy[]; waiting: string[]; work: VaultWork | null; came: VaultCame | null;
};
export type VaultNode = { name: string; path: string; kind: "file" | "folder" | "link"; size: number; modified: number };
export type VaultList = { path: string; all: number; size?: number; nodes: VaultNode[]; cut: boolean; strange: number };
export type Drive = {
  id: string; root: string; label: string; format: string; kind: string; spins: boolean | null; usb: boolean; size: number; free: number;
  disks: number[]; device: { id: string; name: string } | null; jobs: number[];
};
export type Ejected =
  | { state: "gone" | "still_there" } | { state: "busy"; jobs: string[] } | { state: "kept"; why: string; by: { pid: number; name: string } | null };
export type Happened =
  | { event: "job"; job: Job } | { event: "gone"; id: number } | { event: "settings"; settings: Settings }
  | { event: "check"; check: Check } | { event: "check_gone"; id: number } | { event: "who"; who: Who }
  | { event: "backup"; backup: Backup } | { event: "backup_gone"; id: number } | { event: "estimate"; estimate: Estimate }
  | { event: "offsite"; backup?: Far; gone?: number } | { event: "vault"; vault?: Vault; gone?: string }
  | { event: "sync"; sync: Sync } | { event: "page"; page: Phone }
  | { event: "clips" } | { event: "hidden" } | { event: "saved" } | { event: "agents"; agents: Agents } | { event: "afresh" } | { event: "show"; page: string | null } | { event: "end" }
  // From the window's own program.
  | { event: "keys"; wrong: string | null } | { event: "quick" } | { event: "link"; up: boolean; why?: string } | { event: "over"; on: boolean } | { event: "drop"; paths: string[] };
