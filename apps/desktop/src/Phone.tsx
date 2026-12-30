import { FolderOpen, FolderPlus, History, QrCode, ShieldAlert, SlidersHorizontal, Smartphone, X } from "lucide-react";
import { type RefObject, useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { Awake } from "./Backups";
import { ask, choose, openFirewall } from "./bridge";
import { leaf, long } from "./format";
import { Frog } from "./Frog";
import { Box } from "./SyncForms";
import type { Backup, Guest, May, Phone, PhoneShare } from "./types";

type Asked = { attempt: Try; close: () => void };
const MAY: [May, string, string][] = [["look", "Look and fetch", "Nothing here is changed from the phone."], ["add", "Also bring files", "New files and folders can come. What is there stays as it is."], ["change", "Change everything", "Also rename, move, replace and remove."]];

const Rights = ({ value, change, label }: { value: May; change: (m: May) => void; label: string }) => (
  <select aria-label={label} value={value} onChange={(e) => change(e.target.value as May)}>{MAY.map(([m, t]) => <option key={m} value={m}>{t}</option>)}</select>
);

/** The picture for the camera. Always dark on light, because many cameras read nothing else. */
function Picture({ rows }: { rows: string[] }) {
  const n = rows.length + 8;
  const d = rows.flatMap((row, y) => [...row.matchAll(/1+/g)].map((m) => `M${m.index + 4} ${y + 4}h${m[0].length}v1h-${m[0].length}z`)).join("");
  return <svg className="qr" viewBox={`0 0 ${n} ${n}`} role="img" aria-label="Picture for the camera of the phone" shapeRendering="crispEdges"><rect width={n} height={n} fill="#fff" /><path d={d} fill="#111" /></svg>;
}

/** Shows a code until somebody has come in with it. */
function LetIn({ phone, attempt, close }: Asked & { phone: Phone }) {
  const before = useRef(phone.guests.map((g) => g.id));
  const came = phone.guests.find((g) => !before.current.includes(g.id));
  const [asked, setAsked] = useState(false);
  const show = () => attempt(() => ask("page_code")).then(() => setAsked(true));
  useEffect(() => {
    void show();
    return () => void ask("page_code_stop").catch(() => {});
  }, []);
  if (came)
    return (
      <Box title={`${came.name} is in`} close={close}>
        <div className="empty small"><Frog mood="happy" width={96} /><p>{phone.shared.length > 0 ? "It sees the folders that you share, and nothing else." : "It sees nothing yet: share a folder first."}</p></div>
        <footer><button className="main" onClick={close}>Good</button></footer>
      </Box>
    );
  const left = phone.code_seconds ?? 0;
  return (
    <Box title="Let a device in" close={close} roomy>
      <div className="let-in">
        {phone.picture ? <Picture rows={phone.picture} /> : <div className="qr none"><Frog mood="asleep" grey width={84} />{asked && <button className="main" onClick={show}>Show a new one</button>}</div>}
        <ol>
          <li><b>Point the camera of the phone at the picture</b><small>The phone has to be in the same network as this computer.</small></li>
          <li><b>The browser warns once. Go on anyway</b><small>Nobody gives out certificates for computers at home, so Kaeru made its own. What you send is sealed all the same.</small></li>
          <li><b>Done</b><small>The phone stays let in until you remove it here{phone.days > 0 && `, or until it was away for ${phone.days} days`}.</small></li>
        </ol>
      </div>
      {phone.code && <p className="plan">Without a camera: open <b className="mono">{phone.addresses[0]}</b> and type <b className="mono">{phone.code}</b>. It works once, for {Math.floor(left / 60)}:{String(left % 60).padStart(2, "0")} more.</p>}
      {phone.fingerprint && <details><summary>Whoever wants to be sure compares the certificate</summary><p className="mono print">{phone.fingerprint}</p><small>The browser shows it as SHA-256, under the details of its warning.</small></details>}
    </Box>
  );
}

function NewShare({ path: first, phone, backups, attempt, close }: Asked & { path: string | null; phone: Phone; backups: Backup[] }) {
  const [path, setPath] = useState(first);
  const [backup, setBackup] = useState<number | null>(null);
  const [name, setName] = useState("");
  const [may, setMay] = useState<May>("look");
  const open = backups.filter((b) => !phone.shared.some((s) => s.backup === b.id));
  const go = async () => {
    if (await attempt(() => ask("page_share", { ...(backup !== null ? { backup } : { path, may }), ...(name.trim() ? { name: name.trim() } : {}) }))) close();
  };
  const chosen = backups.find((b) => b.id === backup);
  return (
    <Box title="Share with your devices" close={close} roomy>
      <button className="target" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) { setPath(folder); setBackup(null); } })}><FolderOpen size={18} /><span>{chosen ? "Choose a folder instead" : path ?? "Choose a folder"}</span></button>
      {open.length > 0 && (
        <>
          <h3>Or a backup, only to look at and to fetch from</h3>
          <div className="choice wraps" role="radiogroup" aria-label="Backup">{open.map((b) => <button key={b.id} role="radio" aria-checked={backup === b.id} onClick={() => setBackup(backup === b.id ? null : b.id)}><History size={16} />{b.name}</button>)}</div>
        </>
      )}
      <div className="choices">
        <label><span>Name<small>So the phone shows it.</small></span><input type="text" value={name} maxLength={60} placeholder={chosen?.name ?? (path ? leaf(path) : "")} onChange={(e) => setName(e.target.value)} /></label>
        {!chosen && <label><span>What devices may do<small>{MAY.find(([m]) => m === may)![2]}</small></span><Rights label="What devices may do" value={may} change={setMay} /></label>}
      </div>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={!path && backup === null} onClick={go}>Share</button></footer>
    </Box>
  );
}

