import { Copy, Folder, FolderOpen, FolderSearch, Square, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { ask, choose, showFile } from "./bridge";
import { Group, isOver, Progress } from "./Check";
import { checkNames, leaf, size, verdict, when } from "./format";
import { Frog } from "./Frog";
import type { Check, Twins } from "./types";

const SIZES: [number, string][] = [[0, "All files"], [1 << 20, "From 1 MB"], [10 << 20, "From 10 MB"], [100 << 20, "From 100 MB"], [1 << 30, "From 1 GB"]];

function Twin({ group, attempt }: { group: Twins; attempt: Try }) {
  return (
    <li className="twin">
      <h4><Copy size={15} /><b>{leaf(group.files[0].path)}</b><span>{group.files.length} × {size(group.size)}</span></h4>
      <ul>
        {group.files.map((f) => (
          <li key={f.path}>
            <div>
              <span title={f.path}>{f.path}</span>
              <small>{when(f.modified)}{f.names.length > 0 && ` · the same file is also ${f.names.join(" and ")}`}</small>
            </div>
            <button className="icon quiet" title="Show it in Explorer" aria-label={`Show ${f.path} in Explorer`} onClick={() => attempt(() => showFile(f.path))}><FolderOpen size={16} /></button>
          </li>
        ))}
      </ul>
    </li>
  );
}

function One({ check, attempt }: { check: Check; attempt: Try }) {
  const [list, setList] = useState<Twins[]>([]);
  const { mood, title, about } = verdict(check);
  const count = check.twins?.groups ?? 0;
  const over = isOver(check);
  const get = (from: number) => ask<Twins[]>("check_groups", { id: check.id, from });
  // On the way the order still changes, so the list is shown when it is over.
  useEffect(() => {
    let gone = false;
    if (over && count > 0) get(0).then((l) => gone || setList(l), () => {});
    return () => void (gone = true);
  }, [check.id, over, count]);
  const act = (what: string) => () => attempt(() => ask(what, { id: check.id }));
  return (
    <section className="card check" data-mood={mood}>
      <header>
        <Frog mood={mood} grey={check.state === "stopped"} width={48} />
        <div>
          <h2>{title}</h2>
          <p title={check.places!.join("\n")}>{checkNames(check)}{about && ` · ${about}`}{check.finished && ` · ${when(check.finished)}`}</p>
        </div>
        <div className="actions">
          {over
            ? <button className="icon" title="Remove from the list" aria-label={`Remove ${checkNames(check)} from the list`} onClick={act("check_forget")}><X size={16} /></button>
            : <button onClick={act("check_stop")}><Square size={14} />Stop</button>}
        </div>
      </header>
      {!over && <Progress check={check} />}
      {list.length > 0 && <ul className="twins">{list.map((g) => <Twin key={g.files[0].path} group={g} attempt={attempt} />)}</ul>}
      {list.length > 0 && list.length < count && <button className="quiet" onClick={() => get(list.length).then((l) => setList([...list, ...l]), () => {})}>Show more</button>}
      {over && <Group check={check} kind="unread" title="Could not be read" bad />}
    </section>
  );
}

export function Duplicates({ checks, attempt, drop }: { checks: Check[]; attempt: Try; drop: React.RefObject<((paths: string[]) => void) | null> }) {
  const [places, setPlaces] = useState<string[]>([]);
  const [least, setLeast] = useState(1 << 20);
  const add = (more: string[]) => setPlaces((all) => [...new Set([...all, ...more])]);
  const take = useRef(add);
  take.current = add;
  useEffect(() => {
    drop.current = (paths) => take.current(paths);
    return () => void (drop.current = null);
  }, [drop]);
  const pick = () => attempt(async () => add(await choose("folder")));
  const start = () => attempt(async () => { await ask("check", { what: "twins", places, least }); setPlaces([]); });
  return (
    <>
      <section className={places.length > 0 ? "card look" : "drop low"}>
        {places.length > 0 ? (
          <>
            <ul className="sources">
              {places.map((p) => <li key={p}><Folder size={17} /><span><b>{leaf(p)}</b>{p}</span><button className="icon" aria-label={`Leave out ${p}`} onClick={() => setPlaces(places.filter((o) => o !== p))}><X size={15} /></button></li>)}
              <li className="add"><button className="quiet" onClick={pick}><FolderOpen size={16} />Another folder or drive</button></li>
            </ul>
            <footer>
              <select aria-label="Which files" value={least} onChange={(e) => setLeast(Number(e.target.value))}>{SIZES.map(([n, t]) => <option key={n} value={n}>{t}</option>)}</select>
              <button className="main" onClick={start}><FolderSearch size={17} />Look for duplicates</button>
            </footer>
          </>
        ) : (
          <>
            <Copy size={34} />
            <div><h2>Drop folders or drives here</h2><p>See which files are there more than once, and how much room they take. Every byte is compared. Kaeru only shows them and deletes nothing.</p></div>
            <div className="actions"><button className="main" onClick={pick}>Choose a folder</button></div>
          </>
        )}
      </section>
      {checks.filter((c) => c.what === "twins").toSorted((a, b) => b.id - a.id).map((c) => <One key={c.id} check={c} attempt={attempt} />)}
    </>
  );
}
