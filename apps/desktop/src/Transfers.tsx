import { ArrowRight, ChevronRight, ClipboardPaste, Eraser, Pause, Play, Plus, RotateCcw, X } from "lucide-react";
import { useEffect, useState } from "react";
import type { Try } from "./App";
import { ask, clipboard, hear } from "./bridge";
import { files, isAtWork, isOver, leaf, names, needsYou, part, percent, size, stateText, time, when } from "./format";
import { Frog } from "./Frog";
import type { Wish } from "./NewCopy";
import { Line, Pond } from "./Pond";
import type { Job, Saved } from "./types";

/** The buttons that make sense for a job as it is now. */
export function Actions({ job, attempt, all = false }: { job: Job; attempt: Try; all?: boolean }) {
  const [sure, setSure] = useState(false);
  useEffect(() => {
    if (!sure) return;
    const soon = setTimeout(() => setSure(false), 4_000);
    return () => clearTimeout(soon);
  }, [sure]);
  const act = (what: string, args = {}) => (e: React.MouseEvent) => {
    e.stopPropagation();
    void attempt(() => ask(what, { id: job.id, ...args }));
  };
  const canPause = job.state === "queued" || job.state === "scanning" || job.state === "running" || job.state.startsWith("waiting_");
  return (
    <div className="actions">
      {canPause && <button onClick={act("pause")}><Pause size={16} />Pause</button>}
      {job.state === "paused" && <button className="main" onClick={act("resume")}><Play size={16} />Go on</button>}
      {(job.state === "problems" || job.state === "failed") && <button className="main" onClick={act("retry")}><RotateCcw size={16} />Try again</button>}
      {all && isOver(job.state) && <button onClick={act("again")}><RotateCcw size={16} />{{ copy: "Copy", move: "Move", backup: "Back up", restore: "Restore" }[job.work]} once more</button>}
      {!isOver(job.state) && job.state !== "stopping" && (
        <button
          className={sure ? "danger" : ""}
          onClick={(e) => { if (sure) act("cancel")(e); else { e.stopPropagation(); setSure(true); } }}
        >
          <X size={16} />{sure ? "Really cancel?" : "Cancel"}
        </button>
      )}
      {isOver(job.state) && job.work !== "backup" && <button aria-label={`Remove ${names(job.names)} from the list`} title="Remove from the list" className="icon" onClick={act("forget")}><X size={16} /></button>}
    </div>
  );
}

/** A job at work, large. */
export function Big({ job, by, attempt, open }: { job: Job; by?: string; attempt: Try; open?: () => void }) {
  const p = part(job);
  const { all } = job.tally;
  return (
    <section className="card big">
      <header>
        <div>
          <h2>{open ? <button className="plain" onClick={open}>{names(job.names)}<ChevronRight size={18} /></button> : stateText(job)}</h2>
          <p title={job.target}>{open && `${stateText(job)} · `}to {job.target}{by && ` · ${by} asked for it`}</p>
        </div>
        <Actions job={job} attempt={attempt} all={!open} />
      </header>
      <Pond job={job} />
      <div className="numbers">
        <strong>{p === null ? "…" : percent(p)}</strong>
        <dl>
          <div><dt>Arrived</dt><dd>{job.scanned ? `${size(job.settled)} of ${size(all.bytes)}` : `${files(all.files)} found`}</dd></div>
          {isAtWork(job.state) && <div><dt>Speed</dt><dd>{job.speed > 0 ? `${size(job.speed)}/s` : "–"}</dd></div>}
          {isAtWork(job.state) && <div><dt>Time left</dt><dd>{job.left !== null ? time(job.left) : "–"}</dd></div>}
          {!isAtWork(job.state) && job.active >= 1000 && job.tally.done.bytes >= 2 ** 20 && <div><dt>Average</dt><dd>{size(job.average)}/s</dd></div>}
          {isAtWork(job.state) && job.pace > 0 && <div><dt>At most</dt><dd>{job.pace.toLocaleString()} MB/s</dd></div>}
          {job.kept > 0 && <div><dt>Kept after a stop</dt><dd>{size(job.kept)}</dd></div>}
        </dl>
        <Line line={job.line} />
      </div>
      <div className="bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={p === null ? undefined : Math.floor(p * 100)} aria-label={names(job.names)}>
        <i style={{ width: `${(p ?? 0) * 100}%` }} />
      </div>
      <p className="now">{job.now ? <><span>{job.now.name}</span>{all.files > 1 && <span>{(all.files - job.tally.left.files).toLocaleString()} of {files(all.files)}</span>}</> : <span>{job.reason || " "}</span>}</p>
    </section>
  );
}

