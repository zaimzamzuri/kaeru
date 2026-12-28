import { Eye, EyeOff, Folder, X } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import type { Try } from "./App";
import { ask, choose, hear } from "./bridge";
import { hiddenSays, leaf } from "./format";
import type { HiddenFolder, HideWishes } from "./types";

const TIMES: [number, string][] = [[0, "Never"], [5, "5 minutes"], [15, "15 minutes"], [30, "30 minutes"], [60, "1 hour"]];

export function Hidden({ wishes, attempt, drop }: { wishes: HideWishes; attempt: Try; drop: React.RefObject<((paths: string[]) => void) | null> }) {
  const [all, setAll] = useState<HiddenFolder[] | null>(null);
  /** The one that would stay hidden if it were forgotten now. */
  const [sure, setSure] = useState<number | null>(null);
  const load = useCallback(() => void ask<HiddenFolder[]>("hidden").then(setAll, () => {}), []);
  useEffect(() => {
    load();
    // Explorer can show a folder too, and drives come and go.
    window.addEventListener("focus", load);
    let gone = false;
    let leave = () => {};
    void hear((e) => (e.event === "hidden" || (e.event === "link" && e.up)) && load()).then((stop) => (gone ? stop() : (leave = stop)));
    return () => {
      gone = true;
      leave();
      window.removeEventListener("focus", load);
    };
  }, [load]);
  const add = (paths: string[]) => void attempt(async () => { for (const path of paths) await ask("hide_add", { path }); });
  const take = useRef(add);
  take.current = add;
  useEffect(() => {
    drop.current = (paths) => take.current(paths);
    return () => void (drop.current = null);
  }, [drop]);
  const pick = () => attempt(async () => add(await choose("folder")));
  const set = (hide: Partial<HideWishes>) => attempt(() => ask("set", { hide }));
  const remove = (f: HiddenFolder) => {
    if (f.is === "away" && sure !== f.id) return setSure(f.id);
    setSure(null);
    void attempt(() => ask("hide_remove", { id: f.id, sure: sure === f.id }));
  };
  if (!all) return null;
  const turn = (name: "start" | "lock" | "ends") => <input type="checkbox" role="switch" checked={wishes[name]} onChange={(e) => set({ [name]: e.target.checked })} />;
  return (
    <>
      <section className="drop low">
        <EyeOff size={34} />
        <div><h2>Drop folders here to hide them</h2><p>They are out of sight in Explorer and one click brings them back. This keeps things tidy, it is no lock: programs still find them, and so does anyone who lets Explorer show hidden files.</p></div>
        <div className="actions">
          {all.some((f) => f.is === "shown") && <button onClick={() => attempt(() => ask("hide_all"))}>Hide all again</button>}
          <button className="main" onClick={pick}>Choose a folder</button>
        </div>
      </section>
      {all.length > 0 && (
        <ul className="card rows folders">
          {all.map((f) => (
            <li key={f.id} className="row" data-is={f.is}>
              {f.is === "shown" ? <Folder size={20} /> : <EyeOff size={20} />}
              <div className="plain">
                <b title={f.path}>{leaf(f.path)}</b>
                <small title={f.path}><em>{hiddenSays(f)}</em> · {f.path}</small>
              </div>
              {sure === f.id ? (
                <>
                  <button onClick={() => setSure(null)}>Keep it</button>
                  <button className="danger" onClick={() => remove(f)}>Forget it, it stays hidden</button>
                </>
              ) : (
                <>
                  {f.is === "hidden" && <button onClick={() => attempt(() => ask("hide_set", { id: f.id, hidden: false }))}><Eye size={15} />Show</button>}
                  {f.is === "shown" && <button onClick={() => attempt(() => ask("hide_set", { id: f.id, hidden: true }))}><EyeOff size={15} />Hide</button>}
                  {f.is === "another" && <button onClick={() => add([f.path])}>Hide this one</button>}
                  <button className="icon quiet" title="Take it off the list. It is shown again, unless it was hidden before." aria-label={`Take ${leaf(f.path)} off the list`} onClick={() => remove(f)}><X size={16} /></button>
                </>
              )}
            </li>
          ))}
        </ul>
      )}
      <h3>Hide them again by themselves</h3>
      <section className="card choices">
        <label><span>When Kaeru starts<small>So also with Windows, if Kaeru does.</small></span>{turn("start")}</label>
        <label><span>When the screen is locked</span>{turn("lock")}</label>
        <label><span>When Windows ends</span>{turn("ends")}</label>
        <label>
          <span>When nobody is there for<small>All of this works as long as Kaeru runs.</small></span>
          <select value={wishes.idle} onChange={(e) => set({ idle: Number(e.target.value) })}>
            {!TIMES.some(([n]) => n === wishes.idle) && <option value={wishes.idle}>{wishes.idle} minutes</option>}
            {TIMES.map(([n, t]) => <option key={n} value={n}>{t}</option>)}
          </select>
        </label>
      </section>
    </>
  );
}
