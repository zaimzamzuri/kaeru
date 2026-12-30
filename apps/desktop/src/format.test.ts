import { expect, test } from "vitest";
import { agentDid, asCode, backupSays, day, diskKind, diskSays, drive, ruleSays, ejectSays, every, farPart, farSays, helps, hiddenSays, keyName, lasts, leaf, names, part, percent, sharePart, shareSays, size, smallDay, time, vaultSays, verdict, whoSays, inner, looks } from "./format";
import type { Vault, Backup, Check, Disk, Far, FarWork, HiddenFolder, Holder, Job, Share, Who } from "./types";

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

test("a shared folder says with whom it is the same", () => {
  const partner = (name: string, more: object = {}) => ({ id: 1, name, connected: true, taken: true, needs: { files: 0, bytes: 0 }, ...more });
  const none = { files: 0, bytes: 0 };
  const s = (more: object = {}) => ({ state: "same", why: "", here: { files: 3, bytes: 300 }, get: none, send: none, reading: { files: 0, bytes: 0, of: 0 }, partners: [partner("Desk"), partner("Laptop")], problems: 0, same: null, ...more }) as unknown as Share;
  expect(shareSays(s())).toMatchObject({ mood: "happy", title: "The same as on Desk and Laptop", about: "" });
  expect(shareSays(s({ partners: [partner("Desk"), partner("Laptop", { connected: false })] }))).toMatchObject({ title: "The same as on Desk", about: "Laptop is away and will catch up" });
  expect([shareSays(s({ state: "missing", why: "E: is away" })), shareSays(s({ state: "trouble", problems: 1 })).title]).toEqual([{ mood: "asks", title: "The folder is not there", about: "E: is away" }, "1 file not in step"]);
  expect([shareSays(s({ state: "busy", get: { files: 1, bytes: 1 } })).title, shareSays(s({ state: "busy", send: { files: 1, bytes: 1 } })).title]).toEqual(["Fetches", "Sends"]);
  // Never whole before it is.
  expect([sharePart(s()), sharePart(s({ state: "busy", get: { files: 1, bytes: 100 } })), sharePart(s({ state: "busy", get: { files: 1, bytes: 0 } })), sharePart(s({ state: "looking", reading: { files: 1, bytes: 5, of: 10 } }))]).toEqual([null, 0.75, 0.999, 0.5]);
  expect([asCode("k7qf 2m9x-tr4h99"), asCode("k7qf2"), asCode("")]).toEqual(["K7QF-2M9X-TR4H", "K7QF-2", ""]);
});

test("a backup far away never says that it is safe while it is not", () => {
  const now = Date.now();
  const f = (more: object = {}) => ({ sources: [{ name: "Mine" }], dates: [{ at: now, missed: 0, broken: false, computer: "Desk" }], done: now, problem: "", next: now + 60_000 * 5, waits: null, last: { missed: [], online: 0, links: 0, note: "" }, work: null, ...more }) as unknown as Far;
  const w = (more: object = {}) => ({ what: "backup", phase: "sending", files: 1, all: 100, done: 100, stopping: false, ...more }) as unknown as FarWork;
  expect(farSays(f())).toMatchObject({ mood: "happy", title: expect.stringMatching(/^Last backup today/) });
  expect(farSays(f({ dates: [], done: null, work: w() }))).toEqual({ mood: "awake", title: "Sends", about: "Nothing is safe there before this is done" });
  expect(farSays(f({ dates: [], done: null, problem: "No line." }))).toMatchObject({ mood: "asks", title: "Nothing is safe there yet", about: expect.stringMatching(/^No line. It tries again/) });
  expect(farSays(f({ problem: "No line." }))).toMatchObject({ mood: "asks", title: expect.stringMatching(/^It is behind. Last backup today/) });
  expect(farSays(f({ last: { missed: [["a", "b"]], online: 0, links: 0, note: "" } }))).toMatchObject({ mood: "asks", about: expect.stringMatching(/^1 file could not be read/) });
  expect([farSays(f({ sources: [] })).mood, farSays(f({ waits: "metered" })).about]).toEqual(["asleep", "It waits for a connection that is not metered"]);
  // Never whole before it is.
  expect([farPart(w()), farPart(w({ phase: "looking" })), farPart(w({ what: "learn", phase: "fetching" })), farPart(w({ done: 25 }))]).toEqual([0.999, null, null, 0.25]);
  expect([smallDay(new Date(2026, 11, 22).getTime(), new Date(2026, 11, 30).getTime())[0], smallDay(now)]).toEqual([day(new Date(2026, 11, 22).getTime(), new Date(2026, 11, 30).getTime())[0], "today"]);
});

