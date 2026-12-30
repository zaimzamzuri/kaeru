import { ArrowLeft, ChevronRight, File, Folder, FolderOpen, Pin, PinOff, RotateCcw, Search, Settings2, ShieldCheck, Trash2, TriangleAlert, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { Awake, Run, showFolder } from "./Backups";
import { ask, choose } from "./bridge";
import { One as CheckCard } from "./Check";
import { Dates } from "./Dates";
import { backupSays, files, isOver, leaf, long, size, when } from "./format";
import { Frog } from "./Frog";
import { Folders, Forecast, HowOften, tidy, WishList } from "./NewBackup";
import { TAKEN } from "./NewCopy";
import { Big } from "./Transfers";
import type { Backup, BackupDate, Check, IfExists, Job, Seen } from "./types";

type Asked = { backup: Backup; attempt: Try; close: () => void };

function Restore({ backup, date, paths, attempt, close, started }: Asked & { date: BackupDate; paths: string[]; started: (jobs: Job[]) => void }) {
  const box = useRef<HTMLDialogElement>(null);
  const [back, setBack] = useState(false);
  const [target, setTarget] = useState<string | null>(null);
  const [how, setHow] = useState<IfExists>("ask");
  const [busy, setBusy] = useState(false);
  useEffect(() => void box.current?.showModal(), []);
  const go = async () => {
    setBusy(true);
    await attempt(async () => started(await ask<Job[]>("backup_restore", { id: backup.id, date: date.date, paths, target: back ? null : target, if_exists: how })));
    setBusy(false);
  };
  return (
    <dialog ref={box} onClose={close} aria-labelledby="back">
      <header><h2 id="back">Restore {paths.length === 0 ? "everything" : paths.length === 1 ? leaf(paths[0]) : `${paths.length} things`}</h2><button className="icon" aria-label="Close" onClick={close}><X size={18} /></button></header>
      <p className="plan">As it was on {long(date.at)}</p>
      <div className="choice" role="radiogroup" aria-label="Where to">
        <button role="radio" aria-checked={!back} onClick={() => setBack(false)}>Into a folder</button>
        <button role="radio" aria-checked={back} onClick={() => setBack(true)}>Where it was</button>
      </div>
      {!back && <button className="target spaced" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) setTarget(folder); })}><FolderOpen size={18} /><span>{target ?? "Choose a folder"}</span></button>}
      <div className="choices">
        <label><span>When a name is there already<small>{back && how === "ask" ? "You see both of them before anything is replaced." : ""}</small></span>
          <select value={how} onChange={(e) => setHow(e.target.value as IfExists)}>{TAKEN.map(([v, t]) => <option key={v} value={v}>{t}</option>)}</select>
        </label>
      </div>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={busy || (!back && !target)} onClick={go}><RotateCcw size={16} />Restore</button></footer>
    </dialog>
  );
}

function Change({ backup, attempt, close, gone }: Asked & { gone: () => void }) {
  const box = useRef<HTMLDialogElement>(null);
  const [name, setName] = useState(backup.name);
  const [sources, setSources] = useState(backup.sources.map((s) => s.path));
  const [wishes, setWishes] = useState(backup.wishes);
  const [sure, setSure] = useState(false);
  useEffect(() => void box.current?.showModal(), []);
  const same = sources.join("\n") === backup.sources.map((s) => s.path).join("\n");
  const save = () => attempt(async () => { await ask("backup_set", { id: backup.id, name, wishes: tidy(wishes), ...(same ? {} : { sources }) }); close(); });
  return (
    <dialog ref={box} onClose={close} aria-labelledby="change" className="roomy">
      <header><h2 id="change">{backup.name}</h2><button className="icon" aria-label="Close" onClick={close}><X size={18} /></button></header>
      <div className="choices">
        <label><span>Name</span><input type="text" value={name} maxLength={80} onChange={(e) => setName(e.target.value)} /></label>
        <div className="field"><span>How often</span><HowOften value={wishes.every} change={(n) => setWishes({ ...wishes, every: n })} /></div>
      </div>
      <h3>What</h3>
      <Folders paths={sources} change={setSources} attempt={attempt} />
      <WishList wishes={wishes} change={setWishes} />
      <footer>
        <button className={sure ? "danger first" : "first"} title="The files of the backup stay where they are" onClick={() => (sure ? attempt(async () => { await ask("backup_forget", { id: backup.id }); gone(); }) : setSure(true))}>{sure ? "Forget it, its files stay" : "Forget this backup"}</button>
        <button onClick={close}>Cancel</button><button className="main" disabled={sources.length === 0 && backup.sources.length > 0} onClick={save}>Save</button>
      </footer>
    </dialog>
  );
}

