import { Pin } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { ask, hear, quickClose } from "./bridge";
import { about, Look, useClips, useKeys } from "./clips";
import { Frog } from "./Frog";
import type { Clip, Settings } from "./types";

/** The small window that the keys open over any program. */
export function Quick() {
  const [search, setSearch] = useState("");
  const [settings, setSettings] = useState<Settings | null>(null);
  const [said, setSaid] = useState<string | null>(null);
  const { list, wrong, load } = useClips(search, null);
  const field = useRef<HTMLInputElement>(null);
  const rows = useRef<HTMLUListElement>(null);
  const clips = list?.clips ?? [];
  const attempt = (work: () => Promise<unknown>) => void work().catch((e) => setSaid(String(e)));
  const take = (c: Clip, plain: boolean) => attempt(async () => { await ask("clip_copy", { id: c.id, plain }); await quickClose(); });
  const pin = (c: Clip) => attempt(() => ask("clip_pin", { id: c.id, on: !c.pinned }));
  const remove = (c: Clip) => attempt(() => ask("clip_delete", { id: c.id }));
  const { here, setAt, onKeyDown } = useKeys(clips, { take, pin, remove });
  const afresh = useRef(() => {});
  afresh.current = () => {
    setSearch("");
    setAt(0);
    setSaid(null);
    field.current?.focus();
    rows.current?.scrollTo(0, 0);
    void load();
  };
  useEffect(() => {
    void ask<Settings>("settings").then(setSettings, () => {});
    let gone = false;
    let leave = () => {};
    void hear((e) => {
      if (e.event === "settings") setSettings(e.settings);
      else if (e.event === "quick") afresh.current();
    }).then((stop) => (gone ? stop() : (leave = stop)));
    return () => {
      gone = true;
      leave();
    };
  }, []);
  const theme = settings?.theme ?? "system";
  useEffect(() => void (document.documentElement.dataset.theme = theme), [theme]);
  useEffect(() => void rows.current?.children[here]?.scrollIntoView({ block: "nearest" }), [here]);
  return (
    <div className="quick" onKeyDown={(e) => (e.key === "Escape" ? void quickClose() : onKeyDown(e))}>
      <header>
        <Frog mood="awake" width={30} />
        <input ref={field} autoFocus type="text" role="searchbox" aria-label="Search what you copied" placeholder="Search what you copied" spellCheck={false} value={search} onChange={(e) => { setSearch(e.target.value); setAt(0); }} />
      </header>
      {wrong || (list && clips.length === 0) ? <p className="none">{wrong ?? (search ? "No entry fits." : "Nothing was copied yet.")}</p> : (
        <ul className="clips" ref={rows}>
          {clips.map((c, i) => (
            <li key={c.id} data-on={i === here || undefined}>
              <button className="plain" tabIndex={-1} onMouseMove={() => i !== here && setAt(i)} onClick={(e) => take(c, e.shiftKey)}>
                <Look clip={c} />
                <small>{c.pinned && <Pin size={12} aria-label="Pinned" />}{about(c)}</small>
              </button>
            </li>
          ))}
        </ul>
      )}
      <footer data-bad={said ? true : undefined}>{said ?? (settings?.clipboard.paused ? "Paused: nothing new is kept." : <><b>Enter</b> takes it, then <b>Ctrl+V</b> puts it there. <b>Esc</b> closes.</>)}</footer>
    </div>
  );
}
