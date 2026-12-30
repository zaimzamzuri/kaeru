import { Pause, Pin, Play, Send as Plane, Trash2 } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { ask } from "./bridge";
import { about, Look, useClips, useKeys } from "./clips";
import { size } from "./format";
import { Frog } from "./Frog";
import { SendClip } from "./Send";
import type { Clip, ClipKind, ClipWishes, Sync } from "./types";

const KINDS: [ClipKind | null, string][] = [[null, "All"], ["text", "Text"], ["link", "Links"], ["picture", "Pictures"], ["files", "Files"]];

export function Clipboard({ wishes, sync, keysWrong, attempt }: { wishes: ClipWishes; sync: Sync | null; keysWrong: string | null; attempt: Try }) {
  const [search, setSearch] = useState("");
  const [kind, setKind] = useState<ClipKind | null>(null);
  const [sure, setSure] = useState(false);
  /** The entry that was just taken. */
  const [taken, setTaken] = useState<number | null>(null);
  /** The entry that goes to another computer. */
  const [goes, setGoes] = useState<number | null>(null);
  const [whole, setWhole] = useState<Record<number, string>>({});
  const { list, wrong, more } = useClips(search, kind);
  const field = useRef<HTMLInputElement>(null);
  const rows = useRef<HTMLUListElement>(null);
  const clips = list?.clips ?? [];
  const take = (c: Clip, plain: boolean) => void attempt(async () => { await ask("clip_copy", { id: c.id, plain }); setTaken(c.id); setAt(clips.filter((o) => o.pinned && o.id !== c.id && !c.pinned).length); });
  const pin = (c: Clip) => void attempt(() => ask("clip_pin", { id: c.id, on: !c.pinned }));
  const remove = (c: Clip) => void attempt(() => ask("clip_delete", { id: c.id }));
  const { here, setAt, onKeyDown } = useKeys(clips, { take, pin, remove });
  const set = (clipboard: Partial<ClipWishes>) => attempt(() => ask("set", { clipboard }));
  const show = (c: Clip) => void attempt(async () => { const text = await ask<string>("clip_text", { id: c.id }); setWhole((all) => ({ ...all, [c.id]: text })); });
  const hide = (c: Clip) => setWhole(({ [c.id]: _, ...rest }) => rest);
  useEffect(() => void field.current?.focus(), [wishes.on]);
  useEffect(() => void rows.current?.children[here]?.scrollIntoView({ block: "nearest" }), [here]);
  useEffect(() => {
    if (!sure && taken === null) return;
    const soon = setTimeout(() => { setSure(false); setTaken(null); }, 5_000);
    return () => clearTimeout(soon);
  }, [sure, taken]);

  if (!wishes.on)
    return (
      <div className="page">
        <header className="top"><h1>Clipboard</h1></header>
        <div className="empty">
          <Frog mood="awake" width={120} />
          <h2>Have again what you copied</h2>
          <p>Kaeru can keep the texts, links, pictures and files you copy{wishes.keys && `, and ${wishes.keys} opens the list over any program`}. It stays on this computer, sealed for your Windows account. What password managers copy is left out.</p>
          <button className="main" onClick={() => set({ on: true })}>Turn it on</button>
          {list && list.all > 0 && <button className="quiet" onClick={() => attempt(() => ask("clips_clear", { pinned: true }))}>Delete the {list.all.toLocaleString()} from before</button>}
        </div>
      </div>
    );
  return (
    <div className="page" onKeyDown={onKeyDown}>
      <header className="top">
        <h1>Clipboard</h1>
        <button onClick={() => set({ paused: !wishes.paused })}>{wishes.paused ? <Play size={15} /> : <Pause size={15} />}{wishes.paused ? "Go on" : "Pause"}</button>
        {clips.length > 0 && <button className={sure ? "danger" : ""} onClick={() => (sure ? void attempt(async () => { await ask("clips_clear", { pinned: false }); setSure(false); }) : setSure(true))}><Trash2 size={15} />{sure ? "Delete all but the pinned" : "Clear"}</button>}
      </header>
      {wishes.paused && <p className="notice">Paused. Nothing that you copy now is kept.</p>}
      {keysWrong && <p className="notice bad">{keysWrong} You can do that in Settings.</p>}
      <div className="find">
        <input ref={field} type="text" role="searchbox" aria-label="Search what you copied" placeholder="Search" spellCheck={false} value={search} onChange={(e) => { setSearch(e.target.value); setAt(0); }} />
        <div className="choice" role="radiogroup" aria-label="Show">
          {KINDS.map(([k, title]) => <button key={title} role="radio" aria-checked={kind === k} onClick={() => { setKind(k); setAt(0); }}>{title}</button>)}
        </div>
      </div>
      {wrong ? <p className="notice bad">{wrong}</p> : list && (clips.length === 0 ? (
        <div className="empty">
          <Frog mood="asleep" width={110} />
          <h2>{list.all > 0 ? "Nothing like that" : "Nothing yet"}</h2>
          <p>{list.all > 0 ? "No entry fits." : "Copy something in any program, and it shows up here."}</p>
        </div>
      ) : (
        <ul className="card clips" ref={rows}>
          {clips.map((c, i) => (
            <li key={c.id} data-on={i === here || undefined}>
              <button className="plain" onClick={() => { setAt(i); take(c, false); }}>
                <Look clip={c} text={whole[c.id]} />
                <small>{taken === c.id ? <b>It is in the clipboard. Ctrl+V puts it where you want it.</b> : about(c)}</small>
              </button>
              <div className="actions">
                {(c.hidden || c.more) && c.kind !== "files" && (whole[c.id] === undefined ? <button className="quiet" onClick={() => show(c)}>{c.hidden ? "Show" : "Show all"}</button> : <button className="quiet" onClick={() => hide(c)}>Less</button>)}
                {c.rich && <button className="quiet" title="Without its colours and sizes" onClick={() => take(c, true)}>Plain text</button>}
                {sync && <button className="icon quiet" aria-label="Send to another computer" title="Send to another computer" onClick={() => setGoes(c.id)}><Plane size={16} /></button>}
                <button className="icon quiet pin" aria-label="Pin" aria-pressed={c.pinned} title={c.pinned ? "Pinned. Click to let it go" : "Pin: it stays on top and is never cleared"} onClick={() => pin(c)}><Pin size={16} /></button>
                <button className="icon quiet" aria-label="Delete" title="Delete" onClick={() => remove(c)}><Trash2 size={16} /></button>
              </div>
            </li>
          ))}
        </ul>
      ))}
      {list && list.found > clips.length && <p className="about"><button onClick={more}>Show more</button></p>}
      {list && list.all > 0 && <p className="about">{list.all.toLocaleString()} {list.all === 1 ? "entry" : "entries"}, {size(list.bytes)}.{wishes.keys && !keysWrong && ` ${wishes.keys} opens a small list over any program.`}</p>}
      {goes !== null && sync && <SendClip id={goes} sync={sync} attempt={attempt} close={() => setGoes(null)} />}
    </div>
  );
}
