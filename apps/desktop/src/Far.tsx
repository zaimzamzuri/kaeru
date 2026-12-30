import { ArrowLeft, ChevronDown, ChevronRight, Cloud, FileKey, FolderOpen, HardDrive, LockKeyhole, LockKeyholeOpen, Pin, PinOff, Play, RotateCcw, Server, Settings2, ShieldCheck, Trash2, X } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import type { Try } from "./App";
import { Browser } from "./BackupPage";
import { Awake } from "./Backups";
import { ask, choose, showFile } from "./bridge";
import { Dates } from "./Dates";
import { farPart, farSays, files, lasts, leaf, long, percent, size, time, when } from "./format";
import { Frog } from "./Frog";
import { Folders, HowOften, tidy, WishList } from "./NewBackup";
import { Box } from "./SyncForms";
import type { Far, FarPlace, FarWishes } from "./types";

export const FAR_USUAL: FarWishes = { every: 1440, keep: { latest: 3, hours: 0, days: 30, weeks: 52, months: null }, leave_out: ["~$*", "*.tmp", "Thumbs.db"], limit: 0, online: false, metered: false, battery: true };
const KINDS: [FarPlace["kind"], string, typeof Cloud][] = [["ssh", "A server", Server], ["s3", "S3 storage", Cloud], ["folder", "A folder", HardDrive]];
const PLACES: { [K in FarPlace["kind"]]: Extract<FarPlace, { kind: K }> } = {
  ssh: { kind: "ssh", host: "", user: "", port: 0, folder: "", identity: "" },
  s3: { kind: "s3", endpoint: "", region: "", bucket: "", folder: "", key: "" },
  folder: { kind: "folder", path: "" },
};
const icon = (p: FarPlace) => KINDS.find(([k]) => k === p.kind)![2];

/** Everything about the place is there. */
const isWhole = (p: FarPlace, secret: string) => (p.kind === "folder" ? p.path !== "" : p.kind === "ssh" ? p.host !== "" && p.folder.trim() !== "" : p.endpoint.trim() !== "" && p.bucket.trim() !== "" && p.key.trim() !== "" && secret !== "");

type Where = { place: FarPlace; secret: string };
function PlaceForm({ value: { place, secret }, change, attempt, kept }: { value: Where; change: (w: Where) => void; attempt: Try; kept?: boolean }) {
  const set = (more: object) => change({ place: { ...place, ...more } as FarPlace, secret });
  const field = (name: string, title: string, hint: string, note = "") => (
    <label key={name}><span>{title}{note && <small>{note}</small>}</span><input type="text" spellCheck={false} autoComplete="off" placeholder={hint} value={String((place as unknown as Record<string, unknown>)[name] ?? "")} onChange={(e) => set({ [name]: e.target.value })} /></label>
  );
  return (
    <>
      <div className="choice" role="radiogroup" aria-label="What kind of place">{KINDS.map(([k, t, Icon]) => <button key={k} type="button" role="radio" aria-checked={place.kind === k} onClick={() => place.kind !== k && change({ place: PLACES[k], secret: "" })}><Icon size={16} />{t}</button>)}</div>
      {place.kind === "folder" && (
        <>
          <button type="button" className="target spaced" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) set({ path: folder }); })}><FolderOpen size={18} /><span>{place.path || "Choose a folder that is only for this"}</span></button>
          <p className="plan">Another disk that you keep elsewhere, or a folder in your network.</p>
        </>
      )}
      {place.kind === "ssh" && (
        <div className="choices">
          {field("host", "Server", "backup.example.com", "ssh has to reach it without a question, with a key.")}
          {field("user", "User", "The same as here")}
          <label><span>Port</span><input type="number" min={0} max={65535} placeholder="22" value={place.port || ""} onChange={(e) => set({ port: Math.min(65535, Math.max(0, Math.floor(e.target.valueAsNumber || 0))) })} /></label>
          {field("folder", "Folder there", "backup/my-computer", "Only for this backup. It begins in your own folder there, or with / at the very top.")}
          <div className="field"><span>Key file<small>{place.identity || "The one that ssh usually takes"}</small></span><div className="actions">{place.identity && <button type="button" onClick={() => set({ identity: "" })}>The usual one</button>}<button type="button" onClick={() => attempt(async () => { const [file] = await choose("files"); if (file) set({ identity: file }); })}>Choose</button></div></div>
        </div>
      )}
      {place.kind === "s3" && (
        <div className="choices">
          {field("endpoint", "Endpoint", "s3.eu-central-1.amazonaws.com", "Your provider says it. Any S3 storage works.")}
          {field("region", "Region", "eu-central-1", "Only if your provider has one.")}
          {field("bucket", "Bucket", "my-bucket")}
          {field("folder", "Folder in it", "my-computer")}
          {field("key", "Access key ID", "")}
          <label><span>Secret access key<small>Windows keeps it sealed for you. It is never shown again.</small></span><input type="password" autoComplete="off" placeholder={kept ? "The one from before" : ""} value={secret} onChange={(e) => change({ place, secret: e.target.value })} /></label>
        </div>
      )}
    </>
  );
}

