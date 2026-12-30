import { ArrowDownToLine, ArrowUpFromLine, ChevronDown, ChevronRight, ClipboardList, ClipboardPaste, File, FolderOpen, FolderPlus, Plus, Repeat2, Send as Plane, X } from "lucide-react";
import { useEffect, useState } from "react";
import type { Try } from "./App";
import { ask, choose, openFolder } from "./bridge";
import { deviceSays, files, leaf, parcelSays, percent, size, time, when } from "./format";
import { Frog } from "./Frog";
import { Box } from "./SyncForms";
import type { Parcel, SentClip, Sync } from "./types";

type Asked = { attempt: Try; close: () => void };

/** Files, a folder, or what is in the clipboard, once to one or more computers. */
export function SendBox({ sources: first, sync, attempt, close }: Asked & { sources: string[]; sync: Sync }) {
  const [sources, setSources] = useState(first);
  const [copied, setCopied] = useState(false);
  const [whom, setWhom] = useState(sync.devices.length === 1 ? [sync.devices[0].id] : []);
  const [busy, setBusy] = useState(false);
  const add = (what: "files" | "folder") => attempt(async () => { const some = await choose(what); if (some.length > 0) { setSources((s) => [...new Set([...s, ...some])]); setCopied(false); } });
  const go = async () => {
    setBusy(true);
    const all = async () => { for (const device of whom) await ask(copied ? "send_clip" : "send_new", copied ? { device } : { device, paths: sources }); };
    if (await attempt(all)) close();
    else setBusy(false);
  };
  return (
    <Box title="Send to a computer" close={close} roomy>
      <h3>What</h3>
      <ul className="sources">
        {copied && <li><ClipboardList size={16} /><span><b>What is in the clipboard</b>Files that were copied go as files</span><button className="icon" aria-label="Leave out the clipboard" onClick={() => setCopied(false)}><X size={15} /></button></li>}
        {sources.map((s) => <li key={s}><File size={16} /><span title={s}><b>{leaf(s)}</b>{s}</span><button className="icon" aria-label={`Leave out ${leaf(s)}`} onClick={() => setSources(sources.filter((x) => x !== s))}><X size={15} /></button></li>)}
        <li className="add">
          <button onClick={() => add("files")}><Plus size={16} />Files</button>
          <button onClick={() => add("folder")}><FolderPlus size={16} />A folder</button>
          {sync.clipboard && !copied && sources.length === 0 && <button onClick={() => setCopied(true)}><ClipboardList size={16} />The clipboard</button>}
        </li>
      </ul>
      <h3>To</h3>
      <ul className="sources whom">{sync.devices.map((d) => <li key={d.id}><label><input type="checkbox" checked={whom.includes(d.id)} onChange={(e) => setWhom(e.target.checked ? [...whom, d.id] : whom.filter((i) => i !== d.id))} /><span><b>{d.name}</b>{deviceSays(d)}</span></label></li>)}</ul>
      <p className="plan">{copied ? "It waits there for a click." : "The other computer says where it goes. Nothing there is replaced, and your files stay here. If it is away, they wait until it is back."}</p>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={whom.length === 0 || busy || (!copied && sources.length === 0)} onClick={go}><Plane size={16} />Send</button></footer>
    </Box>
  );
}

/** Something was dropped, and it can be meant in two ways. */
export function Dropped({ paths, send, share, close }: { paths: string[]; send: () => void; share: () => void; close: () => void }) {
  return (
    <Box title={leaf(paths[0])} close={close}>
      <div className="ways">
        <button onClick={send}><Plane size={26} strokeWidth={1.6} /><b>Send it once</b><small>A copy goes to another computer.</small></button>
        <button onClick={share}><Repeat2 size={26} strokeWidth={1.6} /><b>Keep it the same</b><small>Every change of this folder goes over, from now on.</small></button>
      </div>
    </Box>
  );
}

function Problems({ id, attempt }: { id: number; attempt: Try }) {
  const [all, setAll] = useState<{ path: string; why: string }[]>([]);
  useEffect(() => void attempt(async () => setAll(await ask("send_problems", { id }))), [attempt, id]);
  return <ul className="files">{all.map((p) => <li key={p.path}><b>{p.path}</b><small>{p.why}</small></li>)}</ul>;
}

