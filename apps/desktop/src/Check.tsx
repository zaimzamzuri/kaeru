import { Check as Tick, Copy, FileSearch, FolderOpen, FolderSearch, Square, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { ask, choose } from "./bridge";
import { checkNames, files, leaf, size, time, verdict, when } from "./format";
import { Frog } from "./Frog";
import type { Check, Found, FoundKind } from "./types";

export const isOver = (c: Check) => c.state === "done" || c.state === "stopped" || c.state === "failed";

/** A sum with a button that copies it. */
function Sum({ name, sum }: { name: string; sum: string }) {
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const soon = setTimeout(() => setCopied(false), 1_500);
    return () => clearTimeout(soon);
  }, [copied]);
  return (
    <span className="sum">
      <small>{name}</small><code>{sum}</code>
      <button className="icon" title="Copy" aria-label={`Copy the ${name} sum`} onClick={() => navigator.clipboard.writeText(sum).then(() => setCopied(true), () => {})}>{copied ? <Tick size={15} /> : <Copy size={15} />}</button>
    </span>
  );
}

function Row({ check, one }: { check: Check; one: Found }) {
  const two = check.what === "folders";
  return (
    <li>
      <b>{one.name}</b>
      <small>
        {size(one.size)}{one.other && ` and ${size(one.other.size)}`}
        {two && one.other && one.modified !== one.other.modified && `, the one in ${leaf(one.modified > one.other.modified ? check.first! : check.second!)} is newer`}
        {one.text && ` · ${one.text}`}
      </small>
      {one.kind === "wrong" && one.wanted && <Sum name="Should be" sum={one.wanted} />}
      {!two && one.sha256 && <Sum name="SHA-256" sum={one.sha256} />}
      {!two && one.blake3 && <Sum name="BLAKE3" sum={one.blake3} />}
    </li>
  );
}

/** All files with the same result, a page at a time. */
export function Group({ check, kind, title, bad = false }: { check: Check; kind: FoundKind; title: string; bad?: boolean }) {
  const [list, setList] = useState<Found[]>([]);
  const count = check.counts[kind] ?? 0;
  const key = `${check.id} ${count} ${check.state} ${check.sum}`;
  const get = (from: number) => ask<Found[]>("check_found", { id: check.id, kind, from });
  useEffect(() => {
    let gone = false;
    if (count > 0) get(0).then((l) => gone || setList(l), () => {});
    return () => void (gone = true);
  }, [key]);
  if (count === 0) return null;
  return (
    <section className={bad ? "group bad" : "group"}>
      <h4>{title}<span>{count.toLocaleString()}</span></h4>
      <ul className="files">{list.map((one) => <Row key={one.name} check={check} one={one} />)}</ul>
      {list.length < count && list.length > 0 && <button className="quiet" onClick={() => get(list.length).then((l) => setList([...list, ...l]), () => {})}>Show more</button>}
    </section>
  );
}

function Promise_({ check }: { check: Check }) {
  const [text, setText] = useState(check.sum ?? "");
  const [wrong, setWrong] = useState<string | null>(null);
  const compare = (sum: string) => {
    setText(sum);
    ask("check_sum", { id: check.id, sum }).then(() => setWrong(null), (e) => setWrong(String(e)));
  };
  return (
    <label className="promise">
      <span>What it should be</span>
      <input type="text" spellCheck={false} value={text} placeholder="Paste the SHA-256 or BLAKE3 from the download page" aria-invalid={wrong !== null} onChange={(e) => compare(e.target.value)} />
      {wrong && <small role="alert">{wrong}</small>}
    </label>
  );
}

/** How far it is, and how long it still takes. */
export function Progress({ check }: { check: Check }) {
  const { all, done } = check;
  const part = all.bytes > 0 ? done.bytes / all.bytes : 0;
  return (
    <>
      <div className="bar" role="progressbar" aria-valuemin={0} aria-valuemax={100} aria-valuenow={check.state === "running" ? Math.floor(part * 100) : undefined} aria-label={checkNames(check)}><i style={{ width: `${part * 100}%` }} /></div>
      <div className="numbers small">
        <strong>{check.state === "running" && all.bytes > 0 ? `${Math.floor(part * 100)} %` : "…"}</strong>
        <dl>
          <div><dt>Read</dt><dd>{check.state === "running" ? `${size(done.bytes)} of ${size(all.bytes)}` : "–"}</dd></div>
          <div><dt>Speed</dt><dd>{check.speed > 0 ? `${size(check.speed)}/s` : "–"}</dd></div>
          <div><dt>Time left</dt><dd>{check.remaining !== null ? time(check.remaining) : "–"}</dd></div>
          {all.files > 1 && <div><dt>Files</dt><dd>{done.files.toLocaleString()} of {all.files.toLocaleString()}</dd></div>}
        </dl>
      </div>
      <p className="now"><span>{check.now ?? " "}</span></p>
    </>
  );
}

