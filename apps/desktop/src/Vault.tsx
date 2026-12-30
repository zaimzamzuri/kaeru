import { FileKey, FolderOpen, LockKeyhole, LockKeyholeOpen, Plus } from "lucide-react";
import { useEffect, useState } from "react";
import type { Try } from "./App";
import { ask, choose, showFile } from "./bridge";
import { inner, percent, vaultSays } from "./format";
import { Frog } from "./Frog";
import { Box } from "./SyncForms";
import type { Vault } from "./types";
import { VaultInside } from "./VaultInside";

type Drop = React.RefObject<((paths: string[]) => void) | null>;
const PETAL = "M48 58C36 46 37 25 48 11c11 14 12 35 0 47z";
const SHORTEST = 8;

/** A lotus on the pond. Locked it is closed, and open it shows who lives in it. */
export function Lotus({ vault, wide = 92 }: { vault?: Vault; wide?: number }) {
  const open = vault !== undefined && vault.state !== "locked";
  const petal = (closed: number, spread: number, colour: string, className?: string) => <path className={className} d={PETAL} fill={colour} style={{ transform: `rotate(${open ? spread : closed}deg)` }} />;
  return (
    <div className="lotus" data-open={open || undefined} data-far={vault && !vault.here ? true : undefined} style={{ width: wide }}>
      <svg viewBox="0 0 96 72" aria-hidden="true">
        <ellipse className="leaf" cx="48" cy="60" rx="40" ry="9" />
        {petal(-16, -84, "#7f9486")}{petal(16, 84, "#7f9486")}
        {petal(-10, -52, "#a9bbaf")}{petal(10, 52, "#a9bbaf")}
        {petal(0, 0, "#cfdbd3", "middle")}
        <g className="who"><svg x="27" y="13" width="42" height="42"><Frog mood={vault ? (vault.work ? "awake" : vaultSays(vault).mood === "asks" ? "asks" : "happy") : "happy"} width={42} /></svg></g>
        {petal(-4, -70, "#e6eee8")}{petal(4, 70, "#f7faf6")}
      </svg>
    </div>
  );
}

const Secret = ({ title, note, value, change }: { title: string; note?: React.ReactNode; value: string; change: (v: string) => void }) => (
  <label><span>{title}{note && <small>{note}</small>}</span><input type="password" autoComplete="off" value={value} onChange={(e) => change(e.target.value)} /></label>
);
const Twice = ({ value: [one, two], change }: { value: string[]; change: (v: string[]) => void }) => (
  <>
    <Secret title="New password" note={`At least ${SHORTEST} letters. A few words are easy to keep in mind.`} value={one} change={(v) => change([v, two])} />
    <Secret title="The same again" note={two && one !== two ? <span className="bad">These are two different ones.</span> : ""} value={two} change={(v) => change([one, v])} />
  </>
);
const fits = ([one, two]: string[]) => one.length >= SHORTEST && one === two;

type Asked = { vault: Vault; attempt: Try; close: () => void };

/** The key that opens it when the password is forgotten. Without `password` it asks for it. */
function RecoveryKey({ vault, attempt, close, password: known }: Asked & { password?: string }) {
  const [typed, setTyped] = useState("");
  const [file, setFile] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const password = known ?? typed;
  const save = async () => {
    const [to] = await choose("folder");
    if (!to) return;
    setBusy(true);
    await attempt(async () => setFile((await ask<{ file: string }>("vault_key", { id: vault.id, password, to })).file));
    setBusy(false);
  };
  return (
    <Box title={known ? `${vault.name} is ready` : "Recovery key"} close={close}>
      <p>{known && "One more thing: "}the recovery key opens the vault when the password is forgotten. Print the file, or put it on a stick in a safe place. Whoever has it can open the vault.</p>
      {file ? <p className="notice spaced line-up"><span>{file}</span><button onClick={() => attempt(() => showFile(file))}>Show it</button></p> : !known && <div className="choices"><Secret title="Password of this vault" value={typed} change={setTyped} /></div>}
      <footer>{file ? <button className="main" onClick={close}>Good</button> : <><button onClick={close}>{known ? "Later" : "Cancel"}</button><button className="main" disabled={busy || !password} onClick={() => attempt(save)}><FileKey size={16} />Save it as a file</button></>}</footer>
    </Box>
  );
}

