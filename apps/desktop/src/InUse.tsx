import { FileSearch, RotateCw, Square } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { ask, choose } from "./bridge";
import { helps, leaf, names, whoSays } from "./format";
import { Frog } from "./Frog";
import type { Holder, Who } from "./types";

const FEW = 3;

function One({ holder, attempt, again }: { holder: Holder; attempt: Try; again: () => void }) {
  const [sure, setSure] = useState(false);
  const [asked, setAsked] = useState(false);
  const [all, setAll] = useState(false);
  useEffect(() => {
    if (!sure) return;
    const soon = setTimeout(() => setSure(false), 6_000);
    return () => clearTimeout(soon);
  }, [sure]);
  const which = { pid: holder.pid, began: holder.began };
  const close = () => attempt(async () => {
    await ask("who_close", which);
    setAsked(true);
    // It may ask back whether something is to be saved, so there is no hurry.
    setTimeout(again, 1_500);
  });
  const end = () => attempt(async () => { await ask("who_end", which); again(); });
  const shown = all ? holder.files : holder.files.slice(0, FEW);
  return (
    <li className="holder">
      <div>
        <b>{holder.name}</b>
        <small title={holder.path ?? undefined}>{holder.path ? leaf(holder.path) : "no file known"}, number {holder.pid}</small>
        <p>{asked ? "It was asked to close. Look at its window: it may want an answer." : helps(holder)}</p>
        <ul>{shown.map((f) => <li key={f} title={f}>{f}</li>)}</ul>
        {holder.count > shown.length && (holder.files.length > shown.length
          ? <button className="quiet" onClick={() => setAll(true)}>Show {(holder.files.length - shown.length).toLocaleString()} more</button>
          : <small>and {(holder.count - shown.length).toLocaleString()} more</small>)}
      </div>
      <div className="actions">
        {holder.window && <button className="main" onClick={close}>Close it</button>}
        {holder.can_end && <button className={sure ? "danger" : ""} onClick={() => (sure ? end() : setSure(true))}>{sure ? "End it, unsaved work is lost" : "End it"}</button>}
      </div>
    </li>
  );
}

export function InUse({ who, attempt, drop }: { who: Who | null; attempt: Try; drop: React.RefObject<((paths: string[]) => void) | null> }) {
  const look = (paths: string[]) => paths.length > 0 && attempt(() => ask("who", { paths }));
  const take = useRef(look);
  take.current = look;
  useEffect(() => {
    drop.current = (paths) => void take.current(paths);
    return () => void (drop.current = null);
  }, [drop]);
  const pick = (what: "files" | "folder") => () => attempt(async () => void (await look(await choose(what))));
  const looks = who?.state === "looking";
  const says = who && whoSays(who);
  return (
    <>
      <section className="drop low">
        <FileSearch size={34} />
        <div><h2>Drop a file or a folder here</h2><p>See which program keeps it from being moved, deleted or removed.</p></div>
        <div className="actions"><button className="main" onClick={pick("folder")}>Choose a folder</button><button onClick={pick("files")}>Files</button></div>
      </section>
      {who && says && (
        <section className="card check" data-mood={says.mood}>
          <header>
            <Frog mood={says.mood} grey={who.state === "stopped"} width={48} />
            <div>
              <h2>{says.title}</h2>
              <p title={who.paths.join("\n")}>{names(who.paths)}{says.about && ` · ${says.about}`}</p>
            </div>
            <div className="actions">
              {looks
                ? <button onClick={() => attempt(() => ask("who_stop"))}><Square size={14} />Stop</button>
                : <button onClick={() => look(who.paths)}><RotateCw size={15} />Look again</button>}
            </div>
          </header>
          {looks && <p className="now"><span>{who.now ?? " "}</span></p>}
          {who.holders.length > 0 && <ul className="holders">{who.holders.map((h) => <One key={`${h.pid} ${h.began}`} holder={h} attempt={attempt} again={() => void look(who.paths)} />)}</ul>}
          {!looks && who.hidden > 0 && <p className="about">Parts of Windows and programs of an administrator show only with their files, not with folders they stand in.</p>}
        </section>
      )}
    </>
  );
}
