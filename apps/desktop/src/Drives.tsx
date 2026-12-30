import { Check as Tick, HardDrive, Usb } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { Try } from "./App";
import { ask } from "./bridge";
import { diskKind, diskSays, driveName, ejectSays, ruleSays, size } from "./format";
import { Box } from "./SyncForms";
import type { Disk, Drive, Ejected, Rule } from "./types";

type Said = { device: string; mood: "wait" | "good" | "bad"; text: string; busy?: boolean; held?: boolean };
const NONE: Rule = { limit: 0, alone: false, verify: false };

/** How much of its life a disk has left, if it says so. */
function Ring({ disk }: { disk: Disk }) {
  const left = disk.used === null ? null : Math.max(0, 100 - disk.used);
  return (
    <span className="life" data-health={disk.health} role="img" aria-label={left === null ? diskSays(disk).title : `${left}% of its life is left`} title={left === null ? undefined : `${left}% of what its maker promises is left`}>
      <svg viewBox="0 0 48 48" aria-hidden="true">
        <circle cx="24" cy="24" r="20" className="way" />
        {disk.health !== "unknown" && <circle cx="24" cy="24" r="20" pathLength="100" strokeDasharray={`${left ?? 100} 100`} transform="rotate(-90 24 24)" />}
      </svg>
      {disk.health === "unknown" ? <b>?</b> : left !== null ? <b>{left}<small>%</small></b> : disk.health === "healthy" ? <Tick size={20} strokeWidth={3} /> : <b>!</b>}
    </span>
  );
}

function Rules({ drive, rule, attempt, close }: { drive: Drive; rule: Rule; attempt: Try; close: () => void }) {
  const [now, setNow] = useState(rule);
  const save = () => attempt(async () => { await ask("set", { drives: { [drive.id]: now } }); close(); });
  return (
    <Box title={`Rules for ${driveName(drive)}`} close={close}>
      <p>They hold for every copy, backup and restore that reads from this drive or writes to it.</p>
      <div className="choices">
        <label><span>At most, in MB a second<small>0 is as fast as it goes.</small></span><input data-first type="number" min={0} max={100000} value={now.limit} onFocus={(e) => e.target.select()} onChange={(e) => setNow({ ...now, limit: Math.min(100000, Math.max(0, Math.floor(e.target.valueAsNumber || 0))) })} /></label>
        <label><span>One thing at a time<small>{drive.spins === false ? "Usually Kaeru does up to two on an SSD." : "Kaeru does that anyway on this drive."}</small></span><input type="checkbox" role="switch" checked={now.alone || drive.spins !== false} disabled={drive.spins !== false} onChange={(e) => setNow({ ...now, alone: e.target.checked })} /></label>
        <label><span>Read again what was written to it<small>Finds a drive or a cable that is failing. Takes longer.</small></span><input type="checkbox" role="switch" checked={now.verify} onChange={(e) => setNow({ ...now, verify: e.target.checked })} /></label>
      </div>
      <footer><button onClick={close}>Cancel</button><button className="main" onClick={save}>Save</button></footer>
    </Box>
  );
}

