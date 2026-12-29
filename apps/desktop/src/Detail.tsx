import { ArrowLeft, CloudDownload, FolderOpen, SearchCheck } from "lucide-react";
import { useEffect, useState } from "react";
import type { Try } from "./App";
import { ask, openFolder } from "./bridge";
import { files, isOver, names, size, when } from "./format";
import { Big } from "./Transfers";
import type { Entry, IfExists, Item, Job } from "./types";

const FOR_ALL: [IfExists, string][] = [["skip", "Keep what is there"], ["newer", "Keep the newer ones"], ["replace", "Replace all"], ["both", "Keep both"]];

function Taken({ job, items, attempt }: { job: Job; items: Item[]; attempt: Try }) {
  const answer = (how: IfExists, item?: Item) => () => attempt(() => ask("answer", { id: job.id, how, items: item ? [item.id] : null }));
  return (
    <section>
      <h3>These names are there already<span>{job.tally.question.files}</span></h3>
      <div className="card taken">
        <p>For all of them: {FOR_ALL.map(([how, text]) => <button key={how} onClick={answer(how)}>{text}</button>)}</p>
        <table>
          <thead><tr><th>Name</th><th>The new one</th><th>The one that is there</th><th><span className="only">Your answer</span></th></tr></thead>
          <tbody>
            {items.map((i) => {
              const newer = i.there && i.modified > i.there.modified;
              return (
                <tr key={i.id}>
                  <td title={i.name}>{i.name}</td>
                  <td className={newer ? "newer" : ""}>{size(i.size)}<small>{when(i.modified)}{newer && ", newer"}</small></td>
                  <td className={i.there && !newer ? "newer" : ""}>{i.there ? <>{size(i.there.size)}<small>{when(i.there.modified)}{!newer && i.there.modified > i.modified && ", newer"}</small></> : "gone"}</td>
                  <td className="actions"><button onClick={answer("skip", i)}>Keep</button><button onClick={answer("replace", i)}>Replace</button><button onClick={answer("both", i)}>Both</button></td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
    </section>
  );
}

export function Detail({ job, attempt, back, look }: { job: Job; attempt: Try; back: () => void; look: (paths: string[]) => void }) {
  const [log, setLog] = useState<Entry[]>([]);
  const [taken, setTaken] = useState<Item[]>([]);
  const [bad, setBad] = useState<Item[]>([]);
  const { question, failed, busy, skipped, same, done } = job.tally;
  const { id, state } = job;
  useEffect(() => {
    let gone = false;
    const items = (state: string, count: number) => (count > 0 ? ask<Item[]>("items", { id, state }) : Promise.resolve([]));
    void Promise.all([ask<Entry[]>("events", { id }), items("question", question.files), items("failed", failed.files), items("busy", busy.files), items("skipped", skipped.files)])
      .then(([log, taken, failed, busy, skipped]) => {
        if (gone) return;
        setLog(log);
        setTaken(taken);
        setBad([...failed, ...busy, ...skipped]);
      }, () => {});
    return () => void (gone = true);
  }, [id, state, question.files, failed.files, busy.files, skipped.files]);
  const cloud = bad.filter((i) => i.note === "online");
  const held = bad.flatMap((i) => (i.note === "busy" && i.path ? [i.path] : []));
  return (
    <div className="page">
      <header className="top">
        <button className="icon" aria-label="Back" onClick={back}><ArrowLeft size={19} /></button>
        <h1>{names(job.names)}</h1>
        <button onClick={() => attempt(() => openFolder(job.target))}><FolderOpen size={17} />Open the folder</button>
      </header>
      <Big job={job} attempt={attempt} />
      <ul className="tiles">
        {([[done, { copy: "copied", move: "moved", backup: "backed up", restore: "restored" }[job.work]], [same, job.work === "backup" ? "not changed" : "there already"], [skipped, "left out"], [busy, "in use"], [failed, "failed"]] as const)
          .filter(([c]) => c.files > 0)
          .map(([c, text]) => <li key={text} className={text === "failed" || text === "in use" ? "bad" : ""}><b>{c.files.toLocaleString()}</b>{text}<small>{size(c.bytes)}</small></li>)}
      </ul>
      {taken.length > 0 && <Taken job={job} items={taken} attempt={attempt} />}
      {bad.length > 0 && (
        <section>
          <h3>{{ copy: "Not copied", move: "Not moved", backup: "Not backed up", restore: "Not restored" }[job.work]}<span>{failed.files + busy.files + skipped.files}</span>
            {cloud.length > 0 && isOver(state) && job.work !== "backup" && <button className="quiet" onClick={() => attempt(() => ask("retry", { id, online: true }))}><CloudDownload size={15} />Download {files(cloud.length)} and copy</button>}
            {held.length > 0 && <button className="quiet" onClick={() => look(held)}><SearchCheck size={15} />Who uses {held.length === 1 ? "it" : "them"}?</button>}
          </h3>
          <ul className="card files">{bad.map((i) => <li key={i.id}><b title={i.name}>{i.name}</b><small title={i.detail ?? undefined}>{i.text ?? "You chose to keep what was there."}</small></li>)}</ul>
        </section>
      )}
      {log.length > 0 && (
        <section>
          <h3>What happened</h3>
          <ol className="card log">{log.toReversed().map((e, i) => <li key={i}><time>{when(e.at)}</time>{e.text}</li>)}</ol>
        </section>
      )}
    </div>
  );
}
