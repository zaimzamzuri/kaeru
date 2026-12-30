import { ArrowLeftRight, ClipboardList, History, LockKeyhole, MonitorSmartphone, Settings as Gear, ShieldCheck, Smartphone, Wrench } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { AgentAsks } from "./Agents";
import { BackupPage } from "./BackupPage";
import { Backups } from "./Backups";
import { ask, firstPage, hear, system } from "./bridge";
import { Checks } from "./Check";
import { Clipboard } from "./Clipboard";
import { Detail } from "./Detail";
import { FarPage } from "./Far";
import { backupSays, farSays, isAtWork, needsYou, shareSays } from "./format";
import { Frog } from "./Frog";
import { NewBackup } from "./NewBackup";
import { NewCopy, type Wish } from "./NewCopy";
import { Settings } from "./Settings";
import { PhonePage } from "./Phone";
import { SyncPage } from "./Sync";
import { type Tool, Tools } from "./Tools";
import { Transfers } from "./Transfers";
import type { Agents, Backup, Check, Far, Job, Phone, Settings as Wishes, Sync, Vault, Who } from "./types";
import { Vaults } from "./Vault";

type Name = "transfers" | "backups" | "sync" | "phone" | "vault" | "check" | "clipboard" | "tools" | "settings";
export type Page = { name: Name; vault?: string } | { name: "job" | "backup" | "far"; id: number };
const PAGES = [["transfers", "Transfers", ArrowLeftRight], ["backups", "Backups", History], ["sync", "Sync", MonitorSmartphone], ["phone", "Phone", Smartphone], ["vault", "Vault", LockKeyhole], ["check", "Check", ShieldCheck], ["clipboard", "Clipboard", ClipboardList], ["tools", "Tools", Wrench], ["settings", "Settings", Gear]] as const;
/** Runs something the user asked for, and says so if it does not work. */
export type Try = (work: () => Promise<unknown>) => Promise<boolean>;