type Answer = { files: number; bytes: number; ready: boolean; speed: number | null; time: number | null; online: number | null; problem: string | null };
/** How much there is, how fast it goes there, and so how many days the first one takes. */
function FarForecast({ sources, where, wishes, attempt }: { sources: string[]; where: Where; wishes: FarWishes; attempt: Try }) {
  const [e, setE] = useState<Answer | null>(null);
  const [asked, setAsked] = useState("");
  const args = { sources, ...where, wishes: tidy(wishes) };
  const key = JSON.stringify(args);
  const runs = asked === key && e !== null && !e.ready;
  useEffect(() => {
    if (!asked) return;
    const every = setInterval(() => void ask<Answer | null>("offsite_estimate_view").then((v) => { if (v) setE(v); if (!v || v.ready) clearInterval(every); }, () => {}), 300);
    return () => { clearInterval(every); void ask("offsite_estimate_stop").catch(() => {}); };
  }, [asked]);
  const go = () => attempt(async () => { setE(await ask<Answer>("offsite_estimate", args)); setAsked(key); });
  if (!e || asked !== key) return <button type="button" className="spaced" onClick={go}>How long will it take?</button>;
  if (e.problem) return <p className="plan wrong">{e.problem}</p>;
  return (
    <div className="forecast" aria-live="polite" data-over={!runs || undefined}>
      <div><b>{size(e.bytes)}</b><small>{files(e.files)}{runs && ", counts"}</small></div>
      <div><b>{e.speed ? `${size(e.speed)}/s` : "…"}</b><small>{e.speed ? "measured to this place" : "measures the way there"}</small></div>
      <div className="long-time"><b>{e.time != null ? lasts(e.time) : "…"}</b><small>for the first one. Later only what is new</small></div>
      {!runs && <p>You can switch off in between. It goes on from there.{(e.online ?? 0) > 0 && ` ${files(e.online!)} are only in the cloud and stay out.`}</p>}
    </div>
  );
}

const Secret = ({ title, note, value, change, focus }: { title: string; note?: ReactNode; value: string; change: (v: string) => void; focus?: boolean }) => (
  <label><span>{title}{note && <small>{note}</small>}</span><input type="password" autoComplete="off" autoFocus={focus} value={value} onChange={(e) => change(e.target.value)} /></label>
);

/** The part of "New backup" for a place far away. */
export function NewFar({ sources, attempt, close, started }: { sources: string[]; attempt: Try; close: () => void; started: (id: number) => void }) {
  const [where, setWhere] = useState<Where>({ place: PLACES.ssh, secret: "" });
  const [[one, two], setPassword] = useState(["", ""]);
  const [name, setName] = useState("");
  const [wishes, setWishes] = useState(FAR_USUAL);
  const [more, setMore] = useState(false);
  const [busy, setBusy] = useState(false);
  const whole = isWhole(where.place, where.secret);
  const go = async () => {
    setBusy(true);
    await attempt(async () => started((await ask<Far>("offsite_new", { name, sources, ...where, password: one, wishes: tidy(wishes) })).id));
    setBusy(false);
  };
  return (
    <>
      <h3>Where to</h3>
      <PlaceForm value={where} change={setWhere} attempt={attempt} />
      {whole && sources.length > 0 && <FarForecast sources={sources} where={where} wishes={wishes} attempt={attempt} />}
      <h3>Password</h3>
      <p className="notice warn">Without this password nobody can open the backup again. Not you, and not Kaeru. Write it down somewhere else than on this computer.</p>
      <div className="choices">
        <Secret title="New password" note="At least 8 letters. A few words are easy to keep in mind." value={one} change={(v) => setPassword([v, two])} />
        <Secret title="The same again" note={two && one !== two ? <span className="bad">These are two different ones.</span> : ""} value={two} change={(v) => setPassword([one, v])} />
      </div>
      <h3>And</h3>
      <div className="choices">
        <label><span>Name</span><input type="text" value={name} maxLength={80} placeholder={sources.length === 1 ? leaf(sources[0]) : "Backup of this computer"} onChange={(e) => setName(e.target.value)} /></label>
        <div className="field"><span>How often</span><HowOften value={wishes.every} change={(n) => setWishes({ ...wishes, every: n })} /></div>
      </div>
      <button type="button" className="quiet" aria-expanded={more} onClick={() => setMore(!more)}>{more ? <ChevronDown size={16} /> : <ChevronRight size={16} />}More</button>
      {more && <FarWishList wishes={wishes} change={setWishes} />}
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={busy || !whole || sources.length === 0 || one.length < 8 || one !== two} onClick={go}>{busy ? "Connects" : "Start the backup"}</button></footer>
    </>
  );
}