function NewVault({ attempt, close, made }: { attempt: Try; close: () => void; made: (v: Vault, password: string) => void }) {
  const [at, setAt] = useState<string | null>(null);
  const [name, setName] = useState("");
  const [passwords, setPasswords] = useState(["", ""]);
  const [busy, setBusy] = useState(false);
  const path = at && `${at.replace(/\\+$/, "")}\\${name.trim()}`;
  const go = async () => {
    setBusy(true);
    await attempt(async () => made(await ask<Vault>("vault_new", { path, name: name.trim(), password: passwords[0] }), passwords[0]));
    setBusy(false);
  };
  return (
    <Box title="New vault" close={close}>
      <div className="choices">
        <label><span>Name</span><input type="text" value={name} maxLength={80} placeholder="Private" onChange={(e) => setName(e.target.value)} /></label>
        <div className="field"><span>Where<small className="path">{at ? (name.trim() ? path : at) : "A folder of its own is made there."}</small></span><button type="button" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) setAt(folder); })}><FolderOpen size={16} />Choose</button></div>
        <Twice value={passwords} change={setPasswords} />
      </div>
      <p className="notice warn spaced">Without this password nobody can open the vault again. Not you, and not Kaeru.</p>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={busy || !at || !name.trim() || !fits(passwords)} onClick={go}>{busy ? "Makes it" : "Make the vault"}</button></footer>
    </Box>
  );
}

function NewPassword({ vault, attempt, close }: Asked) {
  const [old, setOld] = useState("");
  const [passwords, setPasswords] = useState(["", ""]);
  const [busy, setBusy] = useState(false);
  const go = async () => { setBusy(true); if (await attempt(() => ask("vault_password", { id: vault.id, old, new: passwords[0] }))) close(); else setBusy(false); };
  return (
    <Box title="Another password" close={close}>
      <div className="choices"><Secret title="The password of now" note="Or the recovery key." value={old} change={setOld} /><Twice value={passwords} change={setPasswords} /></div>
      <p className="plan">The recovery key stays the same.</p>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={busy || !old || !fits(passwords)} onClick={go}>Change it</button></footer>
    </Box>
  );
}

const TIMES: [number, string][] = [[1, "1 minute"], [5, "5 minutes"], [15, "15 minutes"], [30, "30 minutes"], [60, "1 hour"], [240, "4 hours"], [0, "Never"]];
function Change({ vault, attempt, close, gone, other }: Asked & { gone: () => void; other: (what: "key" | "password") => void }) {
  const [name, setName] = useState(vault.name);
  const [{ lock, idle }, setWishes] = useState(vault.wishes);
  const [sure, setSure] = useState(false);
  const save = () => attempt(async () => { await ask("vault_set", { id: vault.id, name, lock, idle }); close(); });
  return (
    <Box title={vault.name} close={close}>
      <div className="choices">
        <label><span>Name</span><input type="text" value={name} maxLength={80} onChange={(e) => setName(e.target.value)} /></label>
        <label><span>Lock it when nobody has used it for</span><select value={idle} onChange={(e) => setWishes({ lock, idle: Number(e.target.value) })}>{!TIMES.some(([n]) => n === idle) && <option value={idle}>{idle} minutes</option>}{TIMES.map(([n, t]) => <option key={n} value={n}>{t}</option>)}</select></label>
        <label><span>Lock it when the screen is locked</span><input type="checkbox" role="switch" checked={lock} onChange={(e) => setWishes({ idle, lock: e.target.checked })} /></label>
        <div className="field"><span>Password</span><button onClick={() => other("password")}>Change</button></div>
        <div className="field"><span>Recovery key<small>For the day the password is forgotten.</small></span><button onClick={() => other("key")}>Save it</button></div>
        <div className="field"><span>Where it is<small className="path">{vault.path}</small></span><button onClick={() => attempt(() => showFile(vault.path))}>Show it</button></div>
      </div>
      <footer>
        <button className={sure ? "danger first" : "first"} onClick={() => (sure ? attempt(async () => { await ask("vault_forget", { id: vault.id }); gone(); }) : setSure(true))}>{sure ? "Take it off, its folder stays" : "Take it off the list"}</button>
        <button onClick={close}>Cancel</button><button className="main" disabled={!name.trim()} onClick={save}>Save</button>
      </footer>
    </Box>
  );
}

/** The password of a locked one, and the way in. */
function Unlock({ vault, attempt, opened, focus }: { vault: Vault; attempt: Try; opened: () => void; focus: boolean }) {
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const open = async () => { setBusy(true); if (await attempt(() => ask("vault_unlock", { id: vault.id, password }))) opened(); setBusy(false); setPassword(""); };
  return (
    <form className="unlock" onSubmit={(e) => { e.preventDefault(); void open(); }}>
      <input type="password" autoComplete="off" autoFocus={focus} aria-label={`Password of ${vault.name}`} placeholder="Password or recovery key" value={password} onChange={(e) => setPassword(e.target.value)} />
      <button className="main" disabled={busy || !password}><LockKeyholeOpen size={16} />{busy ? "Opens it" : vault.state === "closing" ? "Keep it open" : "Open"}</button>
    </form>
  );
}

