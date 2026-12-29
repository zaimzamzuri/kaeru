import { expect, test } from "vitest";
import { backupSays, day, drive, ejectSays, every, helps, hiddenSays, keyName, lasts, leaf, names, part, percent, size, time, verdict, whoSays } from "./format";
import type { Backup, Check, HiddenFolder, Holder, Job, Who } from "./types";

test("numbers as Windows and people write them", () => {
  expect([0, 999, 1024, 3 * 2 ** 29, 150 * 2 ** 30].map(size)).toEqual(["0 B", "999 B", "1.0 KB", "1.5 GB", "150 GB"]);
  expect([400, 59_600, 3_725_000].map(time)).toEqual(["0 s", "1 min 00 s", "1 h 02 min"]);
  expect([86_399_000, 86_400_000, 273_600_000].map(time)).toEqual(["23 h 59 min", "1 day 0 h", "3 days 4 h"]);
  expect([names(["a"]), names(["a", "b", "c"])]).toEqual(["a", "a and 2 more"]);
  expect([drive("E:\\x\\y"), drive("\\\\nas\\films\\x"), leaf("E:\\x\\y\\"), leaf("E:\\")]).toEqual(["E:", "\\\\nas\\films", "y", "E:"]);
});

test("a check never says that something is fine when it is not", () => {
  const say = (counts: Check["counts"], more: Partial<Check> = {}) =>
    verdict({ what: "files", state: "done", reason: "", active: 0, promised: 0, done: { files: 0, bytes: 0 }, all: { files: Object.values(counts).reduce((a, b) => a + b, 0), bytes: 0 }, counts, ...more } as Check);
  const mood = (...x: Parameters<typeof say>) => say(...x).mood;
  expect(say({ match: 1 }, { promised: 1 }).title).toBe("It matches");
  expect(say({ match: 3 }, { promised: 3 }).title).toBe("All 3 files match");
  expect(say({ match: 2, wrong: 1 }, { promised: 3 })).toMatchObject({ mood: "asks", title: "1 file does not match" });
  expect(say({ sum: 3 }, { promised: 1 })).toMatchObject({ mood: "asks", title: "None of these files has this sum" });
  expect([mood({ sum: 1 }), mood({ match: 9, missing: 1 }), mood({ match: 9, unread: 1 })]).toEqual(["happy", "asks", "asks"]);
  const two = { what: "folders" } as const;
  expect([mood({ same: 4 }, two), mood({ same: 4, only_first: 1 }, two), mood({ same: 4, unread: 1 }, two)]).toEqual(["happy", "asks", "asks"]);
  expect(mood({ match: 1 }, { state: "stopped" })).toBe("asleep");
  const twins = (extra: number, bytes: number, more = {}) => say({}, { what: "twins", twins: { groups: extra, extra, bytes }, ...more });
  expect([twins(0, 0).title, twins(2, 3 * 2 ** 30).title]).toEqual(["No file is there twice", "Duplicates take 3.0 GB"]);
  expect(twins(0, 0, { state: "stopped" }).title).toBe("Stopped");
});

test("keys as the desktop program understands them", () => {
  expect(["KeyV", "Digit7", "F12", "PageUp", "Space"].map(keyName)).toEqual(["V", "7", "F12", "PageUp", "Space"]);
  expect(["ShiftLeft", "MetaLeft", "Enter", "Escape", "Tab", "Numpad1", "KeyÄ"].map(keyName)).toEqual(Array(7).fill(null));
});

test("a job is at 100 % when it is over, and not before", () => {
  const job = (state: string, settled: number, scanned = true) => ({ state, settled, scanned, tally: { all: { bytes: 1000 } } }) as unknown as Job;
  expect(part(job("running", 1000))).toBeLessThan(1);
  expect(percent(part(job("running", 999.9))!)).toBe("99 %");
  expect(part(job("completed", 1000))).toBe(1);
  expect(part(job("scanning", 0, false))).toBeNull();
});

test("how a hidden folder is", () => {
  const says = (is: string) => hiddenSays({ id: 1, path: "H:\\Work", drive: "H:", is } as HiddenFolder);
  expect([says("hidden"), says("shown"), says("away")]).toEqual(["Hidden", "Shown for now", "H: is not connected"]);
});

test("who uses it, and a drive that stays", () => {
  const holder = { name: "Player", kind: "app", window: true } as Holder;
  const who = (state: string, holders: Holder[]) => whoSays({ state, holders, looked: 3, reason: "" } as unknown as Who);
  expect(who("done", [])).toMatchObject({ mood: "happy", title: "No program was found that uses it" });
  expect(who("done", [holder])).toMatchObject({ mood: "asks", title: "Player uses it" });
  // Not "nobody" as long as it was not looked at to the end.
  expect([who("looking", []).title, who("stopped", []).title]).toEqual(["Looks who uses it", "Stopped before the end"]);
  expect(helps({ ...holder, kind: "system" })).toContain("leaves it alone");
  expect(ejectSays({ state: "gone" }, "H:")).toBe("H: can be pulled out now.");
  expect(ejectSays({ state: "still_there" }, "H:")).toContain("Leave H: in");
});

test("a backup never says that it is fine when it is not", () => {
  const now = Date.now();
  const b = (more: object = {}) => ({ id: 1, name: "Mine", sources: [{}], drive: "E:", here: true, done: now, problem: "", tidying: false, next: now + 1, dates: [{ missed: 0 }], ...more }) as unknown as Backup;
  const job = (state: string, phase = "copying") => ({ state, work: "backup", reason: "why", now: { phase }, tally: { failed: { files: 1 }, busy: { files: 2 }, skipped: { files: 9 } } }) as unknown as Job;
  const mood = (x: Backup, j: Job | null = null) => backupSays(x, j).mood;
  expect(backupSays(b(), null)).toMatchObject({ mood: "happy", title: expect.stringMatching(/^Last backup today, /) });
  expect(backupSays(b({ dates: [], done: null }), null)).toMatchObject({ mood: "asleep", title: "No backup yet" });
  expect([mood(b({ here: false })), mood(b({ problem: "E: is broken" })), mood(b(), job("failed")), mood(b(), job("problems")), mood(b(), job("running"))]).toEqual(["asleep", "asks", "asks", "asks", "awake"]);
  expect(backupSays(b(), job("problems")).title).toBe("3 files could not be backed up");
  expect(backupSays(b(), job("running", "arranging")).title).toBe("Puts the new date together");
  expect(backupSays(b({ dates: [{ missed: 4 }] }), null).about).toContain("4 files not in it");
  const check = (counts: Check["counts"]) => verdict({ what: "backup", state: "done", active: 0, all: { files: 3, bytes: 0 }, done: { files: 3, bytes: 0 }, counts } as Check);
  expect([check({ match: 3 }).title, check({ match: 2, missing: 1 })]).toEqual(["All 3 files are as they were written", expect.objectContaining({ mood: "asks", title: "1 file is not as it was written" })]);
});

test("dates and waiting as people say it", () => {
  const noon = new Date(2026, 11, 29, 12).getTime();
  expect([day(noon, noon), day(new Date(2026, 11, 28, 23, 59).getTime(), noon)]).toEqual(["Today", "Yesterday"]);
  expect([every(60), every(45)]).toEqual(["Every hour", "Every 45 minutes"]);
  expect([20_000, 600_000, 7_260_000, 273_600_000].map(lasts)).toEqual(["Less than a minute", "About 10 min", "About 2 h 01 min", "About 3 days 4 h"]);
});