const FarWishList = ({ wishes, change }: { wishes: FarWishes; change: (w: FarWishes) => void }) => (
  <>
    <WishList wishes={wishes} change={(w) => change({ ...wishes, ...w })} mbit />
    <div className="choices">
      <label><span>Also where the connection is metered<small>Off: it waits while you are on mobile data. "Back up now" always goes.</small></span><input type="checkbox" role="switch" checked={wishes.metered} onChange={(e) => change({ ...wishes, metered: e.target.checked })} /></label>
      <label><span>Also while the computer runs on its battery</span><input type="checkbox" role="switch" checked={wishes.battery} onChange={(e) => change({ ...wishes, battery: e.target.checked })} /></label>
    </div>
  </>
);

/** One that is there already: from another computer, or from before this one was set up anew. */
export function OpenFar({ attempt, close, opened }: { attempt: Try; close: () => void; opened: (id: number) => void }) {
  const [where, setWhere] = useState<Where>({ place: PLACES.ssh, secret: "" });
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const go = async () => {
    setBusy(true);
    await attempt(async () => opened((await ask<Far>("offsite_open", { ...where, password })).id));
    setBusy(false);
  };
  return (
    <Box title="Open an offsite backup" close={close} roomy>
      <PlaceForm value={where} change={setWhere} attempt={attempt} />
      <div className="choices"><Secret title="Its password" note="Or its recovery key." value={password} change={setPassword} /></div>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={busy || !password || !isWhole(where.place, where.secret)} onClick={go}>{busy ? "Opens it" : "Open"}</button></footer>
    </Box>
  );
}

function FarRun({ far, attempt }: { far: Far; attempt: Try }) {
  if (far.work) return <button disabled={far.work.stopping} onClick={() => attempt(() => ask("offsite_stop", { id: far.id }))}><X size={16} />{far.work.stopping ? "Stops" : "Stop"}</button>;
  return far.sources.length > 0 && <button className="main" onClick={() => attempt(() => ask("offsite_now", { id: far.id }))}><Play size={16} />Back up now</button>;
}

function Progress({ far }: { far: Far }) {
  const w = far.work;
  if (!w) return null;
  const p = farPart(w);
  return (
    <>
      <div className="bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={p === null ? undefined : Math.floor(p * 100)} aria-label={far.name}><i style={{ width: `${(p ?? 0) * 100}%` }} /></div>
      <p className="now">
        <span>{p === null ? (w.files > 0 ? `${files(w.files)} looked at` : "") : `${percent(p)}, ${size(w.done)} of ${size(w.all)}${w.phase === "sending" ? `, ${size(w.sent)} sent` : ""}`}{w.name && p !== null && ` · ${leaf(w.name)}`}</span>
        <span>{w.speed > 0 && `${size(w.speed)}/s`}{w.left !== null && w.speed > 0 && `, ${time(w.left)} left`}</span>
      </p>
    </>
  );
}

