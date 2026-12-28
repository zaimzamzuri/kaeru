import { ArrowLeftRight, Settings as Gear } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { ask, hear } from "./bridge";
import { Detail } from "./Detail";
import { isAtWork, needsYou } from "./format";
import { Frog } from "./Frog";
import { NewCopy, type Wish } from "./NewCopy";
import { Settings } from "./Settings";
import { Transfers } from "./Transfers";
import type { Job, Settings as Wishes } from "./types";

export type Page = { name: "transfers" } | { name: "job"; id: number } | { name: "settings" };
/** Runs something the user asked for, and says so if it does not work. */
export type Try = (work: () => Promise<unknown>) => Promise<boolean>;

export function App() {
  const [jobs, setJobs] = useState<Map<number, Job> | null>(null);
  const [settings, setSettings] = useState<Wishes | null>(null);
  const [page, setPage] = useState<Page>({ name: "transfers" });
  const [wish, setWish] = useState<Wish | null>(null);
  const [over, setOver] = useState(false);
  const [away, setAway] = useState<string | null>(null);
  const [wrong, setWrong] = useState<string | null>(null);
  const said = useRef(0);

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
      const [all, wishes] = await Promise.all([ask<Job[]>("jobs"), ask<Wishes>("settings")]);
      setJobs(new Map(all.map((j) => [j.id, j])));
      setSettings(wishes);
      setAway(null);
    } catch (e) {
      setAway(String(e));
    }
  }, []);

  useEffect(() => {
    let leave = () => {};
    let gone = false;
    void hear((e) => {
      if (e.event === "job") setJobs((all) => new Map(all).set(e.job.id, e.job));
      else if (e.event === "gone") setJobs((all) => new Map([...(all ?? [])].filter(([id]) => id !== e.id)));
      else if (e.event === "settings") setSettings(e.settings);
      else if (e.event === "afresh") void load();
      else if (e.event === "link") e.up ? void load() : setAway(e.why ?? "Kaeru's service has ended.");
      else if (e.event === "over") setOver(e.on);
      else if (e.event === "drop") {
        setOver(false);
        setWish((w) => ({ sources: [...new Set([...(w?.sources ?? []), ...e.paths])], target: w?.target ?? null, work: w?.work ?? "copy" }));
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
  const go = (name: "transfers" | "settings") => () => setPage({ name } as Page);
  return (
    <div className="app">
      <nav className="rail" aria-label="Kaeru">
        <div className="logo">
          <Frog mood={mood === "asleep" ? "awake" : mood} width={44} />
          <b>Kaeru</b>
        </div>
        <button aria-current={page.name !== "settings" ? "page" : undefined} onClick={go("transfers")}>
          <ArrowLeftRight size={20} />
          Transfers
          {waits > 0 && <em aria-label={`${waits} need your answer`}>{waits}</em>}
        </button>
        <button aria-current={page.name === "settings" ? "page" : undefined} onClick={go("settings")}>
          <Gear size={20} />
          Settings
        </button>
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
          <Settings settings={settings} attempt={attempt} />
        ) : page.name === "job" && job ? (
          <Detail job={job} attempt={attempt} back={go("transfers")} />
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
          <b>Let go to copy</b>
        </div>
      )}
      <div className="toast" role="alert" hidden={!wrong}>
        <span>{wrong}</span>
        <button onClick={() => setWrong(null)}>Close</button>
      </div>
    </div>
  );
}