function PageBox({ phone, attempt, close }: Asked & { phone: Phone }) {
  const [days, setDays] = useState(phone.days);
  const [port, setPort] = useState(phone.port);
  const save = async () => { if (await attempt(() => ask("page_set", { days, port }))) close(); };
  return (
    <Box title="Settings of the page" close={close} roomy>
      <div className="choices">
        <label><span>Forget a device after so many days<small>If it was not here for so long. 0 is never.</small></span><input type="number" min={0} max={3650} value={days} onChange={(e) => setDays(Math.min(3650, Math.max(0, Math.floor(e.target.valueAsNumber || 0))))} /></label>
        <label><span>Port<small>The address of the page ends with it.</small></span><input type="number" min={1024} max={65535} value={port} onChange={(e) => setPort(Math.min(65535, Math.max(0, Math.floor(e.target.valueAsNumber || 0))))} /></label>
      </div>
      <footer>
        <button className="first" onClick={() => void attempt(() => ask("page_set", { on: false })).then((ok) => ok && close())}>Switch the page off</button>
        <button onClick={close}>Cancel</button><button className="main" onClick={save}>Save</button>
      </footer>
    </Box>
  );
}

function Device({ guest, attempt }: { guest: Guest; attempt: Try }) {
  const [sure, setSure] = useState(false);
  return (
    <div className="row">
      <Smartphone size={20} data-here={guest.here || undefined} />
      <div className="plain"><b>{guest.name}</b><small>{guest.here ? <em>Here now</em> : `Last here ${long(guest.seen)}`}</small></div>
      {sure ? <button className="danger" onClick={() => attempt(() => ask("page_guest_forget", { id: guest.id }))}>It is not let in any more</button> : <Rights label={`What ${guest.name} may do at most`} value={guest.may} change={(may) => attempt(() => ask("page_guest_set", { id: guest.id, may }))} />}
      <button className="icon" title={sure ? "Keep it" : "Remove"} aria-label={`${sure ? "Keep" : "Remove"} ${guest.name}`} onClick={() => setSure(!sure)}><X size={17} /></button>
    </div>
  );
}

function Shared({ share, attempt }: { share: PhoneShare; attempt: Try }) {
  const Icon = share.backup !== null ? History : FolderOpen;
  return (
    <div className="row">
      <Icon size={20} />
      <div className="plain"><b>{share.name}</b><small>{share.backup !== null ? "Backup, only to look at and to fetch from" : share.there ? share.path : `${share.path} is not there right now`}</small></div>
      {share.backup === null && <Rights label={`What devices may do in ${share.name}`} value={share.may} change={(may) => attempt(() => ask("page_share_set", { id: share.id, may }))} />}
      <button className="icon" title="Stop sharing. The files stay" aria-label={`Stop sharing ${share.name}`} onClick={() => attempt(() => ask("page_unshare", { id: share.id }))}><X size={17} /></button>
    </div>
  );
}