const Facts = ({ far }: { far: Far }) => {
  const Icon = icon(far.place);
  return (
    <>
      <span><b>{far.sources.map((s) => s.name).join(", ") || [...new Set(far.dates[0]?.sources.map((s) => s.name))].join(", ") || "–"}</b><small>What</small></span>
      <span title={far.where}><b><Icon size={14} /> {far.where}</b><small>Where</small></span>
      <span><b>{far.dates.length.toLocaleString()}</b><small>{far.dates.length === 1 ? "date" : "dates"}</small></span>
      <span><b>{far.stored > 0 ? size(far.stored) : "–"}</b><small>there</small></span>
    </>
  );
};

export function FarCard({ far, attempt, open }: { far: Far; attempt: Try; open: () => void }) {
  const { mood, title, about } = farSays(far);
  return (
    <section className="card backup" data-mood={mood}>
      <header>
        <Frog mood={mood} grey={mood === "asleep"} width={52} />
        <div>
          <h2><button className="plain" onClick={open}>{far.name}<ChevronRight size={18} /></button></h2>
          <p><em>{title}</em>{about && ` · ${about}`}</p>
        </div>
        <div className="actions"><FarRun far={far} attempt={attempt} /></div>
      </header>
      <Progress far={far} />
      <button className="plain facts" onClick={open} aria-label={`Open ${far.name}`}><Facts far={far} /></button>
    </section>
  );
}

type Asked = { far: Far; attempt: Try; close: () => void };
type IfThere = "both" | "skip" | "replace";
const TAKEN: [IfThere, string][] = [["both", "Keep both"], ["skip", "Leave what is there"], ["replace", "Replace it with the old one"]];

function Restore({ far, date, paths, attempt, close }: Asked & { date: string; paths: string[] }) {
  const [back, setBack] = useState(false);
  const [target, setTarget] = useState<string | null>(null);
  const [how, setHow] = useState<IfThere>("both");
  /** When it was asked what would change. */
  const [looked, setLooked] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const args = { id: far.id, date, paths, ...(back ? { original: true } : { to: target }), if_there: how };
  const came = looked !== null && !far.work && far.came?.what === "plan" && far.came.at >= looked ? far.came : null;
  const plan = came?.done as { files: number; bytes: number; there: number; other: number; fetch: number } | undefined;
  const again = () => setLooked(null);
  const look = async () => { setBusy(true); await attempt(async () => { const began = Date.now(); await ask("offsite_restore", { ...args, look: true }); setLooked(began); }); setBusy(false); };
  const go = async () => { setBusy(true); if (await attempt(() => ask("offsite_restore", args))) close(); else setBusy(false); };
  return (
    <Box title={`Restore ${paths.length === 0 ? "everything" : paths.length === 1 ? leaf(paths[0]) : `${paths.length} things`}`} close={close}>
      <p className="plan">As it was on {long(far.dates.find((d) => d.date === date)!.at)}</p>
      <div className="choice" role="radiogroup" aria-label="Where to">
        <button role="radio" aria-checked={!back} onClick={() => (setBack(false), again())}>Into a folder</button>
        <button role="radio" aria-checked={back} onClick={() => (setBack(true), again())}>Where it was</button>
      </div>
      {!back && <button className="target spaced" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) (setTarget(folder), again()); })}><FolderOpen size={18} /><span>{target ?? "Choose a folder"}</span></button>}
      <div className="choices"><label><span>When another version is there</span><select value={how} onChange={(e) => (setHow(e.target.value as IfThere), again())}>{TAKEN.map(([v, t]) => <option key={v} value={v}>{t}</option>)}</select></label></div>
      <p className={came?.problem ? "plan wrong" : "plan"} aria-live="polite">
        {looked !== null && !came && "Looks what is there"}
        {came?.problem}
        {plan && `${files(plan.files)}, ${size(plan.bytes)}. ${plan.there > 0 ? `${files(plan.there)} ${plan.there === 1 ? "is" : "are"} there already. ` : ""}${plan.other > 0 ? `${files(plan.other)} ${plan.other === 1 ? "is" : "are"} there in another version. ` : "Nothing is replaced. "}${size(plan.fetch)} to fetch.`}
      </p>
      <footer>
        <button onClick={close}>Cancel</button>
        {plan ? <button className="main" disabled={busy} onClick={go}><RotateCcw size={16} />Restore</button> : <button className="main" disabled={busy || (looked !== null && !came) || (!back && !target)} onClick={look}>See what changes</button>}
      </footer>
    </Box>
  );
}