export function One({ check, attempt }: { check: Check; attempt: Try }) {
  const { mood, title, about } = verdict(check);
  const two = check.what === "folders";
  const stored = check.what === "backup";
  const [a, b] = two ? [leaf(check.first!), leaf(check.second!)] : ["", ""];
  const act = (what: string) => () => attempt(() => ask(what, { id: check.id }));
  return (
    <section className="card check" data-mood={mood}>
      <header>
        <Frog mood={mood} grey={check.state === "stopped"} width={48} />
        <div>
          <h2>{title}</h2>
          <p title={two ? `${check.first}\n${check.second}` : stored ? check.folder : check.files!.join("\n")}>{checkNames(check)}{about && ` · ${about}`}{check.finished && ` · ${when(check.finished)}`}</p>
        </div>
        <div className="actions">
          {two && !check.content && check.state === "done" && (check.counts.same ?? 0) + (check.counts.different ?? 0) > 0 && (
            <button onClick={() => attempt(() => ask("check", { what: "folders", first: check.first, second: check.second, content: true }))}>Compare every byte</button>
          )}
          {isOver(check)
            ? <button className="icon" title="Remove from the list" aria-label={`Remove ${checkNames(check)} from the list`} onClick={act("check_forget")}><X size={16} /></button>
            : <button onClick={act("check_stop")}><Square size={14} />Stop</button>}
        </div>
      </header>
      {!isOver(check) && <Progress check={check} />}
      {!two && !stored && check.state !== "failed" && <Promise_ check={check} />}
      <Group check={check} kind="wrong" title={stored ? "Not as it was written" : "Not what it should be"} bad />
      <Group check={check} kind="missing" title="Not there" bad />
      <Group check={check} kind="unread" title={two ? "Not compared" : "Could not be read"} bad />
      <Group check={check} kind="different" title="Different" />
      <Group check={check} kind="only_first" title={`Only in ${a}`} />
      <Group check={check} kind="only_second" title={`Only in ${b}`} />
      {!stored && <Group check={check} kind="match" title="As it should be" />}
      <Group check={check} kind="sum" title={files(check.counts.sum ?? 0) === "1 file" ? "Its sums" : "Their sums"} />
    </section>
  );
}

type Props = { checks: Check[]; attempt: Try; drop: React.RefObject<((paths: string[]) => void) | null> };

export function Checks({ checks, attempt, drop }: Props) {
  const [two, setTwo] = useState(false);
  const [pair, setPair] = useState<[string | null, string | null]>([null, null]);
  const [content, setContent] = useState(false);
  const start = (list: string[]) => list.length > 0 && attempt(() => ask("check", { what: "files", files: list }));
  const take = useRef(start);
  take.current = two
    ? (list) => (setPair(([a, b]) => (list.length > 1 ? [list[0], list[1]] : a && !b ? [a, list[0]] : [list[0], b])), false)
    : start;
  useEffect(() => {
    drop.current = (paths) => void take.current(paths);
    return () => void (drop.current = null);
  }, [drop]);
  const pick = (what: "files" | "folder") => () => attempt(async () => void (await start(await choose(what))));
  const side = (n: 0 | 1) => (
    <button className="target" onClick={() => attempt(async () => { const [folder] = await choose("folder"); if (folder) setPair(([a, b]) => (n === 0 ? [folder, b] : [a, folder])); })}>
      <FolderOpen size={18} /><span>{pair[n] ?? (n === 0 ? "The first folder" : "The second folder")}</span>
    </button>
  );
  const compare = () => attempt(async () => { await ask("check", { what: "folders", first: pair[0], second: pair[1], content }); setPair([null, null]); });
  return (
    <div className="page">
      <header className="top">
        <h1>Check</h1>
        <div className="choice" role="radiogroup" aria-label="What to check">
          <button role="radio" aria-checked={!two} onClick={() => setTwo(false)}>Files</button>
          <button role="radio" aria-checked={two} onClick={() => setTwo(true)}>Two folders</button>
        </div>
      </header>
      {two ? (
        <section className="card pair">
          {side(0)}{side(1)}
          <div className="choices">
            <label>
              <span>Compare every byte<small>Otherwise name, size and time have to do, which is much faster.</small></span>
              <input type="checkbox" role="switch" checked={content} onChange={(e) => setContent(e.target.checked)} />
            </label>
          </div>
          <footer><button className="main" disabled={!pair[0] || !pair[1]} onClick={compare}><FolderSearch size={17} />Compare</button></footer>
        </section>
      ) : (
        <section className="drop low">
          <FileSearch size={34} />
          <div><h2>Drop files here</h2><p>See their SHA-256 and BLAKE3, and whether a download is what its page promised. A list such as SHA256SUMS checks every file in it.</p></div>
          <div className="actions"><button className="main" onClick={pick("files")}>Choose files</button><button onClick={pick("folder")}>A folder</button></div>
        </section>
      )}
      {checks.filter((c) => c.what !== "twins").toSorted((a, b) => b.id - a.id).map((c) => <One key={c.id} check={c} attempt={attempt} />)}
    </div>
  );
}
