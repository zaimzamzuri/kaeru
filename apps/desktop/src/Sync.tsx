import { ChevronDown, ChevronRight, FolderOpen, FolderPlus, History, Pause, Play, Plus, RotateCcw, Send as Plane, Settings2, SlidersHorizontal } from "lucide-react";
import { type RefObject, useEffect, useState } from "react";
import type { Try } from "./App";
import { Awake } from "./Backups";
import { ask, openFolder } from "./bridge";
import { deviceSays, files, lasts, percent, sharePart, shareSays, size, time } from "./format";
import { Frog } from "./Frog";
import { Connect, DeviceBox, NewShare, ShareBox, SyncBox, Take } from "./SyncForms";
import { Dropped, Parcels, SendBox } from "./Send";
import type { Device, Offer, Share, Sync } from "./types";

/** This computer in the middle of the pond, and the others around it. What travels is seen between them. */
function Pads({ sync, open, connect }: { sync: Sync; open: (d: Device) => void; connect: () => void }) {
  const all = sync.devices;
  const n = all.length;
  const flows = (d: Device, what: "get" | "send") =>
    sync.shares.some((s) => s.state === "busy" && s.started && (what === "get" ? s.down > 0 && s.get.files > 0 : s.up > 0 && s.partners.some((p) => p.id === d.id && p.needs.files > 0)) && s.partners.some((p) => p.id === d.id && p.connected));
  const at = (i: number) => ({ x: n === 1 ? 78 : ((i + 0.5) / n) * 100, y: n === 1 ? 50 : 30 + (n > 2 && i % 2 === 1 ? 10 : 0) });
  const me = { x: n === 1 ? 22 : 50, y: n < 2 ? 50 : 78 };
  const busy = sync.shares.some((s) => s.state === "busy" || s.state === "looking");
  const fine = sync.shares.length > 0 && sync.shares.every((s) => s.state === "same");
  return (
    <div className="lake pads" data-many={n > 1 || undefined}>
      <div style={{ minWidth: n * 132 }}>
        <svg className="lines" aria-hidden="true">
          {all.map((d, i) => {
            const { x, y } = at(i);
            const line = { x1: `${me.x}%`, y1: `${me.y + 6}%`, x2: `${x}%`, y2: `${y + 6}%` };
            return <g key={d.id} data-on={d.connected || undefined}><line {...line} />{flows(d, "send") && <line {...line} className="goes" />}{flows(d, "get") && <line {...line} className="comes" />}</g>;
          })}
        </svg>
        <div className="one" style={{ left: `${n === 0 ? 50 : me.x}%`, top: `${me.y}%` }}>
          <Frog mood={busy ? "awake" : fine ? "happy" : "awake"} width={62} />
          <svg viewBox="0 0 40 14" className="pad"><ellipse cx="20" cy="7.5" rx="19.5" ry="6" /><path d="M21 7.2 27-1h9z" /></svg>
          <b>{sync.name}</b><span>This computer</span>
        </div>
        {all.map((d, i) => (
          <button key={d.id} className="one" data-on={d.connected || undefined} style={{ left: `${at(i).x}%`, top: `${at(i).y}%` }} onClick={() => open(d)} aria-label={`${d.name}, ${deviceSays(d)}. Change`}>
            <Frog mood={d.connected ? "awake" : "asleep"} grey={!d.connected} width={48} />
            <svg viewBox="0 0 40 14" className="pad"><ellipse cx="20" cy="7.5" rx="19.5" ry="6" /><path d="M21 7.2 27-1h9z" /></svg>
            <b>{d.name}</b><span>{deviceSays(d)}</span>
          </button>
        ))}
        {n === 0 && <button className="main first-one" onClick={connect}><Plus size={17} />Connect another computer</button>}
      </div>
    </div>
  );
}

/** How much, how fast and how long, before anything is copied. */
function Before({ share, devices }: { share: Share; devices: Device[] }) {
  const { get, send } = share;
  const speed = Math.max(0, ...devices.filter((d) => d.connected && share.partners.some((p) => p.id === d.id)).map((d) => d.speed));
  const none = get.files === 0 && send.files === 0;
  const lone = (what: string, c: { files: number; bytes: number }) => <div><b>{size(c.bytes)}</b><small>{files(c.files)} {what}</small></div>;
  return (
    <div className="forecast" data-over>
      {lone("come here", get)}
      {lone("go to the others", send)}
      <div className="long-time"><b>{none ? "No time at all" : share.left_ms !== null ? lasts(share.left_ms) : "…"}</b><small>{none ? "every file is the same already" : speed > 0 ? `the line was tried: ${size(speed)}/s` : "the line is being tried"}</small></div>
      <p>
        {share.conflicts > 0 && <strong>{files(share.conflicts)} {share.conflicts === 1 ? "is" : "are"} different on both sides. The newer one stays, and the other one is kept beside it. </strong>}
        {share.old > 0 && `${files(share.old)} here ${share.old === 1 ? "is" : "are"} replaced or removed, and kept as old versions. `}
        {share.conflicts === 0 && share.old === 0 && "Nothing that is there now is replaced. "}
        {share.small > 0 && `${files(share.small)} only ${share.small === 1 ? "gets" : "get"} another name or time. `}
      </p>
    </div>
  );
}