function RecoveryKey({ far, attempt, close }: Asked) {
  const [password, setPassword] = useState("");
  const [file, setFile] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const save = async () => {
    const [to] = await choose("folder");
    if (!to) return;
    setBusy(true);
    await attempt(async () => setFile((await ask<{ file: string }>("offsite_key", { id: far.id, password, to })).file));
    setBusy(false);
  };
  return (
    <Box title="Recovery key" close={close}>
      <p>It opens the backup when the password is forgotten. Print the file, or put it on a stick in a safe place, and do not leave it on this computer: whoever has it can read everything.</p>
      {file ? <p className="notice spaced line-up"><span>{file}</span><button onClick={() => attempt(() => showFile(file))}>Show it</button></p> : <div className="choices"><Secret focus title="Password of this backup" value={password} change={setPassword} /></div>}
      <footer>{file ? <button className="main" onClick={close}>Good</button> : <><button onClick={close}>Cancel</button><button className="main" disabled={busy || !password} onClick={() => attempt(save)}><FileKey size={16} />Save it as a file</button></>}</footer>
    </Box>
  );
}

function NewPassword({ far, attempt, close }: Asked) {
  const [old, setOld] = useState("");
  const [[one, two], setNew] = useState(["", ""]);
  const [busy, setBusy] = useState(false);
  const go = async () => { setBusy(true); if (await attempt(() => ask("offsite_password", { id: far.id, old, new: one }))) close(); else setBusy(false); };
  return (
    <Box title="Another password" close={close}>
      <div className="choices">
        <Secret focus title="The password of now" note="Or the recovery key." value={old} change={setOld} />
        <Secret title="New password" note="At least 8 letters." value={one} change={(v) => setNew([v, two])} />
        <Secret title="The same again" note={two && one !== two ? <span className="bad">These are two different ones.</span> : ""} value={two} change={(v) => setNew([one, v])} />
      </div>
      <p className="plan">The recovery key stays the same.</p>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={busy || !old || one.length < 8 || one !== two} onClick={go}>Change it</button></footer>
    </Box>
  );
}

/** The backup is somewhere else now, or its key for the storage is another one. */
function Moved({ far, attempt, close }: Asked) {
  const [where, setWhere] = useState<Where>({ place: far.place, secret: "" });
  const [busy, setBusy] = useState(false);
  const kept = where.secret === "" && where.place.kind === "s3" && far.place.kind === "s3";
  const go = async () => { setBusy(true); if (await attempt(() => ask("offsite_set", { id: far.id, place: where.place, ...(kept ? {} : { secret: where.secret }) }))) close(); else setBusy(false); };
  return (
    <Box title="Where it is" close={close} roomy>
      <PlaceForm value={where} change={setWhere} attempt={attempt} kept={far.place.kind === "s3"} />
      <p className="plan">Kaeru looks whether it is the same backup before it changes anything.</p>
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={busy || !isWhole(where.place, kept ? "kept" : where.secret)} onClick={go}>{busy ? "Looks" : "Save"}</button></footer>
    </Box>
  );
}

function Change({ far, attempt, close, gone, other }: Asked & { gone: () => void; other: (what: "password" | "moved") => void }) {
  const [name, setName] = useState(far.name);
  const [sources, setSources] = useState(far.sources.map((s) => s.path));
  const [wishes, setWishes] = useState(far.wishes);
  const [sure, setSure] = useState(false);
  const mine = far.sources.length > 0;
  const same = sources.join("\n") === far.sources.map((s) => s.path).join("\n");
  const save = () => attempt(async () => { await ask("offsite_set", { id: far.id, name, wishes: tidy(wishes), ...(same ? {} : { sources }) }); close(); });
  return (
    <Box title={far.name} close={close} roomy>
      <div className="choices">
        <label><span>Name</span><input type="text" value={name} maxLength={80} onChange={(e) => setName(e.target.value)} /></label>
        {mine && <div className="field"><span>How often</span><HowOften value={wishes.every} change={(n) => setWishes({ ...wishes, every: n })} /></div>}
        <div className="field"><span>Where it is<small>{far.where}</small></span><button onClick={() => other("moved")}>Change</button></div>
        <div className="field"><span>Password</span><button onClick={() => other("password")}>Change</button></div>
      </div>
      {mine && <><h3>What</h3><Folders paths={sources} change={setSources} attempt={attempt} /><FarWishList wishes={wishes} change={setWishes} /></>}
      <footer>
        <button className={sure ? "danger first" : "first"} title="Everything at the place stays there" onClick={() => (sure ? attempt(async () => { await ask("offsite_forget", { id: far.id }); gone(); }) : setSure(true))}>{sure ? "Forget it, its files stay there" : "Forget this backup"}</button>
        <button onClick={close}>Cancel</button><button className="main" disabled={mine && sources.length === 0} onClick={save}>Save</button>
      </footer>
    </Box>
  );
}

