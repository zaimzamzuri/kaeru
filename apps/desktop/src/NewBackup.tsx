import { ChevronDown, ChevronRight, File, FolderOpen, FolderPlus, HardDrive, LockKeyhole, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { ask, choose, hear, system } from "./bridge";
import { NewFar } from "./Far";
import { drive, driveName, EVERY, every, files, lasts, leaf, size } from "./format";
import type { Backup, BackupWishes, Drive, Estimate, Keep } from "./types";

export const USUAL: BackupWishes = { every: 60, keep: { latest: 10, hours: 24, days: 30, weeks: 52, months: null }, leave_out: ["~$*", "*.tmp", "Thumbs.db"], limit: 0, online: false };
const KEEP: [keyof Keep, string][] = [["latest", "The newest"], ["hours", "Hourly"], ["days", "Daily"], ["weeks", "Weekly"], ["months", "Monthly"]];

/** How often, what stays and what is left out. */
export function WishList({ wishes, change, mbit }: { wishes: BackupWishes; change: (w: BackupWishes) => void; mbit?: boolean }) {
  const count = (name: keyof Keep) => (
    <label key={name}>
      <span>{KEEP.find(([n]) => n === name)![1]}</span>
      <input type="number" min={name === "latest" ? 1 : 0} max={100000} placeholder="all" value={wishes.keep[name] ?? ""} onChange={(e) => {
        const n = Number.isNaN(e.target.valueAsNumber) ? null : Math.max(0, Math.floor(e.target.valueAsNumber));
        change({ ...wishes, keep: { ...wishes.keep, [name]: name === "latest" ? Math.max(1, n ?? 1) : n } });
      }} />
    </label>
  );
  return (
    <div className="choices">
      <div className="field keep"><span>How many dates stay<small>Empty means all of them. Pinned dates always stay. Old ones go only after a new one is safe.</small></span><div>{KEEP.map(([name]) => count(name))}</div></div>
      <label className="long"><span>Leave out<small>One on each line: a name such as node_modules or *.tmp, or a whole path.</small></span>
        <textarea rows={3} spellCheck={false} value={wishes.leave_out.join("\n")} onChange={(e) => change({ ...wishes, leave_out: e.target.value.split("\n") })} />
      </label>
      <label><span>{mbit ? "At most, in megabits a second" : "At most, in MB a second"}<small>0 is as fast as it goes.{mbit && " Lines are sold in megabits: 8 of them are 1 MB."}</small></span><input type="number" min={0} max={100000} value={wishes.limit} onChange={(e) => change({ ...wishes, limit: Math.max(0, Math.floor(e.target.valueAsNumber || 0)) })} /></label>
      <label><span>Also files that are only in the cloud<small>They are downloaded for it. Otherwise they are not in the backup.</small></span><input type="checkbox" role="switch" checked={wishes.online} onChange={(e) => change({ ...wishes, online: e.target.checked })} /></label>
    </div>
  );
}

export const HowOften = ({ value, change }: { value: number; change: (n: number) => void }) => (
  <select aria-label="How often" value={value} onChange={(e) => change(Number(e.target.value))}>
    {!EVERY.some(([n]) => n === value) && <option value={value}>{every(value)}</option>}
    {EVERY.map(([n, t]) => <option key={n} value={n}>{t}</option>)}
  </select>
);

/** Lines that somebody left empty are no wish. */
export const tidy = <W extends BackupWishes>(w: W): W => ({ ...w, leave_out: w.leave_out.map((l) => l.trim()).filter(Boolean) });

/** How much, how fast and how long, before it begins. */
export function Forecast({ ask: args }: { ask: object | null }) {
  const [e, setE] = useState<Estimate | string | null>(null);
  const key = args && JSON.stringify(args);
  useEffect(() => {
    if (!key) return setE(null);
    let [gone, id, leave] = [false, 0, () => {}];
    const take = (v: Estimate) => !gone && v.id === id && setE(v);
    void hear((h) => h.event === "estimate" && take(h.estimate)).then((stop) => (gone ? stop() : (leave = stop)));
    // Whoever still types does not want a new one with every letter.
    const soon = setTimeout(() => void ask<Estimate>("estimate", JSON.parse(key)).then((v) => { if (gone) return; id = v.id; setE(v); void ask<Estimate | null>("estimate_view").then((now) => now && take(now), () => {}); }, (why) => gone || setE(String(why))), 400);
    return () => {
      gone = true;
      clearTimeout(soon);
      leave();
      if (id) void ask("estimate_stop").catch(() => {});
    };
  }, [key]);
  if (!key) return null;
  if (typeof e === "string") return <p className="plan wrong">{e}</p>;
  if (e?.state === "failed") return <p className="plan wrong">{e.reason}</p>;
  const over = e?.state === "done";
  const again = e !== null && e.new_bytes !== e.bytes;
  return (
    <div className="forecast" aria-live="polite" data-over={over || undefined}>
      <div><b>{e ? size(again ? e.new_bytes : e.bytes) : "…"}</b><small>{e ? `${files(again ? e.new_files : e.files)}${again ? ` of ${size(e.bytes)}` : ""}` : "counts"}</small></div>
      <div><b>{e?.speed ? `${size(e.speed)}/s` : over ? "–" : "…"}</b><small>{over ? "measured on this drive" : e?.state === "measuring" ? "measures the drive" : "not measured yet"}</small></div>
      <div className="long-time"><b>{e?.time != null ? lasts(e.time) : over ? "–" : "…"}</b><small>{again ? "for the next one" : "for the first one. Later only what is new"}</small></div>
      {over && (
        <p>
          {!e.fits && <strong className="bad">It does not fit: {e.drive} has {size(e.free ?? 0)} free. </strong>}
          {e.same_disk && <strong className="bad">This is the same disk as the files. If it breaks, both are gone. </strong>}
          {e.fits && e.free !== null && `${e.drive} has ${size(e.free)} free. `}
          {e.online > 0 && `${files(e.online)} are only in the cloud. `}
          {e.unread > 0 && `${files(e.unread)} cannot be read. `}
        </p>
      )}
    </div>
  );
}

/** The folders of a backup. */
export function Folders({ paths, change, attempt, usual = [] }: { paths: string[]; change: (p: string[]) => void; attempt: Try; usual?: string[] }) {
  const add = (more: string[]) => change([...new Set([...paths, ...more])]);
  return (
    <>
      <ul className="sources">
        {paths.map((p) => <li key={p}><File size={16} /><span title={p}><b>{leaf(p)}</b>{p}</span><button className="icon" aria-label={`Leave out ${leaf(p)}`} onClick={() => change(paths.filter((o) => o !== p))}><X size={15} /></button></li>)}
        <li className="add"><button onClick={() => attempt(async () => add(await choose("folder")))}><FolderPlus size={16} />A folder</button>{paths.length === 0 && <span>or drop them on this window</span>}</li>
      </ul>
      {usual.some((u) => !paths.includes(u)) && <p className="recent">{usual.filter((u) => !paths.includes(u)).map((u) => <button key={u} className="quiet" title={u} onClick={() => add([u])}>+ {leaf(u)}</button>)}</p>}
    </>
  );
}

type Props = { sources: string[]; change: (sources: string[]) => void; attempt: Try; close: () => void; started: (id: number) => void; far: (id: number) => void };

export function NewBackup({ sources, change, attempt, close, started, far }: Props) {
  const [away, setAway] = useState(false);
  const [target, setTarget] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [wishes, setWishes] = useState(USUAL);
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState(false);
  const [drives, setDrives] = useState<Drive[]>([]);
  const [usual, setUsual] = useState<string[]>([]);
  const box = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    box.current?.showModal();
    void ask<Drive[]>("drives").then(setDrives, () => {});
    void system().then((s) => setUsual(s.folders), () => {});
  }, []);
  // The drives that hold nothing of what is backed up.
  const taken = sources.map((s) => drive(s).toUpperCase());
  const good = drives.filter((d) => d.free > 0 && !taken.includes(drive(d.root).toUpperCase())).toSorted((a, b) => Number(b.usb) - Number(a.usb) || b.free - a.free).slice(0, 4);
  const at = (d: Drive) => `${d.root.replace(/\\$/, "")}\\Kaeru`;
  const go = async () => {
    setBusy(true);
    await attempt(async () => started((await ask<Backup>("backup_create", { name, sources, target, wishes: tidy(wishes) })).id));
    setBusy(false);
  };
  const ready = sources.length > 0 && target !== null;
  return (
    <dialog ref={box} onClose={close} aria-labelledby="new" className="roomy">
      <header><h2 id="new">New backup</h2><button className="icon" aria-label="Close" onClick={close}><X size={18} /></button></header>
      <div className="ways two" role="radiogroup" aria-label="What kind of backup">
        <button role="radio" aria-checked={!away} onClick={() => setAway(false)}><HardDrive size={20} /><b>On a drive</b><small>Ordinary files in dated folders. Quick to bring back, also without Kaeru.</small></button>
        <button role="radio" aria-checked={away} onClick={() => setAway(true)}><LockKeyhole size={20} /><b>Offsite</b><small>Sealed with your password, on a server or in S3 storage. For fire, theft and broken disks.</small></button>
      </div>
      <h3>What</h3>
      <Folders paths={sources} change={change} attempt={attempt} usual={usual} />
      {away ? <NewFar sources={sources} attempt={attempt} close={close} started={far} /> : <>
      <h3>Where to</h3>
      <button className="target" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) setTarget(folder); })}><FolderOpen size={18} /><span>{target ?? "Choose a folder on another drive"}</span></button>
      {good.length > 0 && <p className="recent">{good.map((d) => <button key={d.id} className="quiet" aria-pressed={target === at(d)} onClick={() => setTarget(at(d))}>{driveName(d)}, {size(d.free)} free{d.usb && ", USB"}</button>)}</p>}
      <Forecast ask={ready ? { sources, target, leave_out: tidy(wishes).leave_out, online: wishes.online } : null} />
      <div className="choices">
        <label><span>Name</span><input type="text" value={name} maxLength={80} placeholder={sources.length === 1 ? leaf(sources[0]) : "Backup of this computer"} onChange={(e) => setName(e.target.value)} /></label>
        <div className="field"><span>How often</span><HowOften value={wishes.every} change={(n) => setWishes({ ...wishes, every: n })} /></div>
      </div>
      <button className="quiet" aria-expanded={more} onClick={() => setMore(!more)}>{more ? <ChevronDown size={16} /> : <ChevronRight size={16} />}More</button>
      {more && <WishList wishes={wishes} change={setWishes} />}
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={!ready || busy} onClick={go}>Start the backup</button></footer>
      </>}
    </dialog>
  );
}