function Problems({ share, attempt }: { share: Share; attempt: Try }) {
  const [all, setAll] = useState<{ path: string; why: string }[]>([]);
  useEffect(() => void attempt(async () => setAll(await ask("share_problems", { id: share.id }))), [attempt, share.id, share.problems]);
  return <div className="group bad"><ul className="files">{all.map((p) => <li key={p.path}><b>{p.path}</b><small>{p.why}</small></li>)}</ul></div>;
}

const WAYS = { both: "Both ways", send: "Only from here to the others", take: "Only from the others to here" };

function One({ share, devices, attempt, change }: { share: Share; devices: Device[]; attempt: Try; change: () => void }) {
  const [seen, setSeen] = useState(false);
  const { mood, title, about } = shareSays(share);
  const p = sharePart(share);
  const { id } = share;
  const pause = (paused: boolean) => () => attempt(() => ask("share_set", { id, paused }));
  const names = share.partners.map((o) => o.name).join(", ");
  return (
    <section className="card backup share" data-mood={mood}>
      <header>
        <Frog mood={mood} grey={mood === "asleep"} width={52} />
        <div><h2>{share.label}</h2><p><em>{title}</em>{about && ` · ${about}`}</p></div>
        <div className="actions">
          {share.state === "ready" ? <button className="main" onClick={() => attempt(() => ask("share_start", { id }))}><Play size={16} />Start</button>
            : share.state === "paused" ? <button className="main" onClick={pause(false)}><Play size={16} />Go on</button>
            : share.state !== "off" && share.state !== "missing" && <button onClick={pause(true)}><Pause size={16} />Pause</button>}
          {share.state !== "missing" && <button className="icon" title="Open the folder" aria-label={`Open ${share.label}`} onClick={() => attempt(() => openFolder(share.path))}><FolderOpen size={17} /></button>}
          {share.kept && <button className="icon" title="Old versions" aria-label={`Old versions of ${share.label}`} onClick={() => attempt(() => openFolder(share.kept))}><History size={17} /></button>}
          <button className="icon" title="Change" aria-label={`Change ${share.label}`} onClick={change}><Settings2 size={17} /></button>
        </div>
      </header>
      {share.state === "ready" && <Before share={share} devices={devices} />}
      {p !== null && (
        <>
          <div className="bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.floor(p * 100)} aria-label={share.label}><i style={{ width: `${p * 100}%` }} /></div>
          <p className="now">
            <span>{percent(p)}{share.state === "busy" && [share.get.files > 0 && `, ${size(share.get.bytes)} still to come`, share.send.files > 0 && `, ${size(share.send.bytes)} still to send`].filter(Boolean).join("")}</span>
            <span>{[share.down > 0 && `${size(share.down)}/s in`, share.up > 0 && `${size(share.up)}/s out`, share.state === "busy" && share.left_ms !== null && share.left_ms >= 1000 && `${time(share.left_ms)} left`].filter(Boolean).join(", ")}</span>
          </p>
          {share.now && <p className="now"><span>{share.now}</span></p>}
        </>
      )}
      <div className="facts">
        <span title={share.path}><b>{share.path}</b><small>{WAYS[share.way]}</small></span>
        <span title={names}><b>{names || "–"}</b><small>with</small></span>
        <span><b>{size(share.here.bytes)}</b><small>{files(share.here.files)}</small></span>
      </div>
      {share.deaf && <p className="now"><span>Changes here are seen every 10 minutes: {share.deaf}</span></p>}
      {share.problems > 0 && <button className="quiet" aria-expanded={seen} onClick={() => setSeen(!seen)}>{seen ? <ChevronDown size={16} /> : <ChevronRight size={16} />}{files(share.problems)} not in step</button>}
      {seen && share.problems > 0 && (
        <>
          <Problems share={share} attempt={attempt} />
          <button onClick={() => attempt(() => ask("share_look", { id }))}><RotateCcw size={16} />Look again</button>
        </>
      )}
    </section>
  );
}

type Asks = { what: "connect" | "sync" } | { what: "new"; path: string | null } | { what: "send" | "dropped"; paths: string[] } | { what: "take"; offer: Offer } | { what: "share" | "device"; id: number };
type Props = { sync: Sync; attempt: Try; drop: RefObject<((paths: string[]) => void) | null> };