function GoOn({ far, attempt, close }: Asked) {
  const [sources, setSources] = useState(far.dates[0]?.sources.map((s) => s.path) ?? []);
  const [busy, setBusy] = useState(false);
  const go = async () => { setBusy(true); if (await attempt(() => ask("offsite_go_on", { id: far.id, sources }))) close(); else setBusy(false); };
  return (
    <Box title="Go on with it here" close={close} roomy>
      <p>From now on this computer makes new dates in this backup. What is there already is not sent again. The computer that made it before should not go on at the same time.</p>
      <h3>What</h3>
      <Folders paths={sources} change={setSources} attempt={attempt} />
      <footer><button onClick={close}>Cancel</button><button className="main" disabled={busy || sources.length === 0} onClick={go}>Go on</button></footer>
    </Box>
  );
}

/** How the last restore or check went. */
function Came({ far }: { far: Far }) {
  const c = far.came;
  if (!c || far.work || c.what === "plan" || c.what === "learn" && !c.problem) return null;
  const done = (c.done ?? {}) as { files?: number; bytes?: number; there?: number; skipped?: number; failed?: number; named?: [string, string][]; lost?: number };
  const bad = c.problem || (done.failed ?? 0) > 0 || (done.lost ?? 0) > 0;
  const title = c.stopped ? "Stopped" : c.problem ? { restore: "The restore did not get to its end", check: "The check did not get to its end", learn: "It could not go on here" }[c.what as "restore"] : c.what === "check" ? ((done.lost ?? 0) === 0 ? `Everything there is as it was written, ${size(done.bytes ?? 0)}` : `${done.lost} packs are missing or damaged`) : `${files(done.files ?? 0)} ${done.files === 1 ? "is" : "are"} back, ${size(done.bytes ?? 0)}`;
  const about = c.problem || (c.what === "check" ? ((done.lost ?? 0) > 0 ? "What is still on this computer goes again with the next backup." : "") : [done.there && `${files(done.there)} were there already`, done.skipped && `${files(done.skipped)} left as they are`, done.failed && `${files(done.failed)} failed`].filter(Boolean).join(", "));
  return (
    <section className="card check" data-mood={bad ? "asks" : c.stopped ? "asleep" : "happy"}>
      <header><Frog mood={bad ? "asks" : c.stopped ? "asleep" : "happy"} grey={c.stopped} width={44} /><div><h2>{title}</h2><p>{[about, when(c.at)].filter(Boolean).join(" · ")}</p></div></header>
      {(done.named?.length ?? 0) > 0 && <div className="group bad"><ul className="files">{done.named!.map(([path, why]) => <li key={path}><b>{path}</b><small>{why}</small></li>)}</ul></div>}
    </section>
  );
}

function Locked({ far, attempt }: { far: Far; attempt: Try }) {
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const open = async () => { setBusy(true); await attempt(() => ask("offsite_unlock", { id: far.id, password })); setBusy(false); setPassword(""); };
  return (
    <form className="card locked" onSubmit={(e) => { e.preventDefault(); void open(); }}>
      <LockKeyhole size={26} />
      <div><h2>It is sealed</h2><p>Its password opens it for you, for 15 minutes. This computer does not keep it.</p></div>
      <input type="password" autoComplete="off" aria-label="Password or recovery key" placeholder="Password or recovery key" value={password} onChange={(e) => setPassword(e.target.value)} />
      <button className="main" disabled={busy || !password}>{busy ? "Opens it" : "Open"}</button>
    </form>
  );
}