type Asks = { what: "in" | "page" } | { what: "new"; path: string | null };
type Props = { phone: Phone; backups: Backup[]; attempt: Try; drop: RefObject<((paths: string[]) => void) | null> };

export function PhonePage({ phone, backups, attempt, drop }: Props) {
  const [asks, setAsks] = useState<Asks | null>(null);
  const close = () => setAsks(null);
  useEffect(() => {
    drop.current = ([path]) => void (phone.on && path && setAsks({ what: "new", path }));
    return () => void (drop.current = null);
  }, [drop, phone.on]);
  return (
    <div className="page">
      <header className="top">
        <h1>Phone</h1>
        {phone.on && <button className="icon" title="Settings of the page" aria-label="Settings of the page" onClick={() => setAsks({ what: "page" })}><SlidersHorizontal size={17} /></button>}
        {phone.on && <button onClick={() => setAsks({ what: "new", path: null })}><FolderPlus size={17} />Share a folder</button>}
        {phone.on && <button className="main" onClick={() => setAsks({ what: "in" })}><QrCode size={17} />Let a device in</button>}
      </header>
      {!phone.on ? (
        <div className="empty">
          <div className="three"><Smartphone size={64} strokeWidth={1.4} /><Frog mood="happy" width={132} /><FolderOpen size={64} strokeWidth={1.4} /></div>
          <h2>{phone.shared.length > 0 ? "The page is switched off" : "Your folders on your phone"}</h2>
          <p>No app and no account: the phone opens a page of this computer in its browser, only in your own network and sealed. It sees the folders you choose, and only after you let it in.</p>
          <button className="main" onClick={() => attempt(() => ask("page_set", { on: true }))}>Switch on</button>
        </div>
      ) : (
        <>
          {phone.why && <p className="notice bad" role="alert">{phone.why}</p>}
          {phone.wall && !phone.wall.open && (
            <section className="card wall" role="alert">
              <ShieldAlert size={26} />
              <div><h2>The firewall of Windows keeps phones out</h2><p>Allow kaeru-service there{phone.wall.public ? ", also for public networks: Windows takes the network you are in for one. Or first set your network at home to private in the settings of Windows" : " for private networks"}. Kaeru never changes this by itself.</p></div>
              <button className="main" onClick={() => attempt(openFirewall)}>Open the firewall</button>
            </section>
          )}
          {phone.listening && <p className="where"><Smartphone size={18} />{phone.addresses.length > 0 ? <>This computer is at <b className="mono">{phone.addresses.join(" or ")}</b></> : "This computer is in no network right now."}</p>}
          {phone.guests.length > 0 && <Awake attempt={attempt} what="Phones reach this computer" />}
          <h3>Devices<span>{phone.guests.length || ""}</span></h3>
          {phone.guests.length > 0 ? <div className="card rows">{phone.guests.map((g) => <Device key={g.id} guest={g} attempt={attempt} />)}</div>
            : <button className="empty drop" onClick={() => setAsks({ what: "in" })}><h2>Let your phone in</h2><p>Point its camera at a picture. It takes a few seconds, and only once.</p></button>}
          <h3>What they see<span>{phone.shared.length || ""}</span></h3>
          {phone.shared.length > 0 ? <div className="card rows">{phone.shared.map((s) => <Shared key={s.id} share={s} attempt={attempt} />)}</div>
            : <button className="empty drop" onClick={() => setAsks({ what: "new", path: null })}><h2>Drop a folder here to share it</h2><p>Nothing is shared until you say so.</p></button>}
        </>
      )}
      {asks?.what === "in" && <LetIn phone={phone} attempt={attempt} close={close} />}
      {asks?.what === "page" && <PageBox phone={phone} attempt={attempt} close={close} />}
      {asks?.what === "new" && <NewShare path={asks.path} phone={phone} backups={backups} attempt={attempt} close={close} />}
    </div>
  );
}