function One({ parcel: p, attempt }: { parcel: Parcel; attempt: Try }) {
  const [seen, setSeen] = useState(false);
  const over = p.stage === "done" || p.stage === "refused" || p.stage === "stopped";
  const stop = () => attempt(() => ask("send_stop", { id: p.id }));
  const Icon = p.out ? ArrowUpFromLine : ArrowDownToLine;
  const done = p.stage === "going" && p.bytes > 0 ? Math.min(p.here_bytes / p.bytes, 0.999) : null;
  const waits = p.stage === "asked" && !p.out;
  const take = (to: string | null) => attempt(() => ask("send_take", { id: p.id, to }));
  return (
    <div className={waits ? "row parcel needs" : "row parcel"} data-over={over || undefined}>
      <Icon size={20} />
      <div className="plain">
        <b>{p.label} <span>{p.out ? "to" : "from"} {p.name}</span></b>
        <small>{parcelSays(p)}</small>
        {done !== null && <div className="bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.floor(done * 100)} aria-label={p.label}><i style={{ width: `${done * 100}%` }} /></div>}
        {done !== null && <p className="now"><span>{percent(done)}, {size(p.here_bytes)} of {size(p.bytes)}</span><span>{[p.speed > 0 && `${size(p.speed)}/s`, p.left_ms !== null && p.left_ms >= 1000 && `${time(p.left_ms)} left`].filter(Boolean).join(", ")}</span></p>}
        {p.missed > 0 && over && <button className="quiet" aria-expanded={seen} onClick={() => setSeen(!seen)}>{seen ? <ChevronDown size={16} /> : <ChevronRight size={16} />}{files(p.missed)} did not come along</button>}
        {seen && <Problems id={p.id} attempt={attempt} />}
      </div>
      <div className="actions">
        {waits && <button onClick={stop}>No, thanks</button>}
        {waits && <button title="Choose where it goes" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) await ask("send_take", { id: p.id, to: folder }); })}><FolderOpen size={16} />Choose</button>}
        {waits && <button className="main" title={`It goes to ${p.inbox}`} onClick={() => take(null)}>Take it</button>}
        {!waits && !over && <button onClick={stop}>Stop</button>}
        {over && !p.out && p.stage === "done" && p.to && <button className="icon" title={`Open ${p.to}`} aria-label={`Open the folder of ${p.label}`} onClick={() => attempt(() => openFolder(p.to))}><FolderOpen size={17} /></button>}
        {over && <button className="icon" title="Off the list" aria-label={`Take ${p.label} off the list`} onClick={() => attempt(() => ask("send_clear", { id: p.id }))}><X size={17} /></button>}
      </div>
    </div>
  );
}

const KIND = { text: "a text", link: "a link", picture: "a picture" };

/** Something from the clipboard of another computer. What it says is only shown when somebody wants to see it. */
function Copied({ clip, attempt }: { clip: SentClip; attempt: Try }) {
  const [text, setText] = useState<string | null>(null);
  const look = () => attempt(async () => { const a = await ask<{ text: string; secret: boolean }>("send_clip_look", { id: clip.id }); setText(a.text); });
  return (
    <div className="row parcel needs">
      <ClipboardList size={20} />
      <div className="plain">
        <b>{clip.name} <span>copied {KIND[clip.kind]} for you</span></b>
        <small>{size(clip.bytes)}, {when(clip.at)}</small>
        {text !== null && <p className="said">{text}</p>}
      </div>
      <div className="actions">
        {clip.kind !== "picture" && text === null && <button className="quiet" onClick={look}>Show</button>}
        <button onClick={() => attempt(() => ask("send_clip_drop", { id: clip.id }))}>No, thanks</button>
        <button className="main" onClick={() => attempt(() => ask("send_clip_take", { id: clip.id }))}><ClipboardPaste size={16} />Into the clipboard</button>
      </div>
    </div>
  );
}

export function Parcels({ sync, attempt }: { sync: Sync; attempt: Try }) {
  const over = sync.parcels.filter((p) => ["done", "refused", "stopped"].includes(p.stage)).length;
  if (sync.parcels.length + sync.clips.length === 0) return null;
  return (
    <section className="card rows parcels" aria-label="Sent">
      {sync.clips.map((c) => <Copied key={`c${c.id}`} clip={c} attempt={attempt} />)}
      {sync.parcels.map((p) => <One key={p.id} parcel={{ ...p, inbox: sync.inbox_now }} attempt={attempt} />)}
      {over > 2 && <div className="row"><button className="quiet" onClick={() => attempt(() => ask("send_clear"))}>Take the {over} that are over off the list</button></div>}
    </section>
  );
}

/** Asks which computer something from the history goes to, and sends it. */
export function SendClip({ id, sync, attempt, close }: Asked & { id: number; sync: Sync }) {
  return (
    <Box title="Send to" close={close}>
      <div className="ways one">
        {sync.devices.map((d) => (
          <button key={d.id} disabled={!d.connected} onClick={() => attempt(() => ask("send_clip", { device: d.id, clip: id })).then((ok) => ok && close())}>
            <Frog mood={d.connected ? "awake" : "asleep"} grey={!d.connected} width={40} /><b>{d.name}</b><small>{deviceSays(d)}</small>
          </button>
        ))}
      </div>
    </Box>
  );
}
