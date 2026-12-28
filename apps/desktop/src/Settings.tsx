import { useEffect, useState } from "react";
import type { Try } from "./App";
import { ask, openFolder, setSystem, system } from "./bridge";
import { Choices } from "./NewCopy";
import type { Settings as Wishes, System } from "./types";

const THEMES = [["system", "Like Windows"], ["light", "Light"], ["dark", "Dark"]] as const;

export function Settings({ settings, attempt }: { settings: Wishes; attempt: Try }) {
  const [here, setHere] = useState<System | null>(null);
  useEffect(() => void attempt(async () => setHere(await system())), [attempt]);
  const set = (new_: Partial<Wishes>) => attempt(() => ask("set", new_));
  const turn = (name: "autostart" | "menu") => (e: React.ChangeEvent<HTMLInputElement>) => {
    const on = e.target.checked;
    void attempt(async () => setHere(await setSystem(name, on)));
  };
  return (
    <div className="page">
      <header className="top"><h1>Settings</h1></header>
      <section className="card choices">
        <div className="field">
          <span>Colours</span>
          <div className="choice" role="radiogroup" aria-label="Colours">
            {THEMES.map(([v, t]) => <button key={v} role="radio" aria-checked={settings.theme === v} onClick={() => set({ theme: v })}>{t}</button>)}
          </div>
        </div>
        <label>
          <span>Start with Windows<small>Quietly, beside the clock. Copies that were interrupted go on by themselves.</small></span>
          <input type="checkbox" role="switch" disabled={!here} checked={here?.autostart ?? false} onChange={turn("autostart")} />
        </label>
        <label>
          <span>Kaeru in Explorer's menu<small>"Paste with Kaeru" in a folder, "Check with Kaeru" on a file, "See who uses it" on both. Windows 11 shows them under "Show more options".</small></span>
          <input type="checkbox" role="switch" disabled={!here} checked={here?.menu ?? false} onChange={turn("menu")} />
        </label>
        <label>
          <span>Tell me when a copy or a check is over<small>Only while this window is closed.</small></span>
          <input type="checkbox" role="switch" checked={settings.notify} onChange={(e) => set({ notify: e.target.checked })} />
        </label>
      </section>
      <h3>What a new copy begins with</h3>
      <section className="card">
        <Choices key={JSON.stringify(settings.options)} options={settings.options} change={(options) => set({ options })} />
        <div className="choices">
          <label>
            <span>Memory for one copy, in MB<small>From 16 to 1024. More helps only with very fast drives.</small></span>
            <input type="number" min={16} max={1024} step={16} defaultValue={settings.memory} onBlur={(e) => set({ memory: Math.min(1024, Math.max(16, Math.floor(e.target.valueAsNumber || 64))) })} />
          </label>
        </div>
      </section>
      {here && <p className="about">Kaeru {here.version}. Its notes are in <button className="quiet" onClick={() => attempt(() => openFolder(here.data))}>{here.data}</button></p>}
    </div>
  );
}
