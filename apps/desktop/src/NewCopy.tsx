import { File, FolderOpen, FolderPlus, Plus, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { ask, choose } from "./bridge";
import { leaf, size } from "./format";
import type { Job, Options, Plan, Saved, Work } from "./types";

/** `saved`: a copy with a name that is being changed. */
export type Wish = { sources: string[]; target: string | null; work: Work; saved?: Saved };

export const TAKEN = [
  ["ask", "Ask me"], ["skip", "Keep what is there"], ["newer", "Keep the newer one"], ["replace", "Replace it"], ["both", "Keep both"],
] as const;

type Props = { wish: Wish; jobs: Job[]; usual: Options; change: (w: Wish) => void; attempt: Try; close: () => void; started: () => void };

export function NewCopy({ wish, jobs, usual, change, attempt, close, started }: Props) {
  const { saved } = wish;
  const [options, setOptions] = useState(saved?.options ?? usual);
  const [name, setName] = useState(saved?.name ?? "");
  const [sure, setSure] = useState(false);
  const [plan, setPlan] = useState<Plan | string | null>(null);
  const [busy, setBusy] = useState(false);
  const box = useRef<HTMLDialogElement>(null);
  const { sources, target, work } = wish;
  useEffect(() => void box.current?.showModal(), []);
  useEffect(() => {
    if (!target || sources.length === 0) return setPlan(null);
    let gone = false;
    ask<Plan>("plan", { sources, target }).then((p) => gone || setPlan(p), (e) => gone || setPlan(String(e)));
    return () => void (gone = true);
  }, [sources, target]);
  const add = (what: "files" | "folder") => attempt(async () => change({ ...wish, sources: [...new Set([...sources, ...(await choose(what))])] }));
  const to = (path: string) => change({ ...wish, target: path });
  const recent = [...new Set(jobs.toReversed().map((j) => j.target))].filter((t) => t !== target).slice(0, 4);
  const keep = () => ask("saved_set", { id: saved?.id ?? null, name, work, sources, target, options });
  const go = async () => {
    setBusy(true);
    if (await attempt(async () => { if (name.trim()) await keep(); await ask("create", { work, sources, target, options }); })) started();
    setBusy(false);
  };
  const possible = typeof plan === "object" && plan !== null;
  return (
    <dialog ref={box} onClose={close} aria-labelledby="new">
      <header>
        <h2 id="new">{saved ? saved.name : work === "move" ? "Move files" : "Copy files"}</h2>
        <button className="icon" aria-label="Close" onClick={close}><X size={18} /></button>
      </header>
      <div className="choice" role="radiogroup" aria-label="What to do">
        {(["copy", "move"] as const).map((w) => (
          <button key={w} role="radio" aria-checked={work === w} onClick={() => change({ ...wish, work: w })}>{w === "copy" ? "Copy" : "Move"}</button>
        ))}
      </div>
      <h3>What</h3>
      <ul className="sources">
        {sources.map((s) => (
          <li key={s}><File size={16} /><span title={s}><b>{leaf(s)}</b>{s}</span>
            <button className="icon" aria-label={`Leave out ${leaf(s)}`} onClick={() => change({ ...wish, sources: sources.filter((x) => x !== s) })}><X size={15} /></button></li>
        ))}
        <li className="add">
          <button onClick={() => add("files")}><Plus size={16} />Files</button>
          <button onClick={() => add("folder")}><FolderPlus size={16} />A folder</button>
          {sources.length === 0 && <span>or drop them on this window</span>}
        </li>
      </ul>
      <h3>Where to</h3>
      <button className="target" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) to(folder); })}>
        <FolderOpen size={18} /><span>{target ?? "Choose a folder"}</span>
      </button>
      {recent.length > 0 && <p className="recent">{recent.map((t) => <button key={t} className="quiet" title={t} onClick={() => to(t)}>{leaf(t)}</button>)}</p>}
      <p className={typeof plan === "string" ? "plan wrong" : "plan"} aria-live="polite">
        {typeof plan === "string" ? plan : possible ? (
          <>{plan.target_drive}{plan.free !== null && `, ${size(plan.free)} free`}{work === "move" && plan.same_drive ? ". On the same drive, so it is done at once." : plan.one_hard_disk ? ". From and to one hard disk: Kaeru reads and writes in turns, so its head does not jump." : ""}</>
        ) : " "}
      </p>
      <Choices options={options} change={setOptions} move={work === "move"}>
        <label>
          <span>Save it under a name<small>Then one click starts it again, whatever letter its drives have.</small></span>
          <input type="text" className="named" value={name} maxLength={80} placeholder="Not saved" onChange={(e) => setName(e.target.value)} />
        </label>
      </Choices>
      <footer>
        {saved && <button className={sure ? "danger first" : "first"} onClick={() => (sure ? attempt(async () => { await ask("saved_remove", { id: saved.id }); close(); }) : setSure(true))}>{sure ? "Forget it. Files stay" : "Forget it"}</button>}
        <button onClick={close}>Cancel</button>
        {(saved || name.trim()) && <button className={saved ? "main" : ""} disabled={!possible || busy || !name.trim()} onClick={() => attempt(async () => { await keep(); close(); })}>{saved ? "Save" : "Only save"}</button>}
        {!saved && <button className="main" disabled={!possible || busy} onClick={go}>{work === "move" ? "Move" : "Copy"}</button>}
      </footer>
    </dialog>
  );
}

export function Choices({ options, change, move = false, children }: { options: Options; change: (o: Options) => void; move?: boolean; children?: React.ReactNode }) {
  return (
    <div className="choices">
      <label>
        <span>When a name is there already</span>
        <select value={options.if_exists} onChange={(e) => change({ ...options, if_exists: e.target.value as Options["if_exists"] })}>
          {TAKEN.map(([v, t]) => <option key={v} value={v}>{t}</option>)}
        </select>
      </label>
      <label>
        <span>Read every copy again and compare it<small>{move ? "Moving to another drive always does this." : "Takes longer. Finds a drive or a cable that is failing."}</small></span>
        <input type="checkbox" role="switch" checked={options.verify} onChange={(e) => change({ ...options, verify: e.target.checked })} />
      </label>
      <label>
        <span>At most, in MB a second<small>0 is as fast as it goes.</small></span>
        <input type="number" min={0} max={100000} value={options.limit} onFocus={(e) => e.target.select()} onChange={(e) => change({ ...options, limit: Math.max(0, Math.floor(e.target.valueAsNumber || 0)) })} />
      </label>
      {children}
    </div>
  );
}
