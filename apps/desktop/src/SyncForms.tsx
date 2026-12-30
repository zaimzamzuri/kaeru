import { ChevronDown, ChevronRight, FolderOpen, X } from "lucide-react";
import { type ReactNode, useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { ask, choose } from "./bridge";
import { asCode, deviceSays, files, leaf, long, size } from "./format";
import { USUAL } from "./NewBackup";
import type { Device, Offer, Share, Sync, SyncWay, SyncWishes } from "./types";

type Asked = { attempt: Try; close: () => void };
const WAYS: [SyncWay, string, string][] = [["both", "Both ways", ""], ["send", "Only send", "What the others change does not come here."], ["take", "Only take", "What you change here does not go to the others."]];

export function Box({ title, close, roomy, children }: { title: string; close: () => void; roomy?: boolean; children: ReactNode }) {
  const box = useRef<HTMLDialogElement>(null);
  useEffect(() => {
    box.current?.showModal();
    // The browser would choose the X. Whoever types a space there closes it.
    box.current?.querySelector<HTMLElement>('[data-first], input:is([type="text"], [type="password"])')?.focus();
  }, []);
  return (
    <dialog ref={box} onClose={close} aria-labelledby="box" className={roomy ? "roomy" : undefined}>
      <header><h2 id="box">{title}</h2><button className="icon" aria-label="Close" onClick={close}><X size={18} /></button></header>
      {children}
    </dialog>
  );
}

/** A code that is shown here, or one that is typed in here. */
export function Connect({ sync, attempt, close }: Asked & { sync: Sync }) {
  const [here, setHere] = useState(true);
  const [ends, setEnds] = useState(0);
  const [now, setNow] = useState(Date.now());
  const [code, setCode] = useState("");
  const [at, setAt] = useState("");
  const [busy, setBusy] = useState(false);
  const before = useRef(sync.devices.map((d) => d.id));
  const came = sync.devices.find((d) => !before.current.includes(d.id));
  const show = () => attempt(async () => { const { seconds } = await ask<{ seconds: number }>("pair_show"); setEnds(Date.now() + seconds * 1000); });
  useEffect(() => {
    if (!here) return;
    void show();
    return () => void ask("pair_stop").catch(() => {});
  }, [here]);
  useEffect(() => { const every = setInterval(() => setNow(Date.now()), 500); return () => clearInterval(every); }, []);
  const left = Math.max(0, Math.round((ends - now) / 1000));
  const connect = async () => {
    setBusy(true);
    await attempt(() => ask("pair_with", at.trim() ? { code, at: at.trim() } : { code }));
    setBusy(false);
  };
  if (came)
    return (
      <Box title={`${came.name} is connected`} close={close}>
        <p>From now on the two know each other. Nothing is shared until you say so.</p>
        <Marks device={came} sync={sync} />
        <footer><button className="main" onClick={close}>Good</button></footer>
      </Box>
    );
  return (
    <Box title="Connect a computer" close={close}>
      <div className="choice" role="radiogroup" aria-label="Where is the code">
        <button role="radio" aria-checked={here} onClick={() => setHere(true)}>Show a code here</button>
        <button role="radio" aria-checked={!here} onClick={() => setHere(false)}>I have a code</button>
      </div>
      {here ? (
        <>
          <p className="code" aria-live="polite">{sync.code || "····-····-····"}</p>
          <p className="plan">{sync.code ? `Open Kaeru on the other computer, choose "I have a code" and type it in. It works once, for ${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")} more.` : ends > 0 ? "This code does not work any more." : ""}</p>
          {sync.code && <p className="plan">If it does not find this computer, give it this address: {sync.addresses.join(" or ") || "this computer has no network"}</p>}
          <footer>{!sync.code && ends > 0 && <button className="main" onClick={show}>Show a new code</button>}</footer>
        </>
      ) : (
        <form onSubmit={(e) => { e.preventDefault(); void connect(); }}>
          <input className="code" type="text" aria-label="The code" autoFocus spellCheck={false} autoComplete="off" placeholder="K7QF-2M9X-TR4H" value={code} onChange={(e) => setCode(asCode(e.target.value))} />
          <div className="choices"><label><span>Its address<small>Only if it is not found by itself.</small></span><input type="text" spellCheck={false} placeholder="192.168.1.20" value={at} onChange={(e) => setAt(e.target.value)} /></label></div>
          <footer><button type="button" onClick={close}>Cancel</button><button className="main" disabled={busy || code.length < 14}>{busy ? "Looks for it" : "Connect"}</button></footer>
        </form>
      )}
    </Box>
  );
}

const fours = (mark: string) => mark.match(/.{1,4}/g)?.join(" ");
/** Whoever wants to be sure compares these on both computers. */
const Marks = ({ device, sync }: { device: Device; sync: Sync }) => (
  <dl className="marks"><div><dt>{device.name}</dt><dd>{fours(device.mark)}</dd></div><div><dt>This computer</dt><dd>{fours(sync.mark)}</dd></div></dl>
);

function Ways({ value, change }: { value: SyncWay; change: (w: SyncWay) => void }) {
  return (
    <div className="field"><span>Which way<small>{WAYS.find(([w]) => w === value)![2]}</small></span>
      <div className="choice" role="radiogroup" aria-label="Which way">{WAYS.map(([w, t]) => <button key={w} type="button" role="radio" aria-checked={value === w} onClick={() => change(w)}>{t}</button>)}</div>
    </div>
  );
}

const Whom = ({ sync, value, change }: { sync: Sync; value: number[]; change: (ids: number[]) => void }) => (
  <ul className="sources whom">{sync.devices.map((d) => <li key={d.id}><label><input type="checkbox" checked={value.includes(d.id)} onChange={(e) => change(e.target.checked ? [...value, d.id] : value.filter((i) => i !== d.id))} /><span><b>{d.name}</b>{deviceSays(d)}</span></label></li>)}</ul>
);

type Rest = { leave_out: string[]; days: number };
const RestOf = ({ value, change }: { value: Rest; change: (r: Rest) => void }) => (
  <>
    <label><span>Keep old versions, in days<small>What is replaced or removed goes to .kaeru\old in the folder. 0 keeps it for ever.</small></span><input type="number" min={0} max={36500} value={value.days} onChange={(e) => change({ ...value, days: Math.max(0, Math.floor(e.target.valueAsNumber || 0)) })} /></label>
    <label className="long"><span>Leave out<small>One on each line: a name such as node_modules or *.tmp, or a whole path.</small></span><textarea rows={4} spellCheck={false} value={value.leave_out.join("\n")} onChange={(e) => change({ ...value, leave_out: e.target.value.split("\n") })} /></label>
  </>
);
const tidy = (r: Rest): Rest => ({ ...r, leave_out: r.leave_out.map((l) => l.trim()).filter(Boolean) });

/** Folders of OneDrive are refused, except when somebody insists. */
function useAnyway() {
  const [cloud, setCloud] = useState(false);
  const [anyway, setAnyway] = useState(false);
  const watch = async (work: () => Promise<unknown>) => { try { await work(); } catch (e) { if (String(e).includes("OneDrive")) setCloud(true); throw e; } };
  const line = cloud && <label><span>Share it although OneDrive has it<small>The two can get in each other's way.</small></span><input type="checkbox" role="switch" checked={anyway} onChange={(e) => setAnyway(e.target.checked)} /></label>;
  return { watch, line, args: anyway ? { anyway } : {} };
}

export function NewShare({ path: first, sync, attempt, close }: Asked & { path: string | null; sync: Sync }) {
  const [path, setPath] = useState(first);
  const [name, setName] = useState("");
  const [whom, setWhom] = useState(sync.devices.length === 1 ? [sync.devices[0].id] : []);
  const [way, setWay] = useState<SyncWay>("both");
  const [rest, setRest] = useState<Rest>({ leave_out: USUAL.leave_out, days: 30 });
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState(false);
  const cloud = useAnyway();
  const go = async () => {
    setBusy(true);
    if (await attempt(() => cloud.watch(() => ask("share_new", { path, devices: whom, ...(name.trim() ? { label: name.trim() } : {}), way, ...tidy(rest), ...cloud.args })))) close();
    else setBusy(false);
  };
  return (
    <Box title="Share a folder" close={close} roomy>
      <button className="target" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) setPath(folder); })}><FolderOpen size={18} /><span>{path ?? "Choose a folder"}</span></button>
      <h3>With</h3>
      <Whom sync={sync} value={whom} change={setWhom} />
      <div className="choices">
        <label><span>Name</span><input type="text" value={name} maxLength={60} placeholder={path ? leaf(path) : ""} onChange={(e) => setName(e.target.value)} /></label>
        <Ways value={way} change={setWay} />
        {cloud.line}
        {more && <RestOf value={rest} change={setRest} />}
      </div>
      <button className="quiet" aria-expanded={more} onClick={() => setMore(!more)}>{more ? <ChevronDown size={16} /> : <ChevronRight size={16} />}More</button>
      <p className="plan">The other computer is asked first. Before anything is copied you see how much it is and how long it takes.</p>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={!path || whom.length === 0 || busy} onClick={go}>Share</button></footer>
    </Box>
  );
}

