import { useEffect, useRef } from "react";
import { Frog, type Mood } from "./Frog";
import { drive, leaf, part, percent } from "./format";
import type { Job } from "./types";

const JUMPS = 10;

function moodOf(job: Job): Mood {
  if (job.state === "completed") return "happy";
  if (job.state === "waiting_answer" || job.state === "problems" || job.state === "failed") return "asks";
  if (job.state === "running" || job.state === "scanning" || job.state === "stopping") return "awake";
  return "asleep";
}

/** The way from one drive to the other. The frog jumps once for every tenth that has really arrived. */
export function Pond({ job }: { job: Job }) {
  const p = part(job) ?? 0;
  const stone = Math.floor(p * JUMPS);
  const before = useRef(stone);
  useEffect(() => void (before.current = stone), [stone]);
  const from = [...new Set(job.sources.map(drive))].join(", ");
  const label = `${percent(p)} of the way from ${from} to ${job.target_drive}`;
  const jumped = before.current !== stone;
  const at = (n: number) => ({ left: `${n * JUMPS}%` });
  const folders = [...new Set(job.sources.map((s) => leaf(s.replace(/\\[^\\]+\\*$/, ""))))];
  return (
    <div className="pond" role="img" aria-label={label}>
      <div className="water">
        <svg className="waves" aria-hidden="true">
          <pattern id="waves" width="230" height="56" patternUnits="userSpaceOnUse">
            <path d="M14 13h34M66 33h22M120 9h16M150 44h44M196 21h20M30 48h18" />
          </pattern>
          <rect width="100%" height="100%" fill="url(#waves)" />
        </svg>
        <div className="way">
          {Array.from({ length: JUMPS + 1 }, (_, n) => (
            <svg key={n} viewBox="0 0 40 14" className={`pad ${n % JUMPS === 0 ? "shore" : ""} ${n <= stone ? "passed" : ""}`} style={at(n)}>
              <ellipse cx="20" cy="7.5" rx="19.5" ry="6" />
              <path d="M21 7.2 27-1h9z" />
            </svg>
          ))}
          {jumped && <i key={`ring ${stone}`} className="ring" style={at(stone)} />}
          <div className="frog" style={at(stone)}>
            <div key={stone} className={jumped ? "leap" : ""}>
              <Frog mood={moodOf(job)} width={62} />
            </div>
          </div>
        </div>
      </div>
      <div className="ends">
        <span>{from}<small>{folders.slice(0, 2).filter((f) => f !== from).join(", ")}</small></span>
        <span>{job.target_drive}<small>{leaf(job.target)}</small></span>
      </div>
    </div>
  );
}

/** How fast it was, over the time at work. */
export function Line({ line }: { line: number[] }) {
  if (line.length < 3) return null;
  const most = Math.max(...line, 1);
  const points = line.map((v, i) => `${((i / (line.length - 1)) * 300).toFixed(1)} ${(58 - (v / most) * 52).toFixed(1)}`);
  return (
    <svg className="line" viewBox="0 0 300 60" preserveAspectRatio="none" aria-hidden="true">
      <path className="under" d={`M0 60L${points.join("L")}L300 60z`} />
      <path className="over" d={`M${points.join("L")}`} vectorEffect="non-scaling-stroke" />
    </svg>
  );
}
