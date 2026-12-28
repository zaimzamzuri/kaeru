import { HardDrive, Usb } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { Try } from "./App";
import { ask } from "./bridge";
import { driveKind, driveName, ejectSays, size } from "./format";
import type { Drive, Ejected } from "./types";

type Said = { device: string; mood: "wait" | "good" | "bad"; text: string; busy?: boolean; held?: boolean };

export function Drives({ attempt, look }: { attempt: Try; look: (paths: string[]) => void }) {
  const [drives, setDrives] = useState<Drive[] | null>(null);
  const [said, setSaid] = useState<Said | null>(null);
  const load = useCallback(() => void ask<Drive[]>("drives").then(setDrives, () => {}), []);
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
  // What hangs on one cable goes together.
  const devices = [...new Set(drives.flatMap((d) => (d.device ? [d.device.id] : [])))];
  const One = ({ drive }: { drive: Drive }) => (
    <div className="drive">
      <b>{driveName(drive)}</b>
      <small>{driveKind(drive)}{drive.jobs.length > 0 && ", Kaeru is copying here"}</small>
      <div className="bar" role="meter" aria-label={`Room on ${driveName(drive)}`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round((1 - drive.free / drive.size) * 100)}><i style={{ width: `${(1 - drive.free / drive.size) * 100}%` }} /></div>
      <small>{size(drive.free)} free of {size(drive.size)}</small>
    </div>
  );
  const gone = said && !devices.includes(said.device);
  const fixed = drives.filter((d) => !d.device);
  return (
    <>
      {gone && <section className="card device" data-mood={said.mood}><p role="status">{said.text}</p></section>}
      {devices.map((id) => {
        const all = drives.filter((d) => d.device?.id === id);
        const mine = said?.device === id ? said : null;
        return (
          <section key={id} className="card device" data-mood={mine?.mood}>
            <Usb size={26} />
            <div className="on">
              {all.map((d) => <One key={d.id} drive={d} />)}
              {mine && <p role="status">{mine.text}</p>}
            </div>
            <div className="actions">
              {mine?.held && <button onClick={() => look(all.map((d) => d.root))}>Who uses it?</button>}
              {mine?.busy
                ? <button className="main" onClick={() => eject(id, all, true)}>Pause and remove</button>
                : <button className="main" disabled={mine?.mood === "wait"} onClick={() => eject(id, all, false)}>Remove safely</button>}
            </div>
          </section>
        );
      })}
      {devices.length === 0 && !gone && <p className="none">No drive that can be removed is connected.</p>}
      {fixed.length > 0 && <h3>In this computer</h3>}
      <div className="fixed">{fixed.map((d) => <section key={d.id} className="card device"><HardDrive size={24} /><div className="on"><One drive={d} /></div></section>)}</div>
    </>
  );
}