function Row({ job, attempt, open }: { job: Job; attempt: Try; open: () => void }) {
  const { done, failed, question, busy, same } = job.tally;
  const p = part(job);
  const said =
    job.state === "completed" ? [done.files > 0 && `${files(done.files)}, ${size(done.bytes)}`, same.files > 0 && `${files(same.files)} there already`, job.active >= 1000 && done.files > 0 && `in ${time(job.active)}`].filter(Boolean).join(", ")
    : job.state === "problems" ? `${files(failed.files + busy.files)} could not be ${job.work === "restore" ? "restored" : "copied"}`
    : job.state === "waiting_answer" ? `${files(question.files)} with names that are there already`
    : job.reason || (p !== null && !isOver(job.state) ? `${percent(p)} of ${size(job.tally.all.bytes)}` : "");
  const mood = job.state === "completed" ? "happy" : needsYou(job) ? "asks" : "asleep";
  return (
    <li className={needsYou(job) ? "row needs" : "row"}>
      <Frog mood={mood} grey={mood === "asleep"} width={36} />
      <button className="plain" onClick={open}>
        <b>{names(job.names)}<span> to {leaf(job.target)}</span></b>
        <small><em className={job.state}>{stateText(job)}</em>{said && ` · ${said}`}{job.finished && ` · ${when(job.finished)}`}</small>
      </button>
      {job.state === "waiting_answer" ? <div className="actions"><button className="main" onClick={open}>Answer</button></div> : <Actions job={job} attempt={attempt} />}
    </li>
  );
}

/** Copies that have a name. One click starts them. */
function SavedOnes({ attempt, change }: { attempt: Try; change: (w: Wish) => void }) {
  const [all, setAll] = useState<Saved[]>([]);
  useEffect(() => {
    let leave = () => {};
    let gone = false;
    const load = () => void ask<Saved[]>("saved").then((s) => gone || setAll(s), () => {});
    load();
    void hear((e) => (e.event === "saved" || (e.event === "link" && e.up)) && load()).then((stop) => (gone ? stop() : void (leave = stop)));
    // Somebody comes back after a drive was plugged in.
    window.addEventListener("focus", load);
    return () => { gone = true; leave(); window.removeEventListener("focus", load); };
  }, []);
  if (all.length === 0) return null;
  return (
    <section>
      <h3>Saved<span>{all.length}</span></h3>
      <ul className="saved">
        {all.map((s) => (
          <li key={s.id} className="card">
            <button className="plain" title="Change it" onClick={() => change({ sources: s.sources, target: s.target, work: s.work, saved: s })}>
              <b>{s.name}</b>
              {s.away.length > 0 ? <small className="bad">Connect {s.away.join(" and ")} first</small> : <small>{names(s.sources.map(leaf))}<ArrowRight size={13} />{leaf(s.target)}</small>}
            </button>
            <button className="main" disabled={s.away.length > 0} onClick={() => attempt(() => ask("saved_start", { id: s.id }))}>{s.work === "move" ? "Move" : "Copy"}</button>
          </li>
        ))}
      </ul>
    </section>
  );
}

export function Transfers({ jobs, by, attempt, open, start }: { jobs: Job[]; by: Map<number, string>; attempt: Try; open: (id: number) => void; start: (w: Wish) => void }) {
  const working = jobs.filter((j) => isAtWork(j.state));
  const waiting = jobs.filter((j) => !isAtWork(j.state) && !isOver(j.state));
  const over = jobs.filter((j) => isOver(j.state)).sort((a, b) => (b.finished ?? 0) - (a.finished ?? 0));
  const fresh = () => start({ sources: [], target: null, work: "copy" });
  const paste = () =>
    attempt(async () => {
      const { files, cut } = await clipboard();
      if (files.length === 0) throw "There are no files to paste. Copy or cut some in Explorer first.";
      start({ sources: files, target: null, work: cut ? "move" : "copy" });
    });
  const list = (title: string, some: Job[], more?: React.ReactNode) =>
    some.length > 0 && (
      <section>
        <h3>{title}<span>{some.length}</span>{more}</h3>
        <ul className="card rows">{some.map((j) => <Row key={j.id} job={j} attempt={attempt} open={() => open(j.id)} />)}</ul>
      </section>
    );
  return (
    <div className="page">
      <header className="top">
        <h1>Transfers</h1>
        <button onClick={paste}><ClipboardPaste size={17} />Paste files</button>
        <button className="main" onClick={fresh}><Plus size={17} />New copy</button>
      </header>
      {jobs.length === 0 && (
        <button className="empty drop" onClick={fresh}>
          <Frog mood="happy" width={132} />
          <h2>Drop files here</h2>
          <p>Large ones too: a copy goes on where it was, after a crash, a restart or an unplugged drive.</p>
        </button>
      )}
      <SavedOnes attempt={attempt} change={start} />
      {working.map((j) => <Big key={j.id} job={j} by={by.get(j.id)} attempt={attempt} open={() => open(j.id)} />)}
      {list("Waiting", waiting)}
      {list("Finished", over, <button className="quiet" onClick={() => attempt(() => ask("forget_finished"))}><Eraser size={15} />Clear</button>)}
    </div>
  );
}
