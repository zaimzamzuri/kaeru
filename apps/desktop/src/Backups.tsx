import { ArchiveRestore, ChevronRight, FolderOpen, HardDrive, LockKeyhole, Pause, Play, Plus, X } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { Try } from "./App";
import { ask, choose, openFolder, setSystem, system } from "./bridge";
import { backupSays, files, isAtWork, isOver, part, percent, size, time } from "./format";
import { FarCard, OpenFar } from "./Far";
import { Frog } from "./Frog";
import type { Backup, Far, Job } from "./types";

/** The buttons of the run that is on its way, or the one that starts one. */
export function Run({ backup, job, attempt }: { backup: Backup; job: Job | null; attempt: Try }) {
  const act = (what: string) => () => attempt(() => ask(what, { id: job!.id }));
  if (backup.sources.length === 0) return null;
  if (!job || isOver(job.state)) return <button className="main" disabled={!backup.here || backup.tidying} onClick={() => attempt(() => ask("backup_now", { id: backup.id }))}><Play size={16} />Back up now</button>;
  return (
    <>
      {job.state === "paused" ? <button className="main" onClick={act("resume")}><Play size={16} />Go on</button> : job.state !== "stopping" && <button onClick={act("pause")}><Pause size={16} />Pause</button>}
      {job.state !== "stopping" && <button onClick={act("cancel")}><X size={16} />Cancel</button>}
    </>
  );
}

function One({ backup, job, attempt, open }: { backup: Backup; job: Job | null; attempt: Try; open: () => void }) {
  const { mood, title, about } = backupSays(backup, job);
  const p = job ? part(job) : null;
  const works = job !== null && isAtWork(job.state);
  return (
    <section className="card backup" data-mood={mood}>
      <header>
        <Frog mood={mood} grey={mood === "asleep"} width={52} />
        <div>
          <h2><button className="plain" onClick={open}>{backup.name}<ChevronRight size={18} /></button></h2>
          <p><em>{title}</em>{about && ` · ${about}`}</p>
        </div>
        <div className="actions"><Run backup={backup} job={job} attempt={attempt} /></div>
      </header>
      {job && !isOver(job.state) && (
        <>
          <div className="bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={p === null ? undefined : Math.floor(p * 100)} aria-label={backup.name}><i style={{ width: `${(p ?? 0) * 100}%` }} /></div>
          <p className="now"><span>{p === null ? `${files(job.tally.all.files)} found` : `${percent(p)}, ${size(job.settled)} of ${size(job.tally.all.bytes)}`}</span><span>{works && job.speed > 0 && `${size(job.speed)}/s`}{works && job.left !== null && `, ${time(job.left)} left`}</span></p>
        </>
      )}
      <button className="plain facts" onClick={open} aria-label={`Open ${backup.name}`}>
        <span><b>{backup.sources.map((s) => s.name).join(", ") || "–"}</b><small>What</small></span>
        <span title={backup.folder}><b><HardDrive size={14} /> {backup.folder}</b><small>{backup.same_disk ? <span className="bad">The same disk as the files. If it breaks, both are gone</span> : "Where"}</small></span>
        <span><b>{backup.dates.length.toLocaleString()}</b><small>{backup.dates.length === 1 ? "date" : "dates"}</small></span>
        <span><b>{backup.free !== null ? size(backup.free) : "–"}</b><small>free</small></span>
      </button>
    </section>
  );
}

/** Backups come by themselves only while Kaeru runs, so it says so where it matters. */
export function Awake({ attempt, what = "Backups come by themselves" }: { attempt: Try; what?: string }) {
  const [starts, setStarts] = useState(true);
  useEffect(() => void system().then((s) => setStarts(s.autostart), () => {}), []);
  if (starts) return null;
  return <div className="notice line-up"><span>{what} only while Kaeru runs.</span><button onClick={() => attempt(async () => setStarts((await setSystem("autostart", true)).autostart))}>Start Kaeru with Windows</button></div>;
}

export function Backups({ backups, fars, jobs, attempt, open, openFar, fresh }: { backups: Backup[]; fars: Far[]; jobs: Map<number, Job>; attempt: Try; open: (id: number) => void; openFar: (id: number) => void; fresh: () => void }) {
  const [asks, setAsks] = useState(false);
  const find = useCallback(() => attempt(async () => { const [folder] = await choose("folder"); if (folder) open((await ask<Backup>("backup_open", { folder })).id); }), [attempt, open]);
  return (
    <div className="page">
      <header className="top">
        <h1>Backups</h1>
        <button onClick={find}><ArchiveRestore size={17} />Open one from a drive</button>
        <button onClick={() => setAsks(true)}><LockKeyhole size={17} />Open an offsite one</button>
        <button className="main" onClick={fresh}><Plus size={17} />New backup</button>
      </header>
      {backups.length + fars.length === 0 && (
        <button className="empty drop" onClick={fresh}>
          <Frog mood="happy" width={132} />
          <h2>Drop folders here to keep them safe</h2>
          <p>On another drive as ordinary files that open without Kaeru, or offsite, sealed with your password. Best is both.</p>
        </button>
      )}
      {[...backups, ...fars].some((b) => b.next !== null) && <Awake attempt={attempt} />}
      {backups.length > 0 && fars.length > 0 && <h3>On a drive</h3>}
      {backups.map((b) => <One key={b.id} backup={b} job={(b.job && jobs.get(b.job.id)) ?? b.job} attempt={attempt} open={() => open(b.id)} />)}
      {fars.length > 0 && backups.length > 0 && <h3>Offsite</h3>}
      {fars.map((f) => <FarCard key={f.id} far={f} attempt={attempt} open={() => openFar(f.id)} />)}
      {asks && <OpenFar attempt={attempt} close={() => setAsks(false)} opened={(id) => { setAsks(false); openFar(id); }} />}
    </div>
  );
}

export const showFolder = (attempt: Try, path: string) => <button onClick={() => attempt(() => openFolder(path))}><FolderOpen size={17} />Open the folder</button>;