export function FarPage({ far, attempt, back }: { far: Far; attempt: Try; back: () => void }) {
  const [at, setAt] = useState<string | null>(null);
  const [asks, setAsks] = useState<"change" | "key" | "password" | "moved" | "go_on" | string[] | null>(null);
  const [sure, setSure] = useState<string | null>(null);
  const date = far.dates.find((d) => d.date === at) ?? far.dates[0];
  const { id } = far;
  const { mood, title, about } = farSays(far);
  const mine = far.sources.length > 0;
  const close = () => setAsks(null);
  return (
    <div className="page">
      <header className="top">
        <button className="icon" aria-label="Back to all backups" onClick={back}><ArrowLeft size={19} /></button>
        <h1>{far.name}</h1>
        <button onClick={() => setAsks("key")}><FileKey size={17} />Recovery key</button>
        <button onClick={() => setAsks("change")}><Settings2 size={17} />Change</button>
        <FarRun far={far} attempt={attempt} />
      </header>
      {far.next !== null && <Awake attempt={attempt} />}
      {!mine && !far.work && <div className="notice line-up"><span>This computer only looks into it. It can bring files back, and makes no new dates.</span><button onClick={() => (far.open === null ? void attempt(async () => { throw "Open it with its password first."; }) : setAsks("go_on"))}>Go on with it here</button></div>}
      <section className="card backup state" data-mood={mood}>
        <header>
          <Frog mood={mood} grey={mood === "asleep"} width={52} />
          <div><h2>{title}</h2><p>{about}</p></div>
          <div className="actions">{!far.work && mine && far.dates.length > 0 && <button className={sure === "check" ? "main" : ""} title="Reads everything at the place and compares it" onClick={() => (sure === "check" ? (setSure(null), attempt(() => ask("offsite_check", { id }))) : setSure("check"))}><ShieldCheck size={16} />{sure === "check" ? `It downloads ${size(far.stored)}. Go?` : "Check everything"}</button>}</div>
        </header>
        <Progress far={far} />
        <div className="facts"><Facts far={far} /></div>
        {far.last.missed.length > 0 && !far.work && <div className="group bad"><h4>Could not be read<span>{far.last.missed.length.toLocaleString()}</span></h4><ul className="files">{far.last.missed.map(([path, why]) => <li key={path}><b>{path}</b><small>{why}</small></li>)}</ul></div>}
      </section>
      <Came far={far} />
      {date && (
        <>
          <h3>Dates<span>{far.dates.length.toLocaleString()}</span></h3>
          <Dates dates={far.dates} chosen={date.date} choose={(d) => { setAt(d); setSure(null); }} />
          <div className="that">
            <div><b>{long(date.at)}</b><small>{files(date.files)}, {size(date.bytes)}{date.gone > 0 && `, ${files(date.gone)} deleted since the one before`}{date.older > 0 && `, ${files(date.older)} in an older version`}{date.missed > 0 && <span className="bad">, {files(date.missed)} not in it</span>}{date.broken && <span className="bad">, something of it is missing at the place</span>}</small></div>
            <div className="actions">
              <button aria-pressed={date.pinned} title="A pinned date stays until you remove it" onClick={() => attempt(() => ask("offsite_pin", { id, date: date.date, on: !date.pinned }))}>{date.pinned ? <PinOff size={16} /> : <Pin size={16} />}{date.pinned ? "Unpin" : "Pin"}</button>
              {mine && <button className={sure === date.date ? "danger" : ""} disabled={far.work !== null} onClick={() => (sure === date.date ? (setSure(null), attempt(() => ask("offsite_remove", { id, dates: [date.date] }))) : setSure(date.date))}><Trash2 size={16} />{sure === date.date ? "Really remove it?" : "Remove"}</button>}
              {far.open !== null && <button title="Forgets the key right now" onClick={() => attempt(() => ask("offsite_lock", { id }))}><LockKeyholeOpen size={16} />Lock</button>}
            </div>
          </div>
          {far.open === null ? <Locked far={far} attempt={attempt} /> : <Browser what="offsite_browse" id={id} date={date.date} restore={setAsks} />}
        </>
      )}
      {asks === "change" && <Change far={far} attempt={attempt} close={close} gone={back} other={setAsks} />}
      {asks === "key" && <RecoveryKey far={far} attempt={attempt} close={close} />}
      {asks === "password" && <NewPassword far={far} attempt={attempt} close={close} />}
      {asks === "moved" && <Moved far={far} attempt={attempt} close={close} />}
      {asks === "go_on" && <GoOn far={far} attempt={attempt} close={close} />}
      {Array.isArray(asks) && date && <Restore far={far} date={date.date} paths={asks} attempt={attempt} close={close} />}
    </div>
  );
}