/** The files of one date, a folder at a time. */
export function Browser({ what, id, date, here, restore }: { what: "backup_browse" | "offsite_browse"; id: number; date: string; here?: boolean; restore: (paths: string[]) => void }) {
  const [path, setPath] = useState("");
  const [search, setSearch] = useState("");
  const [seen, setSeen] = useState<{ all: number; entries: Seen[] } | string | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const get = (from: number) => ask<{ all: number; entries: Seen[] }>(what, { id, date, path, search, from });
  useEffect(() => {
    let gone = false;
    const soon = setTimeout(() => get(0).then((s) => gone || setSeen(s), (e) => gone || setSeen(String(e))), search ? 200 : 0);
    return () => {
      gone = true;
      clearTimeout(soon);
    };
  }, [what, id, date, path, search, here]);
  useEffect(() => setPicked(new Set()), [date]);
  const into = (to: string) => (setPath(to), setSearch(""));
  const turn = (p: string) => setPicked((all) => { const next = new Set(all); if (!next.delete(p)) next.add(p); return next; });
  const steps = path ? path.split("\\") : [];
  return (
    <section className="card browser">
      <header>
        <nav aria-label="Folder">
          <button className="quiet" onClick={() => into("")}>All</button>
          {steps.map((s, n) => <span key={n}><ChevronRight size={14} /><button className="quiet" onClick={() => into(steps.slice(0, n + 1).join("\\"))}>{s}</button></span>)}
        </nav>
        <label className="search"><Search size={16} /><input type="text" value={search} placeholder="Find a file" aria-label="Find a file in this date" onChange={(e) => setSearch(e.target.value)} /></label>
        <button className="main" onClick={() => restore([...picked])}><RotateCcw size={16} />Restore {picked.size > 0 ? picked.size.toLocaleString() : "everything"}</button>
      </header>
      {typeof seen === "string" ? <p className="none">{seen}</p> : !seen ? <p className="none">Opens the list</p> : (
        <ul>
          {seen.entries.length === 0 && <li className="none">{search ? "No file has this name" : "Empty"}</li>}
          {seen.entries.map((s) => (
            <li key={s.path} data-missing={s.missing || undefined}>
              <input type="checkbox" checked={picked.has(s.path)} disabled={s.missing} aria-label={`Choose ${s.name}`} onChange={() => turn(s.path)} />
              {s.folder ? <Folder size={18} /> : <File size={18} />}
              {s.folder ? <button className="plain" onClick={() => into(s.path)}>{s.name}</button> : <span className="name">{s.name}</span>}
              <small>{s.missing ? `Not in it. ${s.text ?? ""}` : s.old ? `From ${s.old}. ${s.text ?? ""}` : search && s.path !== s.name ? s.path.slice(0, -s.name.length - 1) : s.folder ? files(s.files) : s.link ? `A link to ${s.link}` : when(s.modified)}</small>
              <b>{size(s.size)}</b>
            </li>
          ))}
        </ul>
      )}
      {typeof seen === "object" && seen && seen.entries.length < seen.all && <button className="quiet" onClick={() => get(seen.entries.length).then((s) => setSeen({ all: s.all, entries: [...seen.entries, ...s.entries] }), () => {})}>Show more of {seen.all.toLocaleString()}</button>}
    </section>
  );
}

type Props = { backup: Backup; job: Job | null; checks: Check[]; attempt: Try; back: () => void; details: (id: number) => void };