export function App() {
  const [jobs, setJobs] = useState<Map<number, Job> | null>(null);
  const [checks, setChecks] = useState<Map<number, Check>>(new Map());
  const [backups, setBackups] = useState<Map<number, Backup>>(new Map());
  /** The backups far away. */
  const [fars, setFars] = useState<Map<number, Far>>(new Map());
  const [vaults, setVaults] = useState<Vault[]>([]);
  const [agents, setAgents] = useState<Agents | null>(null);
  const [sync, setSync] = useState<Sync | null>(null);
  const [phone, setPhone] = useState<Phone | null>(null);
  /** The folders of a backup that somebody is about to make. */
  const [fresh, setFresh] = useState<string[] | null>(null);
  const [who, setWho] = useState<Who | null>(null);
  const [tool, setTool] = useState<Tool>("in_use");
  const [settings, setSettings] = useState<Wishes | null>(null);
  /** Why the keys for the clipboard do not work, if they do not. */
  const [keysWrong, setKeysWrong] = useState<string | null>(null);
  const [page, setPage] = useState<Page>({ name: "transfers" });
  const [wish, setWish] = useState<Wish | null>(null);
  const [over, setOver] = useState(false);
  const [away, setAway] = useState<string | null>(null);
  const [wrong, setWrong] = useState<string | null>(null);
  const said = useRef(0);
  /** A page that wants dropped files for itself. */
  const drop = useRef<((paths: string[]) => void) | null>(null);
  /** Folders that are dropped on these pages are backed up. */
  const shelves = useRef(false);

  const attempt: Try = useCallback(async (work) => {
    try {
      await work();
      return true;
    } catch (e) {
      setWrong(e instanceof Error ? e.message : String(e));
      clearTimeout(said.current);
      said.current = window.setTimeout(() => setWrong(null), 9_000);
      return false;
    }
  }, []);

  const load = useCallback(async () => {
    try {
      const [all, saved, seen, who, wishes, here, others, page, away, locked, helpers] = await Promise.all([ask<Job[]>("jobs"), ask<Backup[]>("backups"), ask<Check[]>("checks"), ask<Who | null>("who_view"), ask<Wishes>("settings"), system(), ask<Sync>("sync_view"), ask<Phone>("page_view"), ask<Far[]>("offsite"), ask<Vault[]>("vault"), ask<Agents>("agents")]);
      setJobs(new Map(all.map((j) => [j.id, j])));
      setBackups(new Map(saved.map((b) => [b.id, b])));
      setChecks(new Map(seen.map((c) => [c.id, c])));
      setWho(who);
      setSync(others);
      setPhone(page);
      setFars(new Map(away.map((f) => [f.id, f])));
      setVaults(locked);
      setAgents(helpers);
      setSettings(wishes);
      setKeysWrong(here.keys_wrong);
      setAway(null);
    } catch (e) {
      setAway(String(e));
    }
  }, []);

  useEffect(() => {
    let leave = () => {};
    let gone = false;
    const show = (page: string | null) => {
      if (page === "tools") setTool("in_use");
      if (PAGES.some(([name]) => name === page)) setPage({ name: page as Name });
    };
    void firstPage().then(show, () => {});
    void hear((e) => {
      if (e.event === "job") setJobs((all) => new Map(all).set(e.job.id, e.job));
      else if (e.event === "gone") setJobs((all) => new Map([...(all ?? [])].filter(([id]) => id !== e.id)));
      else if (e.event === "backup") setBackups((all) => new Map(all).set(e.backup.id, e.backup));
      else if (e.event === "backup_gone") setBackups((all) => new Map([...all].filter(([id]) => id !== e.id)));
      else if (e.event === "offsite") setFars((all) => { const next = new Map(all); if (e.backup) next.set(e.backup.id, e.backup); else next.delete(e.gone!); return next; });
      else if (e.event === "vault") setVaults((all) => { const { vault, gone } = e; return !vault ? all.filter((v) => v.id !== gone) : all.some((v) => v.id === vault.id) ? all.map((v) => (v.id === vault.id ? vault : v)) : [...all, vault]; });
      else if (e.event === "agents") setAgents(e.agents);
      else if (e.event === "sync") setSync(e.sync);
      else if (e.event === "page") setPhone(e.page);
      else if (e.event === "check") setChecks((all) => new Map(all).set(e.check.id, e.check));
      else if (e.event === "check_gone") setChecks((all) => new Map([...all].filter(([id]) => id !== e.id)));
      else if (e.event === "who") setWho((w) => (w && w.id > e.who.id ? w : e.who));
      else if (e.event === "show") show(e.page);
      else if (e.event === "settings") setSettings(e.settings);
      else if (e.event === "keys") setKeysWrong(e.wrong);
      else if (e.event === "afresh") void load();
      else if (e.event === "link") e.up ? void load() : setAway(e.why ?? "Kaeru's service has ended.");
      else if (e.event === "over") setOver(e.on);
      else if (e.event === "drop") {
        setOver(false);
        if (drop.current) drop.current(e.paths);
        else if (shelves.current) setFresh((f) => [...new Set([...(f ?? []), ...e.paths])]);
        else setWish((w) => ({ sources: [...new Set([...(w?.sources ?? []), ...e.paths])], target: w?.target ?? null, work: w?.work ?? "copy", saved: w?.saved }));
      }
    }).then((stop) => {
      if (gone) stop();
      else leave = stop;
      void load();
    });
    return () => {
      gone = true;
      leave();
    };
  }, [load]);

  const theme = settings?.theme ?? "system";
  useEffect(() => void (document.documentElement.dataset.theme = theme), [theme]);

  const all = [...(jobs?.values() ?? [])];
  const job = page.name === "job" ? jobs?.get(page.id) : undefined;
  const copies = all.filter((j) => j.work !== "backup");
  const shelf = [...backups.values()].toSorted((a, b) => a.name.localeCompare(b.name));
  const backup = page.name === "backup" ? backups.get(page.id) : undefined;
  const jobOf = (b: Backup) => (b.job && jobs?.get(b.job.id)) ?? b.job;
  /** Which agent asked for which copy. */
  const by = new Map(agents?.log.flatMap((e) => (e.job === null ? [] : [[e.job, e.agent] as const])));
  const waits = copies.filter((j) => j.state === "waiting_answer").length;
  const farther = [...fars.values()].toSorted((a, b) => a.name.localeCompare(b.name));
  const far = page.name === "far" ? fars.get(page.id) : undefined;
  const troubles = shelf.filter((b) => backupSays(b, jobOf(b)).mood === "asks").length + farther.filter((f) => farSays(f).mood === "asks").length;
  const others = sync?.on ? sync.offers.length + sync.clips.length + sync.parcels.filter((p) => p.stage === "asked" && !p.out).length + sync.shares.filter((s) => s.state === "ready" || shareSays(s).mood === "asks").length : 0;
  const travels = (sync?.shares.some((s) => s.down + s.up > 0) || sync?.parcels.some((p) => p.stage === "going" && p.speed > 0)) ?? false;
  const mood = all.some(needsYou) ? "asks" : travels || farther.some((f) => f.work) || all.some((j) => isAtWork(j.state)) ? "awake" : "asleep";
  const go = (name: Name) => () => setPage({ name });
  const here = page.name === "backup" || page.name === "far" ? "backups" : page.name === "job" ? (job?.work === "backup" ? "backups" : "transfers") : page.name;
  shelves.current = (here === "backups" || fresh !== null) && wish === null;
  return (
    <div className="app">
      <nav className="rail" aria-label="Kaeru">
        <div className="logo">
          <Frog mood={mood === "asleep" ? "awake" : mood} width={44} />
          <b>Kaeru</b>
        </div>
        {PAGES.map(([name, title, Icon]) => (
          <button key={name} aria-current={here === name ? "page" : undefined} onClick={go(name)}>
            <Icon size={20} />
            {title}
            {name === "transfers" && waits > 0 && <em aria-label={`${waits} need your answer`}>{waits}</em>}
            {name === "sync" && others > 0 && <em aria-label={`${others} wait for you`}>{others}</em>}
            {name === "vault" && vaults.some((v) => v.state !== "locked") && <i title="A vault is open" />}
            {name === "backups" && troubles > 0 && <em aria-label={`${troubles} need a look`}>{troubles}</em>}
          </button>
        ))}
      </nav>
      <main>
        {away !== null ? (
          <div className="empty">
            <Frog mood="asleep" grey width={120} />
            <h2>Kaeru's service is not there</h2>
            <p>{away}</p>
            <button className="main" onClick={() => attempt(() => ask("hello")).then((fine) => (fine ? load() : undefined))}>Start it</button>
          </div>
        ) : !jobs || !settings ? null : page.name === "settings" ? (
          <Settings settings={settings} agents={agents} keysWrong={keysWrong} attempt={attempt} />
        ) : page.name === "backups" || (page.name === "backup" && !backup) || (page.name === "far" && !far) ? (
          <Backups backups={shelf} fars={farther} jobs={jobs} attempt={attempt} open={(id) => setPage({ name: "backup", id })} openFar={(id) => setPage({ name: "far", id })} fresh={() => setFresh([])} />
        ) : far ? (
          <FarPage key={`far ${far.id}`} far={far} attempt={attempt} back={go("backups")} />
        ) : backup ? (
          <BackupPage key={backup.id} backup={backup} job={jobOf(backup)} checks={[...checks.values()]} attempt={attempt} back={go("backups")} details={(id) => setPage({ name: "job", id })} />
        ) : page.name === "sync" ? (
          sync && <SyncPage sync={sync} attempt={attempt} drop={drop} />
        ) : page.name === "phone" ? (
          phone && <PhonePage phone={phone} backups={shelf} attempt={attempt} drop={drop} />
        ) : page.name === "vault" ? (
          <Vaults vaults={vaults} at={page.vault ?? null} go={(id) => setPage(id ? { name: "vault", vault: id } : { name: "vault" })} attempt={attempt} drop={drop} />
        ) : page.name === "check" ? (
          <Checks checks={[...checks.values()]} attempt={attempt} drop={drop} />
        ) : page.name === "clipboard" ? (
          <Clipboard wishes={settings.clipboard} sync={sync?.on && sync.devices.length > 0 ? sync : null} keysWrong={keysWrong} attempt={attempt} />
        ) : page.name === "tools" ? (
          <Tools tool={tool} pick={setTool} who={who} checks={[...checks.values()]} hide={settings.hide} rules={settings.drives} attempt={attempt} drop={drop} />
        ) : page.name === "job" && job ? (
          <Detail job={job} attempt={attempt} back={job.work === "backup" && job.backup !== null ? () => setPage({ name: "backup", id: job.backup! }) : go("transfers")} look={(paths) => attempt(async () => { await ask("who", { paths }); setTool("in_use"); setPage({ name: "tools" }); })} />
        ) : (
          <Transfers jobs={copies} by={by} attempt={attempt} open={(id) => setPage({ name: "job", id })} start={(w) => setWish(w)} />
        )}
      </main>
      {wish && settings && (
        <NewCopy wish={wish} jobs={copies} usual={settings.options} change={setWish} attempt={attempt} close={() => setWish(null)} started={() => { setWish(null); setPage({ name: "transfers" }); }} />
      )}
      {fresh && <NewBackup sources={fresh} change={setFresh} attempt={attempt} close={() => setFresh(null)} started={(id) => { setFresh(null); setPage({ name: "backup", id }); }} far={(id) => { setFresh(null); setPage({ name: "far", id }); }} />}
      {agents && <AgentAsks asks={agents.requests} attempt={attempt} />}
      {over && (
        <div className="over">
          <Frog mood="happy" width={96} />
          <b>{shelves.current ? "Let go to back up" : page.name === "sync" ? "Let go to send or share" : page.name === "phone" ? "Let go to share" : page.name === "vault" ? (vaults.some((v) => v.id === page.vault && v.state === "open") ? "Let go to put it in" : "Open a vault first") : page.name === "check" ? "Let go to check" : page.name === "tools" && tool === "in_use" ? "Let go to see who uses it" : page.name === "tools" && tool === "duplicates" ? "Let go to look for duplicates" : page.name === "tools" && tool === "hidden" ? "Let go to hide" : "Let go to copy"}</b>
        </div>
      )}
      <div className="toast" role="alert" hidden={!wrong}>
        <span>{wrong}</span>
        <button onClick={() => setWrong(null)}>Close</button>
      </div>
    </div>
  );
}
