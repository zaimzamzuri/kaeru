import { useEffect, useRef } from "react";
import { clock, day, files, long, size } from "./format";
import { Frog } from "./Frog";
import type { BackupDate } from "./types";

const STEP = 74;

/** All dates of a backup as lily pads, the newest on the right. The frog sits on the one that is looked at. */
export function Dates({ dates, chosen, choose }: { dates: BackupDate[]; chosen: string | null; choose: (date: string) => void }) {
  const all = dates.toReversed();
  const at = Math.max(0, all.findIndex((d) => d.date === chosen));
  const box = useRef<HTMLDivElement>(null);
  const before = useRef(at);
  const jumped = before.current !== at;
  useEffect(() => void (before.current = at), [at]);
  useEffect(() => {
    const b = box.current;
    if (b) b.scrollTo({ left: at * STEP + STEP / 2 - b.clientWidth / 2, behavior: "smooth" });
  }, [at, all.length]);
  // A date with much that is new has a large pad. The first one has everything, so it does not count for that.
  const most = Math.max(1, ...all.slice(1).map((d) => d.new_bytes));
  const wide = (d: BackupDate, n: number) => 26 + 28 * (n === 0 ? 1 : Math.sqrt(d.new_bytes / most));
  const key = (e: React.KeyboardEvent) => {
    const to = { ArrowLeft: at - 1, ArrowRight: at + 1, Home: 0, End: all.length - 1 }[e.key];
    if (to === undefined || !all[to]) return;
    e.preventDefault();
    choose(all[to].date);
    (box.current?.querySelectorAll("[role=radio]")[to] as HTMLElement | undefined)?.focus({ preventScroll: true });
  };
  const named = (n: number) => n === 0 || (all[n] !== undefined && day(all[n - 1].at) !== day(all[n].at));
  return (
    <div className="lake">
      <svg className="waves" aria-hidden="true">
        <pattern id="ripples" width="230" height="80" patternUnits="userSpaceOnUse"><path d="M14 9h34M66 70h22M120 6h16M150 72h44M196 12h20M30 74h18" /></pattern>
        <rect width="100%" height="100%" fill="url(#ripples)" />
      </svg>
      <div className="dates" ref={box}>
        <div className="shelf" role="radiogroup" aria-label="Dates" onKeyDown={key} style={{ width: all.length * STEP }}>
          {all.map((d, n) => (
            <button key={d.date} role="radio" aria-checked={n === at} tabIndex={n === at ? 0 : -1} style={{ left: n * STEP, width: STEP }} title={`${long(d.at)}\n${files(d.files)}, ${size(d.bytes)}\n${files(d.new_files)} new, ${size(d.new_bytes)}`} aria-label={`${long(d.at)}${d.pinned ? ", pinned" : ""}`} onClick={() => choose(d.date)}>
              <span className="day" style={{ maxWidth: named(n + 1) ? STEP - 10 : undefined }}>{named(n) ? day(d.at) : ""}</span>
              <svg viewBox="0 0 40 14" className="pad" style={{ width: wide(d, n) }}><ellipse cx="20" cy="7.5" rx="19.5" ry="6" /><path d="M21 7.2 27-1h9z" /></svg>
              {d.pinned && <svg viewBox="0 0 20 20" className="flower">{[0, 72, 144, 216, 288].map((r) => <ellipse key={r} cx="10" cy="5" rx="2.700" ry="4.600" transform={`rotate(${r} 10 10)`} />)}<circle cx="10" cy="10" r="2.500" /></svg>}
              <span className="clock">{clock(d.at)}</span>
              <span className={d.missed > 0 ? "plus missed" : "plus"}>{n === 0 ? size(d.bytes) : `+${size(d.new_bytes)}`}</span>
            </button>
          ))}
          <div className="frog" style={{ left: at * STEP + STEP / 2 }}><div key={at} className={jumped ? "leap" : ""}><Frog mood={jumped ? "awake" : "happy"} width={46} /></div></div>
        </div>
      </div>
    </div>
  );
}