export function SyncPage({ sync, attempt, drop }: Props) {
  const [asks, setAsks] = useState<Asks | null>(null);
  const close = () => setAsks(null);
  const can = sync.on && sync.devices.length > 0;
  useEffect(() => {
    drop.current = (paths) => void (can && paths.length > 0 && setAsks({ what: paths.length > 1 ? "send" : "dropped", paths }));
    return () => void (drop.current = null);
  }, [drop, can]);
  const share = asks?.what === "share" ? sync.shares.find((s) => s.id === asks.id) : undefined;
  const device = asks?.what === "device" ? sync.devices.find((d) => d.id === asks.id) : undefined;
  const turnOn = () => attempt(() => ask("sync_set", { on: true }));
  return (
    <div className="page">
      <header className="top">
        <h1>Sync</h1>
        {sync.on && <button className="icon" title="Settings of sync" aria-label="Settings of sync" onClick={() => setAsks({ what: "sync" })}><SlidersHorizontal size={17} /></button>}
        {sync.on && <button onClick={() => setAsks({ what: "connect" })}><Plus size={17} />Connect a computer</button>}
        {can && <button onClick={() => setAsks({ what: "send", paths: [] })}><Plane size={17} />Send</button>}
        {can && <button className="main" onClick={() => setAsks({ what: "new", path: null })}><FolderPlus size={17} />Share a folder</button>}
      </header>
      {!sync.on ? (
        <div className="empty">
          <div className="three"><Frog mood="asleep" grey width={72} /><Frog mood="happy" width={132} /><Frog mood="asleep" grey width={72} /></div>
          <h2>{sync.shares.length > 0 ? "Sync is switched off" : "The same folder on all your computers"}</h2>
          <p>They talk straight to each other in your own network, sealed. No account, no server, no cloud. Windows asks once whether Kaeru may be reached there: allow it for private networks.</p>
          <button className="main" onClick={turnOn}>Switch on</button>
        </div>
      ) : (
        <>
          {sync.why && <p className="notice bad" role="alert">{sync.why}</p>}
          <Pads sync={sync} open={(d) => setAsks({ what: "device", id: d.id })} connect={() => setAsks({ what: "connect" })} />
          {sync.shares.length > 0 && <Awake attempt={attempt} what="Folders are kept the same" />}
          <Parcels sync={sync} attempt={attempt} />
          {sync.offers.map((o) => (
            <section key={`${o.device} ${o.folder}`} className="card backup offer" data-mood="awake">
              <header>
                <Frog mood="happy" width={52} />
                <div><h2>{o.name} shares {o.label}</h2><p>{files(o.files)}, {size(o.bytes)}{o.known && ". You have this folder already, with others"}</p></div>
                <div className="actions">
                  <button onClick={() => attempt(() => ask("share_refuse", { device: o.device, folder: o.folder }))}>No, thanks</button>
                  <button className="main" onClick={() => (o.known ? attempt(() => ask("share_take", { device: o.device, folder: o.folder })) : setAsks({ what: "take", offer: o }))}>Take it</button>
                </div>
              </header>
            </section>
          ))}
          {can && sync.shares.length === 0 && sync.offers.length === 0 && (
            <button className="empty drop" onClick={() => setAsks({ what: "new", path: null })}>
              <h2>Drop something here to send or share it</h2>
              <p>Send it once, or keep a folder the same on all of them.</p>
            </button>
          )}
          {sync.shares.map((s) => <One key={s.id} share={s} devices={sync.devices} attempt={attempt} change={() => setAsks({ what: "share", id: s.id })} />)}
        </>
      )}
      {asks?.what === "connect" && <Connect sync={sync} attempt={attempt} close={close} />}
      {asks?.what === "sync" && <SyncBox sync={sync} attempt={attempt} close={close} />}
      {asks?.what === "new" && <NewShare path={asks.path} sync={sync} attempt={attempt} close={close} />}
      {asks?.what === "send" && <SendBox sources={asks.paths} sync={sync} attempt={attempt} close={close} />}
      {asks?.what === "dropped" && <Dropped paths={asks.paths} send={() => setAsks({ what: "send", paths: asks.paths })} share={() => setAsks({ what: "new", path: asks.paths[0] })} close={close} />}
      {asks?.what === "take" && <Take offer={asks.offer} attempt={attempt} close={close} />}
      {share && <ShareBox key={share.id} share={share} sync={sync} attempt={attempt} close={close} />}
      {device && <DeviceBox key={device.id} device={device} sync={sync} attempt={attempt} close={close} />}
    </div>
  );
}