export function Drives({ rules, attempt, look }: { rules: Record<string, Rule>; attempt: Try; look: (paths: string[]) => void }) {
  const [drives, setDrives] = useState<Drive[] | null>(null);
  const [disks, setDisks] = useState<Disk[]>([]);
  const [said, setSaid] = useState<Said | null>(null);
  const [asks, setAsks] = useState<Drive | null>(null);
  const load = useCallback(() => {
    void ask<Drive[]>("drives").then(setDrives, () => {});
    void ask<Disk[]>("disks").then(setDisks, () => {});
  }, []);
  useEffect(() => {
    load();
    // Somebody comes back after a drive was plugged in or pulled out.
    window.addEventListener("focus", load);
    return () => window.removeEventListener("focus", load);
  }, [load]);
  const eject = (device: string, all: Drive[], pause: boolean) => attempt(async () => {
    const what = all.map(driveName).join(" and ");
    setSaid({ device, mood: "wait", text: `Windows is asked to let ${what} go.` });
    try {
      const answer = await ask<Ejected>("eject", { device, pause });
      setSaid({ device, mood: answer.state === "gone" ? "good" : "bad", text: ejectSays(answer, what), busy: answer.state === "busy", held: answer.state === "kept" });
    } catch (e) {
      setSaid(null);
      throw e;
    } finally {
      load();
    }
  });
  if (!drives) return null;
  const One = ({ drive: d }: { drive: Drive }) => (
    <div className="drive">
      <header><b>{driveName(d)}</b><span>{size(d.free)} free of {size(d.size)}</span><button className="quiet" onClick={() => setAsks(d)}>Rules</button></header>
      <div className="bar" role="meter" aria-label={`Room on ${driveName(d)}`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round((1 - d.free / d.size) * 100)}><i style={{ width: `${(1 - d.free / d.size) * 100}%` }} /></div>
      <small>{[d.format, ruleSays(rules[d.id]), d.jobs.length > 0 && "Kaeru is copying here"].filter(Boolean).join(", ")}</small>
    </div>
  );
  /** The disk below, and how it is. A disk that nobody knows only shows its name. */
  const About = ({ disk, name }: { disk?: Disk; name: string }) => {
    if (!disk) return <h3>{name}</h3>;
    const { title, facts, why } = diskSays(disk);
    return (
      <div className="about-disk" data-health={disk.health}>
        <h3>{disk.name || name}<small>{diskKind(disk)}</small></h3>
        <p><em>{title}</em>{facts.length > 0 && ` · ${facts.join(" · ")}`}</p>
        {why.map((w) => <p key={w} className="notice warn">{w}</p>)}
      </div>
    );
  };
  // What hangs on one cable goes together, and so do the drives of one disk.
  const devices = [...new Set(drives.flatMap((d) => (d.device ? [d.device.id] : [])))];
  const gone = said && !devices.includes(said.device);
  const fixed = drives.filter((d) => !d.device);
  const inside = [...new Set(fixed.map((d) => d.disks[0] ?? -1))].toSorted((a, b) => a - b);
  const diskOf = (all: Drive[]) => disks.find((d) => d.number === all[0].disks[0]);
  return (
    <>
      {gone && <section className="card device" data-mood={said.mood}><p role="status">{said.text}</p></section>}
      {devices.map((id) => {
        const all = drives.filter((d) => d.device?.id === id);
        const mine = said?.device === id ? said : null;
        const disk = diskOf(all);
        return (
          <section key={id} className="card device" data-mood={mine?.mood}>
            {disk ? <Ring disk={disk} /> : <Usb size={26} />}
            <div className="on">
              <About disk={disk} name={all[0].device!.name} />
              {all.map((d) => <One key={d.id} drive={d} />)}
              {mine && <p role="status">{mine.text}</p>}
              <div className="actions">
                {mine?.held && <button onClick={() => look(all.map((d) => d.root))}>Who uses it?</button>}
                {mine?.busy
                  ? <button className="main" onClick={() => eject(id, all, true)}>Pause and remove</button>
                  : <button className="main" disabled={mine?.mood === "wait"} onClick={() => eject(id, all, false)}>Remove safely</button>}
              </div>
            </div>
          </section>
        );
      })}
      {devices.length === 0 && !gone && <p className="none">No drive that can be removed is connected.</p>}
      {fixed.length > 0 && <h3>In this computer</h3>}
      {inside.map((n) => {
        const all = fixed.filter((d) => (d.disks[0] ?? -1) === n);
        const disk = n < 0 ? undefined : diskOf(all);
        return <section key={n} className="card device">{disk ? <Ring disk={disk} /> : <HardDrive size={24} />}<div className="on"><About disk={disk} name="Other drives" />{all.map((d) => <One key={d.id} drive={d} />)}</div></section>;
      })}
      {asks && <Rules drive={asks} rule={rules[asks.id] ?? NONE} attempt={attempt} close={() => setAsks(null)} />}
    </>
  );
}
