/** What the service tells. The names are those of crates/engine/src/{model,engine,run}.rs. */
export type State =
  | "queued" | "scanning" | "running" | "stopping" | "paused" | "waiting_device" | "waiting_space" | "waiting_answer"
  | "completed" | "problems" | "cancelled" | "failed";
export type Work = "copy" | "move";
export type IfExists = "ask" | "skip" | "replace" | "newer" | "both";
export type Count = { files: number; bytes: number };
export type Tally = Record<"all" | "left" | "done" | "same" | "skipped" | "question" | "busy" | "failed", Count>;
export type Options = { if_exists: IfExists; verify: boolean; limit: number; online: boolean };
export type Now = { name: string; size: number; at: number; phase: "looking" | "copying" | "checking" };
export type Job = {
  id: number; work: Work; state: State; reason: string; names: string[]; sources: string[]; target: string; target_drive: string;
  options: Options; created: number; started: number | null; finished: number | null; scanned: boolean; tally: Tally; settled: number;
  now: Now | null; speed: number; average: number; left: number | null; active: number; kept: number; line: number[];
};
export type Item = {
  id: number; name: string; size: number; modified: number; there: { size: number; modified: number } | null;
  note: string | null; text: string | null; detail: string | null;
};
export type Entry = { at: number; kind: string; text: string };
export type Settings = { theme: "system" | "light" | "dark"; options: Options; memory: number; notify: boolean };
export type System = { autostart: boolean; menu: boolean; version: string; data: string };
export type Plan = {
  target_drive: string; free: number | null; same_drive: boolean; one_hard_disk: boolean; hard_disk: boolean; usb: boolean;
};
export type Happened =
  | { event: "job"; job: Job } | { event: "gone"; id: number } | { event: "settings"; settings: Settings }
  | { event: "afresh" } | { event: "show" } | { event: "end" }
  // From the window's own program.
  | { event: "link"; up: boolean; why?: string } | { event: "over"; on: boolean } | { event: "drop"; paths: string[] };