export function BackupPage({ backup, job, checks, attempt, back, details }: Props) {
  const [at, setAt] = useState<string | null>(null);
  const [asks, setAsks] = useState<"change" | string[] | null>(null);
  const [sure, setSure] = useState<string | null>(null);
  const [plan, setPlan] = useState(false);
  const date = backup.dates.find((d) => d.date === at) ?? backup.dates[0];
  const { id } = backup;
  // Another computer can have used the drive.
  useEffect(() => void ask("backup_look", { id }).catch(() => {}), [id, backup.here]);
  const { mood, title, about } = backupSays(backup, job);
  const works = job !== null && !isOver(job.state);
  const mine = checks.filter((c) => c.what === "backup" && c.folder?.toLowerCase() === backup.folder.toLowerCase()).toSorted((a, b) => b.id - a.id);
  return (
    <div className="page">
      <header className="top">
        <button className="icon" aria-label="Back to all backups" onClick={back}><ArrowLeft size={19} /></button>
        <h1>{backup.name}</h1>
        {backup.here && showFolder(attempt, backup.folder)}
        <button onClick={() => setAsks("change")}><Settings2 size={17} />Change</button>
        {!works && <Run backup={backup} job={job} attempt={attempt} />}
      </header>
      {backup.next !== null && <Awake attempt={attempt} />}
      {works && !job.state.startsWith("waiting_dev") ? <Big job={{ ...job, target: backup.folder }} attempt={attempt} /> : (
        <section className="card backup state" data-mood={mood}>
          <header>
            <Frog mood={mood} grey={mood === "asleep"} width={52} />
            <div><h2>{title}</h2><p>{about}</p></div>
            <div className="actions">
              {job && (job.state === "problems" || job.state === "failed") && <button onClick={() => details(job.id)}><TriangleAlert size={16} />See which</button>}
              {!works && backup.here && backup.sources.length > 0 && !plan && <button onClick={() => setPlan(true)}>How long will the next one take?</button>}
            </div>
          </header>
          {plan && <Forecast ask={{ id }} />}
        </section>
      )}
      {date && (
        <>
          <h3>Dates<span>{backup.dates.length.toLocaleString()}</span></h3>
          <Dates dates={backup.dates} chosen={date.date} choose={(d) => { setAt(d); setSure(null); }} />
          <div className="that">
            <div><b>{long(date.at)}</b><small>{files(date.files)}, {size(date.bytes)}{date.gone > 0 && `, ${files(date.gone)} deleted since the one before`}{date.missed > 0 && <span className="bad">, {files(date.missed)} not in it</span>}</small></div>
            <div className="actions">
              <button aria-pressed={date.pinned} title="A pinned date stays until you remove it" onClick={() => attempt(() => ask("backup_pin", { id, date: date.date, on: !date.pinned }))}>{date.pinned ? <PinOff size={16} /> : <Pin size={16} />}{date.pinned ? "Unpin" : "Pin"}</button>
              <button title="Reads every file of this date and compares it with its checksum" onClick={() => attempt(() => ask("backup_check", { id, date: date.date }))}><ShieldCheck size={16} />Check</button>
              <button className={sure === date.date ? "danger" : ""} disabled={works || backup.tidying} onClick={() => (sure === date.date ? (setSure(null), attempt(() => ask("backup_remove", { id, dates: [date.date] }))) : setSure(date.date))}><Trash2 size={16} />{sure === date.date ? "Really remove it?" : "Remove"}</button>
            </div>
          </div>
          {mine.map((c) => <CheckCard key={c.id} check={c} attempt={attempt} />)}
          <Browser what="backup_browse" id={id} date={date.date} here={backup.here} restore={setAsks} />
        </>
      )}
      {asks === "change" && <Change backup={backup} attempt={attempt} close={() => setAsks(null)} gone={back} />}
      {Array.isArray(asks) && date && <Restore backup={backup} date={date} paths={asks} attempt={attempt} close={() => setAsks(null)} started={(jobs) => { setAsks(null); if (jobs[0]) details(jobs[0].id); }} />}
    </div>
  );
}