test("a vault says how it is", () => {
  const v: Vault = { id: "a", name: "Private", path: "D:\\Private", drive: "Data (D:)", here: true, added: 0, wishes: { lock: true, idle: 15 }, state: "locked", left_open: null, turn: null, copies: [], waiting: [], work: null, came: null };
  const says = (more: Partial<Vault>) => { const s = vaultSays({ ...v, ...more }); return [s.mood, s.title, s.about]; };
  expect(says({})).toEqual(["asleep", "Locked", "D:\\Private"]);
  expect(says({ here: false })[1]).toBe("Not here");
  expect(says({ waiting: ["a/b.txt"] })[2]).toBe("A changed copy of b.txt goes into it when you open it");
  expect(says({ state: "open" })[2]).toBe("Locks by itself after 15 minutes without use and with the screen");
  expect(says({ state: "open", wishes: { lock: false, idle: 120 } })[2]).toBe("Locks by itself after 2 hours without use");
  expect(says({ state: "open", wishes: { lock: false, idle: 0 } })[2]).toBe("Stays open until you lock it");
  const copy = { id: "c", path: "x/letter.docx", file: "", held: ["Word"], problem: "" };
  expect(says({ state: "closing", copies: [copy] })).toEqual(["asks", "Waits for Word", "letter.docx is still open there. It locks as soon as you close it."]);
  const work = { what: "add" as const, name: "", files: 1, all_files: 2, all: 2048, done: 1024, speed: 1024, left: 1000, began: 0, stopping: false };
  expect(says({ state: "open", work })).toEqual(["awake", "Puts files in", "1.0 KB of 2.0 KB, 1.0 KB/s, 1 s left"]);
  expect([looks("a.JPG"), looks("b.mkv"), looks("c.docx"), looks("d.html"), inner("a/b/c"), inner("c")]).toEqual(["picture", "film", null, "text", "c", "c"]);
});

test("a disk that says nothing is not called healthy", () => {
  const d: Disk = { number: 0, name: "Green 500", bus: "SATA", size: 500 * 2 ** 30, spins: true, health: "unknown", why: [], celsius: null, used: null, hours: null, written: null, sudden: null, errors: null };
  expect(diskSays(d)).toEqual({ title: "It does not say how it is", facts: [], why: [] });
  expect(diskKind(d)).toBe("hard disk, SATA, 500 GB");
  expect(diskKind({ ...d, spins: null, bus: "USB" })).toBe("USB, 500 GB");
  const good = diskSays({ ...d, health: "healthy", celsius: 0, written: 2 ** 40, hours: 1, sudden: 0 });
  expect([good.title, good.facts.slice(0, 2), good.facts.length]).toEqual(["Healthy", ["0 °C", "1.0 TB written"], 3]);
  const bad = diskSays({ ...d, health: "failing", why: ["It says itself that it will fail."], errors: { count: 1, last: Date.now(), what: "a block could not be read" } });
  expect([bad.title, bad.why.length, bad.why[1]]).toEqual(["Copy everything off it now", 2, expect.stringMatching(/^Windows noted an error in the last 30 days\. .*: a block could not be read\.$/)]);
});

test("what an agent did", () => {
  const did = { at: 0, agent: "A", tool: "overview", about: "", how: "looked" as const, times: 1, job: null };
  expect(agentDid(did)).toEqual({ what: "looked around", how: "", mood: "" });
  expect(agentDid({ ...did, tool: "list_folder", about: "E:\\Films", times: 3 }).what).toBe("looked into E:\\Films (3 times)");
  expect(agentDid({ ...did, tool: "copy", about: "Copy 3 things", how: "refused" })).toEqual({ what: "asked to copy 3 things", how: "you said no", mood: "" });
  expect(agentDid({ ...did, about: "C:\\x", how: "denied" })).toEqual({ what: "wanted C:\\x", how: "turned away", mood: "bad" });
});

test("the rules of a drive in words", () => {
  expect(ruleSays()).toBe("");
  expect(ruleSays({ limit: 0, alone: false, verify: false })).toBe("");
  expect(ruleSays({ limit: 40, alone: true, verify: true })).toBe("at most 40 MB a second, one thing at a time, everything is read again");
});
