import { ArrowLeftRight, ClipboardList, Settings as Gear, ShieldCheck, Wrench } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { ask, firstPage, hear, system } from "./bridge";
import { Checks } from "./Check";
import { Clipboard } from "./Clipboard";
import { Detail } from "./Detail";
import { isAtWork, needsYou } from "./format";
import { Frog } from "./Frog";
import { NewCopy, type Wish } from "./NewCopy";
import { Settings } from "./Settings";
import { type Tool, Tools } from "./Tools";
import { Transfers } from "./Transfers";
import type { Check, Job, Settings as Wishes, Who } from "./types";

type Name = "transfers" | "check" | "clipboard" | "tools" | "settings";
export type Page = { name: Name } | { name: "job"; id: number };
const PAGES = [["transfers", "Transfers", ArrowLeftRight], ["check", "Check", ShieldCheck], ["clipboard", "Clipboard", ClipboardList], ["tools", "Tools", Wrench], ["settings", "Settings", Gear]] as const;
/** Runs something the user asked for, and says so if it does not work. */
export type Try = (work: () => Promise<unknown>) => Promise<boolean>;

export function App() {
  const [jobs, setJobs] = useState<Map<number, Job> | null>(null);
  const [checks, setChecks] = useState<Map<number, Check>>(new Map());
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
      const [all, seen, who, wishes, here] = await Promise.all([ask<Job[]>("jobs"), ask<Check[]>("checks"), ask<Who | null>("who_view"), ask<Wishes>("settings"), system()]);
      setJobs(new Map(all.map((j) => [j.id, j])));
      setChecks(new Map(seen.map((c) => [c.id, c])));
      setWho(who);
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
        else setWish((w) => ({ sources: [...new Set([...(w?.sources ?? []), ...e.paths])], target: w?.target ?? null, work: w?.work ?? "copy" }));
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
  const waits = all.filter((j) => j.state === "waiting_answer").length;
  const mood = all.some(needsYou) ? "asks" : all.some((j) => isAtWork(j.state)) ? "awake" : "asleep";
  const go = (name: Name) => () => setPage({ name });
  const here = page.name === "job" ? "transfers" : page.name;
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
          <Settings settings={settings} keysWrong={keysWrong} attempt={attempt} />
        ) : page.name === "check" ? (
          <Checks checks={[...checks.values()]} attempt={attempt} drop={drop} />
        ) : page.name === "clipboard" ? (
          <Clipboard wishes={settings.clipboard} keysWrong={keysWrong} attempt={attempt} />
        ) : page.name === "tools" ? (
          <Tools tool={tool} pick={setTool} who={who} checks={[...checks.values()]} hide={settings.hide} attempt={attempt} drop={drop} />
        ) : page.name === "job" && job ? (
          <Detail job={job} attempt={attempt} back={go("transfers")} look={(paths) => attempt(async () => { await ask("who", { paths }); setTool("in_use"); setPage({ name: "tools" }); })} />
        ) : (
          <Transfers jobs={all} attempt={attempt} open={(id) => setPage({ name: "job", id })} start={(w) => setWish(w)} />
        )}
      </main>
      {wish && settings && (
        <NewCopy wish={wish} jobs={all} usual={settings.options} change={setWish} attempt={attempt} close={() => setWish(null)} started={() => { setWish(null); setPage({ name: "transfers" }); }} />
      )}
      {over && (
        <div className="over">
          <Frog mood="happy" width={96} />
          <b>{page.name === "check" ? "Let go to check" : page.name === "tools" && tool === "in_use" ? "Let go to see who uses it" : page.name === "tools" && tool === "duplicates" ? "Let go to look for duplicates" : page.name === "tools" && tool === "hidden" ? "Let go to hide" : "Let go to copy"}</b>
        </div>
      )}
      <div className="toast" role="alert" hidden={!wrong}>
        <span>{wrong}</span>
        <button onClick={() => setWrong(null)}>Close</button>
      </div>
    </div>
  );
}
