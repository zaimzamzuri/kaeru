import { AppWindow, ArrowLeft, ChevronLeft, ChevronRight, File, FileText, Film, Folder, FolderInput, FolderOutput, FolderPlus, Image, LayoutGrid, Link2, List, LockKeyhole, Music, Pencil, Plus, Search, Settings2, Trash2, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { ask, choose, inVault, openCopy, openFolder } from "./bridge";
import { files, inner, leaf, looks, size, vaultSays, when } from "./format";
import { Frog } from "./Frog";
import { Box } from "./SyncForms";
import type { Vault, VaultList, VaultNode } from "./types";
import { Progress } from "./Vault";

type Taken = "both" | "skip" | "replace";
const HOW: [Taken, string][] = [["both", "Keep both"], ["skip", "Leave what is there"], ["replace", "Replace what is there"]];
const ICONS = { picture: Image, film: Film, sound: Music, pdf: FileText, text: FileText };
const icon = (n: VaultNode) => (n.kind === "folder" ? Folder : n.kind === "link" ? Link2 : (ICONS[looks(n.name)!] ?? File));
const things = (n: number) => (n === 1 ? "1 thing" : `${n.toLocaleString()} things`);
/** A text is shown up to here. */
const MOST = 1 << 20;

const read = async (id: string, path: string) => {
  const { data } = await ask<{ data: string }>("vault_read", { id, path, at: 0, size: MOST });
  const bytes = Uint8Array.from(atob(data), (c) => c.charCodeAt(0));
  const wide = (bytes[0] === 0xff && bytes[1] === 0xfe) ? "utf-16le" : (bytes[0] === 0xfe && bytes[1] === 0xff) ? "utf-16be" : "utf-8";
  return new TextDecoder(wide).decode(bytes);
};

function Words({ id, node }: { id: string; node: VaultNode }) {
  const [text, setText] = useState<string | null>(null);
  useEffect(() => { let here = true; read(id, node.path).then((t) => here && setText(t), (e) => here && setText(String(e))); return () => void (here = false); }, [id, node.path]);
  return <pre tabIndex={0}>{text ?? "Opens it"}{node.size > MOST && text !== null && "\n\n… There is more. Open it in its program to see all of it."}</pre>;
}

/** One file, as large as the window. Nothing of it is written to the disk. */
function Look({ vault, node, all, go, close, program, take }: { vault: Vault; node: VaultNode; all: VaultNode[]; go: (n: VaultNode) => void; close: () => void; program: (n: VaultNode) => void; take: (n: VaultNode) => void }) {
  const box = useRef<HTMLDialogElement>(null);
  const [wrong, setWrong] = useState(false);
  useEffect(() => void box.current?.showModal(), []);
  useEffect(() => setWrong(false), [node.path]);
  const at = all.findIndex((n) => n.path === node.path);
  const step = (by: number) => all[at + by] && go(all[at + by]);
  const how = looks(node.name);
  const src = inVault(vault.id, node.path);
  const key = (e: React.KeyboardEvent) => {
    // The arrows belong to a film while it has them.
    if ((e.target as HTMLElement).matches("video, audio, pre")) return;
    if (e.key === "ArrowLeft") step(-1);
    if (e.key === "ArrowRight") step(1);
  };
  return (
    <dialog ref={box} className="look-at" onClose={close} onKeyDown={key} aria-label={node.name}>
      <header>
        <div><b>{node.name}</b><small>{size(node.size)}, {when(node.modified)}</small></div>
        {all.length > 1 && <span>{at + 1} of {all.length}</span>}
        <button onClick={() => program(node)}><AppWindow size={16} />Open in its program</button>
        <button onClick={() => take(node)}><FolderOutput size={16} />Take out</button>
        <button className="icon" aria-label="Close" onClick={close}><X size={18} /></button>
      </header>
      <div className="stage" key={node.path}>
        {wrong || !how ? <div className="empty"><Frog mood="asks" width={84} /><h2>{how ? "This one cannot be shown here" : "Only its own program can show this"}</h2><button className="main" onClick={() => program(node)}><AppWindow size={16} />Open in its program</button></div>
          : how === "picture" ? <img src={src} alt={node.name} onError={() => setWrong(true)} />
          : how === "film" ? <video src={src} controls autoPlay onError={() => setWrong(true)} />
          : how === "sound" ? <audio src={src} controls autoPlay onError={() => setWrong(true)} />
          : how === "pdf" ? <iframe src={src} title={node.name} />
          : <Words id={vault.id} node={node} />}
      </div>
      {all[at - 1] && <button className="icon turn left" aria-label="The one before" onClick={() => step(-1)}><ChevronLeft size={24} /></button>}
      {all[at + 1] && <button className="icon turn right" aria-label="The next one" onClick={() => step(1)}><ChevronRight size={24} /></button>}
    </dialog>
  );
}

function Name({ title, value, go, close }: { title: string; value: string; go: (name: string) => Promise<unknown>; close: () => void }) {
  const [name, setName] = useState(value);
  const [busy, setBusy] = useState(false);
  const save = async () => { setBusy(true); await go(name.trim()); setBusy(false); };
  // The end of a name usually stays.
  const mark = (e: React.FocusEvent<HTMLInputElement>) => e.target.setSelectionRange(0, value.lastIndexOf(".") > 0 ? value.lastIndexOf(".") : value.length);
  return (
    <Box title={title} close={close}>
      <form onSubmit={(e) => { e.preventDefault(); void save(); }}>
        <input type="text" aria-label="Name" maxLength={250} value={name} onFocus={mark} onChange={(e) => setName(e.target.value)} />
        <footer><button type="button" onClick={close}>Cancel</button><button className="main" disabled={busy || !name.trim() || name.trim() === value}>{value ? "Rename" : "Make it"}</button></footer>
      </form>
    </Box>
  );
}

/** What is about to go in or out, and what happens to names that are taken. */
type Going = { way: "add"; sources: string[] } | { way: "take"; paths: string[]; to: string; taken: string[] };
function Go({ going, send, close }: { going: Going; send: (more: { if_taken?: Taken; bin?: boolean }) => Promise<string[] | null>; close: () => void }) {
  const [taken, setTaken] = useState(going.way === "take" ? going.taken : []);
  const [how, setHow] = useState<Taken>("both");
  const [bin, setBin] = useState(false);
  const [busy, setBusy] = useState(false);
  const add = going.way === "add";
  const go = async () => {
    setBusy(true);
    const more = await send({ ...(taken.length > 0 ? { if_taken: how } : {}), ...(add ? { bin } : {}) });
    setBusy(false);
    if (more) setTaken(more);
  };
  const n = add ? going.sources.length : going.paths.length;
  return (
    <Box title={add ? `Put ${n === 1 ? leaf(going.sources[0]) : things(n)} into the vault` : `Take ${n === 0 ? "everything" : n === 1 ? inner(going.paths[0]) : things(n)} out`} close={close}>
      {taken.length > 0 && (
        <>
          <p className="notice">{taken.length === 1 ? `${taken[0]} is there already.` : `${taken.slice(0, 3).join(", ")}${taken.length > 3 ? ` and ${taken.length - 3} more` : ""} are there already.`}</p>
          <div className="choice wraps" role="radiogroup" aria-label="Names that are taken">{HOW.map(([v, t]) => <button key={v} type="button" role="radio" aria-checked={how === v} onClick={() => setHow(v)}>{t}</button>)}</div>
        </>
      )}
      {add && (
        <div className="choices">
          <label><span>Move the originals to the Recycle Bin afterwards<small>Only when all of it is in the vault and was compared. Whoever looks into the Recycle Bin can read them until you empty it.</small></span><input type="checkbox" role="switch" checked={bin} onChange={(e) => setBin(e.target.checked)} /></label>
        </div>
      )}
      <footer><button onClick={close}>Cancel</button><button className="main" data-first disabled={busy} onClick={go}>{add ? "Put in" : "Take out"}</button></footer>
    </Box>
  );
}

/** How the last thing ended that was done. */
function Came({ vault }: { vault: Vault }) {
  const c = vault.came;
  // What went well does not have to be said for long.
  const good = !!c && !c.problem && c.came.failed === 0;
  const [old, setOld] = useState(false);
  useEffect(() => {
    const left = good ? c.at + 20_000 - Date.now() : 1e9;
    setOld(left <= 0);
    const timer = setTimeout(() => setOld(true), Math.max(0, left));
    return () => clearTimeout(timer);
  }, [good, c?.at]);
  if (!c || vault.work || (good && old)) return null;
  const { files: n, bytes, skipped, failed, named, binned, stopped } = c.came;
  const bad = !good;
  const title = c.problem ? "It did not get to its end" : stopped ? "Stopped" : { add: `${files(n)} put in, ${size(bytes)}`, take: `${files(n)} taken out, ${size(bytes)}`, remove: `${things(n)} removed` }[c.what];
  const about = [c.problem, (stopped || c.problem) && n > 0 && `${files(n)} ${n === 1 ? "was" : "were"} done`, skipped > 0 && `${files(skipped)} left out, the name is taken`, failed > 0 && `${failed.toLocaleString()} did not work`, binned > 0 && "The originals are in the Recycle Bin", when(c.at)].filter(Boolean).join(" · ");
  return (
    <section className="card check" data-mood={bad ? "asks" : stopped ? "asleep" : "happy"}>
      <header><Frog mood={bad ? "asks" : stopped ? "asleep" : "happy"} grey={stopped} width={40} /><div><h2>{title}</h2><p title={about}>{about}</p></div></header>
      {named.length > 0 && <div className="group bad"><ul className="files">{named.map(([path, why]) => <li key={path}><b>{path}</b><small>{why}</small></li>)}</ul></div>}
    </section>
  );
}

type Props = { vault: Vault; attempt: Try; back: () => void; change: () => void; drop: React.RefObject<((paths: string[]) => void) | null> };

export function VaultInside({ vault, attempt, back, change, drop }: Props) {
  const { id, turn } = vault;
  const [path, setPath] = useState("");
  const [search, setSearch] = useState("");
  const [seen, setSeen] = useState<VaultList | string | null>(null);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  /** These go into the folder that is chosen next. */
  const [moving, setMoving] = useState<string[] | null>(null);
  const [tiles, setTiles] = useState<boolean | null>(null);
  const [look, setLook] = useState<VaultNode | null>(null);
  const [going, setGoing] = useState<Going | null>(null);
  const [name, setName] = useState<"folder" | VaultNode | null>(null);
  const [sure, setSure] = useState(false);
  const [menu, setMenu] = useState(false);
  const asked = useRef(0);
  const get = useCallback((from = 0) => ask<VaultList>("vault_browse", { id, path, search, from, most: 500 }), [id, path, search]);
  useEffect(() => {
    const mine = ++asked.current;
    const timer = setTimeout(() => get().then((s) => mine === asked.current && setSeen(s), (e) => {
      if (mine !== asked.current) return;
      // The folder has gone. The one above it is still there.
      if (path) setPath(path.slice(0, Math.max(0, path.lastIndexOf("/")))); else setSeen(String(e));
    }), search ? 200 : 0);
    return () => clearTimeout(timer);
  }, [get, turn, path, search]);
  useEffect(() => setSure(false), [picked]);
  const list = typeof seen === "object" && seen ? seen : null;
  const nodes = list?.nodes ?? [];
  const steps = path ? path.split("/") : [];
  const into = (to: string) => { setPath(to); setSearch(""); setPicked(new Set()); };
  const turnOn = (at: string) => setPicked((p) => { const next = new Set(p); if (!next.delete(at)) next.add(at); return next; });
  const shown = nodes.filter((n) => n.kind === "file" && looks(n.name));
  const pictures = nodes.filter((n) => n.kind === "file" && looks(n.name) === "picture").length;
  const asTiles = tiles ?? (pictures >= 4 && pictures * 2 > nodes.length);
  const only = picked.size === 1 ? nodes.find((n) => picked.has(n.path)) : undefined;

  const add = (sources: string[]) => sources.length > 0 && setGoing({ way: "add", sources });
  const adds = useRef(add);
  adds.current = add;
  useEffect(() => {
    drop.current = (paths) => adds.current(paths);
    return () => void (drop.current = null);
  }, [drop]);
  const take = (paths: string[]) => attempt(async () => {
    const [to] = await choose("folder");
    if (!to) return;
    const { taken } = await ask<{ taken?: string[] }>("vault_take", { id, paths, to });
    if (taken) setGoing({ way: "take", paths, to, taken }); else setPicked(new Set());
  });
  const send = async (more: object) => {
    let left: string[] | null = null;
    await attempt(async () => {
      const args = going!.way === "add" ? { sources: going!.sources, to: path } : { paths: (going as { paths: string[] }).paths, to: (going as { to: string }).to };
      const { taken } = await ask<{ taken?: string[] }>(`vault_${going!.way}`, { id, ...args, ...more });
      if (taken) left = taken; else { setGoing(null); setPicked(new Set()); }
    });
    return left;
  };
  const program = (n: VaultNode) => attempt(async () => { const { file } = await ask<{ file: string }>("vault_lend", { id, path: n.path }); await openCopy(file); });
  const open = (n: VaultNode) => (n.kind === "folder" ? into(n.path) : n.kind === "file" ? setLook(n) : undefined);
  const move = () => attempt(async () => {
    for (const from of moving!) await ask("vault_rename", { id, from, to: path ? `${path}/${inner(from)}` : inner(from) });
    setMoving(null);
  });
  const rename = async (to: string) => {
    const from = name as VaultNode;
    const above = from.path.slice(0, from.path.length - from.name.length);
    if (await attempt(() => ask("vault_rename", { id, from: from.path, to: above + to }))) { setName(null); setPicked(new Set()); }
  };
  const folder = async (called: string) => { if (await attempt(() => ask("vault_folder", { id, path: path ? `${path}/${called}` : called }))) setName(null); };
  const remove = () => (sure ? void attempt(async () => { await ask("vault_remove", { id, paths: [...picked], sure: true }); setPicked(new Set()); }) : setSure(true));
  const { title, about } = vaultSays(vault);
  const busy = vault.work !== null;
  return (
    <div className="page">
      <header className="top">
        <button className="icon" aria-label="Back to all vaults" onClick={back}><ArrowLeft size={19} /></button>
        <h1>{vault.name}</h1>
        <button onClick={change}><Settings2 size={17} />Change</button>
        <button onClick={() => attempt(() => ask("vault_lock", { id }))}><LockKeyhole size={17} />Lock</button>
        <div className="under">
          <button className="main" aria-expanded={menu} disabled={busy} onClick={() => setMenu(!menu)}><Plus size={17} />Put in</button>
          {menu && <div className="card menu" onClick={() => setMenu(false)}><button className="quiet" onClick={() => attempt(async () => add(await choose("files")))}><File size={16} />Files</button><button className="quiet" onClick={() => attempt(async () => add(await choose("folder")))}><Folder size={16} />A folder</button></div>}
        </div>
      </header>
      {busy ? <section className="card work"><p><b>{title}</b> · {about}</p><Progress vault={vault} attempt={attempt} /></section> : <Came vault={vault} />}
      {vault.copies.length > 0 && (
        <section className="card copies">
          <h3>Open in other programs<small>What you save there goes into the vault by itself, and the copies go when it is locked.</small></h3>
          <ul>{vault.copies.map((c) => <li key={c.id}><AppWindow size={17} /><div><b>{inner(c.path)}</b>{c.problem && <small className="bad">{c.problem}</small>}</div><button onClick={() => attempt(() => openCopy(c.file))}>Open again</button><button onClick={() => attempt(() => ask("vault_done", { id, copy: c.id }))}>Done with it</button></li>)}</ul>
        </section>
      )}
      <section className="card browser inside">
        <header>
          <nav aria-label="Folder">
            <button className="quiet" onClick={() => into("")}>{vault.name}</button>
            {steps.map((s, n) => <span key={n}><ChevronRight size={14} /><button className="quiet" onClick={() => into(steps.slice(0, n + 1).join("/"))}>{s}</button></span>)}
          </nav>
          <label className="search"><Search size={16} /><input type="text" value={search} placeholder="Find something" aria-label="Find something in this vault" onChange={(e) => setSearch(e.target.value)} /></label>
          <button className="icon" title={asTiles ? "As a list" : "As pictures"} aria-label={asTiles ? "Show it as a list" : "Show it as pictures"} onClick={() => setTiles(!asTiles)}>{asTiles ? <List size={17} /> : <LayoutGrid size={17} />}</button>
          <button className="icon" title="New folder" aria-label="New folder" disabled={busy} onClick={() => setName("folder")}><FolderPlus size={17} /></button>
        </header>
        {moving ? (
          <div className="chosen"><b>{moving.length === 1 ? inner(moving[0]) : things(moving.length)}</b><span>Go to the folder where it should be.</span><button onClick={() => setMoving(null)}>Cancel</button><button className="main" onClick={move}><FolderInput size={16} />Move here</button></div>
        ) : picked.size > 0 && (
          <div className="chosen">
            <b>{things(picked.size)}</b>
            <button onClick={() => take([...picked])} disabled={busy}><FolderOutput size={16} />Take out</button>
            {only?.kind === "file" && <button onClick={() => program(only)}><AppWindow size={16} />Open in its program</button>}
            {only && <button onClick={() => setName(only)} disabled={busy}><Pencil size={16} />Rename</button>}
            <button onClick={() => { setMoving([...picked]); setPicked(new Set()); }} disabled={busy}><FolderInput size={16} />Move</button>
            <button className={sure ? "danger" : ""} onClick={remove} disabled={busy}><Trash2 size={16} />{sure ? "Gone for good. Sure?" : "Remove"}</button>
            <button className="icon quiet" aria-label="Choose nothing" onClick={() => setPicked(new Set())}><X size={16} /></button>
          </div>
        )}
        {typeof seen === "string" ? <p className="none">{seen}</p> : !list ? <p className="none">Opens it</p> : nodes.length === 0 ? (
          search ? <p className="none">Nothing here has this name</p> : <div className="empty small"><Frog mood="happy" width={72} /><h2>{path ? "This folder is empty" : "Nothing in it yet"}</h2><p>Let go of files and folders over this window, and they go in.</p></div>
        ) : asTiles ? (
          <ul className="wall-of">
            {nodes.map((n) => { const Icon = icon(n); return (
              <li key={n.path} data-picked={picked.has(n.path) || undefined}>
                <button className="plain" title={n.name} onClick={() => open(n)}>{n.kind === "file" && looks(n.name) === "picture" ? <img src={inVault(id, n.path)} alt="" loading="lazy" decoding="async" /> : <Icon size={34} />}<span>{n.name}</span></button>
                <input type="checkbox" checked={picked.has(n.path)} aria-label={`Choose ${n.name}`} onChange={() => turnOn(n.path)} />
              </li>
            ); })}
          </ul>
        ) : (
          <ul>
            {nodes.map((n) => { const Icon = icon(n); return (
              <li key={n.path}>
                <input type="checkbox" checked={picked.has(n.path)} aria-label={`Choose ${n.name}`} onChange={() => turnOn(n.path)} />
                <Icon size={18} />
                <button className="plain" disabled={n.kind === "link"} onClick={() => open(n)}>{n.name}</button>
                <small>{search && n.path !== n.name ? n.path.slice(0, -n.name.length - 1) : n.kind === "link" ? "A link. It stays in the vault" : n.kind === "file" ? when(n.modified) : ""}</small>
                <b>{n.kind === "file" ? size(n.size) : ""}</b>
              </li>
            ); })}
          </ul>
        )}
        {list && !search && nodes.length < list.all && <button className="quiet" onClick={() => get(nodes.length).then((s) => setSeen({ ...list, nodes: [...nodes, ...s.nodes] }), () => {})}>Show more of {list.all.toLocaleString()}</button>}
        {list?.cut && <p className="none">There is more. Type more of the name.</p>}
        {list && list.strange > 0 && <p className="none bad">{files(list.strange)} in this folder cannot be read: {list.strange === 1 ? "it was" : "they were"} damaged, or a sync has made a second version. <button className="quiet" onClick={() => attempt(() => openFolder(vault.path))}>Show the folder of the vault</button></p>}
      </section>
      {look && nodes.some((n) => n.path === look.path) && <Look vault={vault} node={look} all={shown.some((n) => n.path === look.path) ? shown : [look]} go={setLook} close={() => setLook(null)} program={(n) => void program(n)} take={(n) => void take([n.path])} />}
      {going && <Go going={going} send={send} close={() => setGoing(null)} />}
      {name === "folder" ? <Name title="New folder" value="" go={folder} close={() => setName(null)} /> : name && <Name title="Another name" value={name.name} go={rename} close={() => setName(null)} />}
    </div>
  );
}