export const Progress = ({ vault: { id, work: w }, attempt }: { vault: Vault; attempt: Try }) => w && (
  <div className="going">
    {w.all > 0 && <div className="bar"><i style={{ width: percent(Math.min(1, w.done / w.all)) }} /></div>}
    <p className="now"><span>{inner(w.name)}</span><span>{w.all_files > 0 ? `${w.files.toLocaleString()} of ${w.all_files.toLocaleString()}` : ""} <button className="quiet" disabled={w.stopping} onClick={() => attempt(() => ask("vault_stop", { id }))}>Stop</button></span></p>
  </div>
);

export function Vaults({ vaults, at, go, attempt, drop }: { vaults: Vault[]; at: string | null; go: (id: string | null) => void; attempt: Try; drop: Drop }) {
  const [asks, setAsks] = useState<"new" | { id: string; what: "change" | "key" | "password"; password?: string } | null>(null);
  const inside = vaults.find((v) => v.id === at && v.state === "open");
  const close = () => setAsks(null);
  useEffect(() => {
    if (inside) return;
    drop.current = () => void attempt(async () => { throw new Error("Open a vault first, and then let go of the files over it."); });
    return () => void (drop.current = null);
  }, [drop, attempt, inside]);
  const find = () => attempt(async () => { const [path] = await choose("folder"); if (path) await ask("vault_open", { path }); });
  const asked = asks && asks !== "new" ? vaults.find((v) => v.id === asks.id) : undefined;
  const boxes = (
    <>
      {asks === "new" && <NewVault attempt={attempt} close={close} made={(v, password) => { go(v.id); setAsks({ id: v.id, what: "key", password }); }} />}
      {asks && asks !== "new" && asked && (asks.what === "change" ? <Change vault={asked} attempt={attempt} close={close} gone={() => { close(); go(null); }} other={(what) => setAsks({ id: asked.id, what })} />
        : asks.what === "key" ? <RecoveryKey vault={asked} password={asks.password} attempt={attempt} close={close} />
        : <NewPassword vault={asked} attempt={attempt} close={close} />)}
    </>
  );
  if (inside) return <>{<VaultInside key={inside.id} vault={inside} attempt={attempt} drop={drop} back={() => go(null)} change={() => setAsks({ id: inside.id, what: "change" })} />}{boxes}</>;
  const locked = vaults.filter((v) => v.state === "locked" && v.here);
  return (
    <div className="page">
      <header className="top">
        <h1>Vault</h1>
        {vaults.length > 0 && <><button onClick={find}><FolderOpen size={17} />Open an existing one</button><button className="main" onClick={() => setAsks("new")}><Plus size={17} />New vault</button></>}
      </header>
      {vaults.length === 0 ? (
        <section className="empty card first-vault">
          <Lotus wide={190} />
          <h2>A folder that is really locked</h2>
          <p>What is in it, every name and every folder is sealed with your password. Look at pictures, films and letters right here, without anything readable on the disk.</p>
          <div className="actions"><button onClick={find}><FolderOpen size={17} />Open an existing one</button><button className="main" onClick={() => setAsks("new")}><Plus size={17} />New vault</button></div>
        </section>
      ) : vaults.map((v) => {
        const { mood, title, about } = vaultSays(v);
        return (
          <section key={v.id} className="card vault" data-mood={mood} data-state={v.state}>
            <Lotus vault={v} />
            <div className="said">
              <h2>{v.name}</h2>
              <p><em>{title}</em>{about && ` · ${about}`}</p>
              <Progress vault={v} attempt={attempt} />
            </div>
            {v.state === "open" ? (
              <div className="actions">
                <button className="main" onClick={() => go(v.id)}><FolderOpen size={16} />Look inside</button>
                <button onClick={() => attempt(() => ask("vault_lock", { id: v.id }))}><LockKeyhole size={16} />Lock</button>
              </div>
            ) : v.here && <Unlock vault={v} attempt={attempt} opened={() => go(v.id)} focus={locked.length === 1 && locked[0] === v} />}
            <button className="quiet" onClick={() => setAsks({ id: v.id, what: "change" })}>Change</button>
          </section>
        );
      })}
      {vaults.length > 0 && <p className="about">A vault has the format of Cryptomator, so its free apps for phones and other computers open it too. Backups and Sync take it along sealed.</p>}
      {boxes}
    </div>
  );
}
