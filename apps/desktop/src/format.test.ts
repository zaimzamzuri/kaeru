import { expect, test } from "vitest";
import { drive, leaf, names, part, percent, size, time } from "./format";
import type { Job } from "./types";

test("numbers as Windows and people write them", () => {
  expect([0, 999, 1024, 3 * 2 ** 29, 150 * 2 ** 30].map(size)).toEqual(["0 B", "999 B", "1.0 KB", "1.5 GB", "150 GB"]);
  expect([400, 59_600, 3_725_000].map(time)).toEqual(["0 s", "1 min 00 s", "1 h 02 min"]);
  expect([86_399_000, 86_400_000, 273_600_000].map(time)).toEqual(["23 h 59 min", "1 day 0 h", "3 days 4 h"]);
  expect([names(["a"]), names(["a", "b", "c"])]).toEqual(["a", "a and 2 more"]);
  expect([drive("E:\\x\\y"), drive("\\\\nas\\films\\x"), leaf("E:\\x\\y\\"), leaf("E:\\")]).toEqual(["E:", "\\\\nas\\films", "y", "E:"]);
});

test("a job is at 100 % when it is over, and not before", () => {
  const job = (state: string, settled: number, scanned = true) => ({ state, settled, scanned, tally: { all: { bytes: 1000 } } }) as unknown as Job;
  expect(part(job("running", 1000))).toBeLessThan(1);
  expect(percent(part(job("running", 999.9))!)).toBe("99 %");
  expect(part(job("completed", 1000))).toBe(1);
  expect(part(job("scanning", 0, false))).toBeNull();
});