export function Take({ offer, attempt, close }: Asked & { offer: Offer }) {
  const [folder, setFolder] = useState<string | null>(null);
  const [inside, setInside] = useState(true);
  const [way, setWay] = useState<SyncWay>("both");
  const [busy, setBusy] = useState(false);
  const cloud = useAnyway();
  // A name that is one on another computer has to be one here as well.
  const name = offer.label.replace(/[<>:"/\\|?*]/g, "_").replace(/[. ]+$/, "") || "Shared";
  const path = folder && (inside ? `${folder.replace(/\\+$/, "")}\\${name}` : folder);
  const go = async () => {
    setBusy(true);
    if (await attempt(() => cloud.watch(() => ask("share_take", { device: offer.device, folder: offer.folder, path, way, ...cloud.args })))) close();
    else setBusy(false);
  };
  return (
    <Box title={`Take ${offer.label}`} close={close} roomy>
      <p className="plan">{files(offer.files)}, {size(offer.bytes)}, from {offer.name}</p>
      <button className="target spaced" onClick={() => attempt(async () => { const [f] = await choose("folder"); if (f) setFolder(f); })}><FolderOpen size={18} /><span>{path ?? "Choose where it goes"}</span></button>
      <div className="choices">
        <label><span>Into a folder of its own<small>{inside ? `It is called ${name}.` : "What is in the chosen folder already is shared as well."}</small></span><input type="checkbox" role="switch" checked={inside} onChange={(e) => setInside(e.target.checked)} /></label>
        <Ways value={way} change={setWay} />
        {cloud.line}
      </div>
      <p className="plan">Next you see how long it takes. Nothing is copied before you press Start.</p>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={!path || busy} onClick={go}>Take it</button></footer>
    </Box>
  );
}

export function ShareBox({ share, sync, attempt, close }: Asked & { share: Share; sync: Sync }) {
  const [label, setLabel] = useState(share.label);
  const [way, setWay] = useState(share.way);
  const [whom, setWhom] = useState(share.partners.map((p) => p.id));
  const [rest, setRest] = useState<Rest>({ leave_out: share.leave_out, days: share.days });
  const [sure, setSure] = useState(false);
  const save = async () => { if (await attempt(() => ask("share_set", { id: share.id, label, way, devices: whom, ...tidy(rest) }))) close(); };
  return (
    <Box title={share.label} close={close} roomy>
      <div className="choices">
        <label><span>Name</span><input type="text" value={label} maxLength={60} onChange={(e) => setLabel(e.target.value)} /></label>
        <Ways value={way} change={setWay} />
      </div>
      <h3>With</h3>
      <Whom sync={sync} value={whom} change={setWhom} />
      <div className="choices"><RestOf value={rest} change={setRest} /></div>
      <footer>
        <button className={sure ? "danger first" : "first"} title="The files stay where they are, on every computer" onClick={() => (sure ? void attempt(() => ask("share_forget", { id: share.id })).then((ok) => ok && close()) : setSure(true))}>{sure ? "Stop it, the files stay" : "Stop sharing"}</button>
        <button onClick={close}>Cancel</button><button className="main" disabled={whom.length === 0} onClick={save}>Save</button>
      </footer>
    </Box>
  );
}

export function DeviceBox({ device, sync, attempt, close }: Asked & { device: Device; sync: Sync }) {
  const { name, fixed: at, paused, takes, clips_in, clips_out } = device;
  const [w, setW] = useState({ name, at, paused, takes, clips_in, clips_out });
  const [sure, setSure] = useState(false);
  const save = async () => { if (await attempt(() => ask("device_set", { ...w, id: device.id, name: w.name.trim() || device.name, at: w.at.trim() }))) close(); };
  const on = (key: "paused" | "takes" | "clips_in" | "clips_out") => <input type="checkbox" role="switch" checked={w[key]} onChange={(e) => setW({ ...w, [key]: e.target.checked })} />;
  return (
    <Box title={device.name} close={close} roomy>
      <p className="plan">{device.connected || !device.seen ? deviceSays(device) : `Away since ${long(device.seen)}`}{device.at && `, ${device.at}`}{device.speed > 0 && `. The line was tried: ${size(device.speed)}/s`}</p>
      <div className="choices">
        <label><span>Name</span><input type="text" value={w.name} maxLength={60} onChange={(e) => setW({ ...w, name: e.target.value })} /></label>
        <label><span>Address<small>Only if it is not found by itself.</small></span><input type="text" spellCheck={false} value={w.at} placeholder={device.at || "192.168.1.20"} onChange={(e) => setW({ ...w, at: e.target.value })} /></label>
        <label><span>Pause<small>No connection to it as long as this is on.</small></span>{on("paused")}</label>
        <label><span>Its files come without a question<small>They go to {sync.inbox_now || "the usual folder"}. Nothing there is replaced.</small></span>{on("takes")}</label>
        {sync.clipboard && <label><span>What it sends of its clipboard goes into the one here<small>Without a click. What was in it before is replaced.</small></span>{on("clips_in")}</label>}
        {sync.hears_copies && <label><span>Send there what I copy here, by itself<small>Texts, links and pictures. Never what password managers copy or what looks like a password.</small></span>{on("clips_out")}</label>}
        <div className="field column"><span>Marks<small>The same on both computers: then nobody is in between.</small></span><Marks device={device} sync={sync} /></div>
      </div>
      <footer>
        <button className={sure ? "danger first" : "first"} title="It is not let in any more. The files stay on both computers" onClick={() => (sure ? void attempt(() => ask("device_forget", { id: device.id })).then((ok) => ok && close()) : setSure(true))}>{sure ? "Forget it, the files stay" : "Forget this computer"}</button>
        <button onClick={close}>Cancel</button><button className="main" onClick={save}>Save</button>
      </footer>
    </Box>
  );
}

export function SyncBox({ sync, attempt, close }: Asked & { sync: Sync }) {
  const { name, port, find, up, down, minutes, quiet, inbox } = sync;
  const [w, setW] = useState<SyncWishes>({ name, port, find, up, down, minutes, quiet, inbox });
  const number = (key: "port" | "up" | "down" | "minutes" | "quiet", least: number, most: number) => <input type="number" min={least} max={most} value={w[key]} onChange={(e) => setW({ ...w, [key]: Math.min(most, Math.max(0, Math.floor(e.target.valueAsNumber || 0))) })} />;
  const save = async () => { if (await attempt(() => ask("sync_set", w))) close(); };
  return (
    <Box title="Settings of sync" close={close} roomy>
      <div className="choices">
        <label><span>Name of this computer<small>So the others call it.</small></span><input type="text" value={w.name} maxLength={60} onChange={(e) => setW({ ...w, name: e.target.value })} /></label>
        <div className="field"><span>Where files go that others send<small>{w.inbox || sync.inbox_now}</small></span><div className="actions">{w.inbox && <button type="button" className="quiet" onClick={() => setW({ ...w, inbox: "" })}>The usual one</button>}<button type="button" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) setW({ ...w, inbox: folder }); })}><FolderOpen size={16} />Choose</button></div></div>
        <label><span>Send at most, in MB a second<small>0 is as fast as it goes.</small></span>{number("up", 0, 100000)}</label>
        <label><span>Fetch at most, in MB a second</span>{number("down", 0, 100000)}</label>
        <label><span>Found by itself<small>Answers when a Kaeru in your network asks who is there. It says only its mark and its port. Switched off, the others need the address.</small></span><input type="checkbox" role="switch" checked={w.find} onChange={(e) => setW({ ...w, find: e.target.checked })} /></label>
        <label><span>Port</span>{number("port", 1024, 65535)}</label>
        <label><span>Look at every file each so many minutes<small>Changes are heard at once. This is for those that were not heard.</small></span>{number("minutes", 1, 10080)}</label>
        <label><span>Wait so many seconds after the last change of a file</span>{number("quiet", 1, 600)}</label>
      </div>
      <footer>
        <button className="first" onClick={() => void attempt(() => ask("sync_set", { on: false })).then((ok) => ok && close())}>Switch sync off</button>
        <button onClick={close}>Cancel</button><button className="main" onClick={save}>Save</button>
      </footer>
    </Box>
  );
}
