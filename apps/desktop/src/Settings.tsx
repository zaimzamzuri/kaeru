import { useEffect, useState } from "react";
import { AgentSettings } from "./Agents";
import type { Try } from "./App";
import { ask, openFolder, setSystem, system } from "./bridge";
import { keyName } from "./format";
import { Choices } from "./NewCopy";
import type { Agents, ClipWishes, Settings as Wishes, System } from "./types";

const THEMES = [["system", "Like Windows"], ["light", "Light"], ["dark", "Dark"]] as const;

/** Takes the keys that are pressed in it. */
function Keys({ value, change }: { value: string; change: (keys: string) => void }) {
  const [now, setNow] = useState<string | null>(null);
  const press = (e: React.KeyboardEvent) => {
    if (e.key === "Tab") return;
    e.preventDefault();
    const held = [e.metaKey && "Win", e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift"].filter(Boolean);
    const name = keyName(e.code);
    if (e.key === "Backspace" && held.length === 0) change("");
    if (!name) return setNow(held.length > 0 ? `${held.join("+")}+` : null);
    setNow(null);
    change([...held, name].join("+"));
  };
  return <input className="keys" type="text" readOnly aria-label="Keys that open the list" placeholder="No keys" value={now ?? value} onKeyDown={press} onKeyUp={() => setNow(null)} onBlur={() => setNow(null)} />;
}

function ClipSettings({ wishes, keysWrong, set }: { wishes: ClipWishes; keysWrong: string | null; set: (w: Partial<ClipWishes>) => unknown }) {
  const number = (name: "count" | "days" | "megabytes", least: number, most: number) => (
    <input key={wishes[name]} type="number" min={least} max={most} defaultValue={wishes[name]} onBlur={(e) => { const n = Math.min(most, Math.max(least, Math.floor(Number.isNaN(e.target.valueAsNumber) ? wishes[name] : e.target.valueAsNumber))); e.target.value = String(n); if (n !== wishes[name]) set({ [name]: n }); }} />
  );
  const turn = (name: "on" | "pictures" | "hide") => <input type="checkbox" role="switch" checked={wishes[name]} onChange={(e) => set({ [name]: e.target.checked })} />;
  const programs = wishes.skip.join(", ");
  return (
    <section className="card choices">
      <label><span>Keep what I copy<small>On this computer only, sealed for your Windows account, as long as Kaeru runs.</small></span>{turn("on")}</label>
      {wishes.on && (
        <>
          <label><span>Keys that open the list<small className={keysWrong ? "bad" : undefined}>{keysWrong ?? "Click here and press them. Backspace takes them away."}</small></span><Keys value={wishes.keys} change={(keys) => set({ keys })} /></label>
          <label><span>How many entries<small>From 10 to 5,000. Pinned ones do not count.</small></span>{number("count", 10, 5000)}</label>
          <label><span>For how many days<small>0 means for as long as there is room.</small></span>{number("days", 0, 3650)}</label>
          <label><span>How much room, in MB<small>From 10 to 10,000. The oldest go first.</small></span>{number("megabytes", 10, 10000)}</label>
          <label><span>Pictures too</span>{turn("pictures")}</label>
          <label><span>Hide what looks like a password<small>It is kept, and shown when you ask for it. Search does not find it.</small></span>{turn("hide")}</label>
          <label className="long"><span>Keep nothing from these programs<small>The names of their files, with commas between them.</small></span><input key={programs} type="text" spellCheck={false} defaultValue={programs} onBlur={(e) => { if (e.target.value !== programs) set({ skip: e.target.value.split(/[,;]/).map((s) => s.trim()).filter(Boolean) }); }} /></label>
        </>
      )}
    </section>
  );
}

export function Settings({ settings, agents, keysWrong, attempt }: { settings: Wishes; agents: Agents | null; keysWrong: string | null; attempt: Try }) {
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
          <span>Start with Windows<small>Quietly, beside the clock. Copies that were interrupted go on by themselves.{here?.portable && " Turn it off again before you take Kaeru away from this computer."}</small></span>
          <input type="checkbox" role="switch" disabled={!here} checked={here?.autostart ?? false} onChange={turn("autostart")} />
        </label>
        <label>
          <span>Kaeru in Explorer's menu<small>"Paste with Kaeru" in a folder, "Check with Kaeru" on a file, "See who uses it" on both. Windows 11 shows them under "Show more options".{here?.portable && " Turn it off again before you take Kaeru away from this computer."}</small></span>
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
      <h3>Clipboard</h3>
      <ClipSettings wishes={settings.clipboard} keysWrong={keysWrong} set={(clipboard) => attempt(() => ask("set", { clipboard }))} />
      {agents && <><h3>AI agents</h3><AgentSettings agents={agents} attempt={attempt} /></>}
      {here && <p className="about">Kaeru {here.version}{here.portable && ", portable"}. Its notes are in <button className="quiet" onClick={() => attempt(() => openFolder(here.data))}>{here.data}</button></p>}
    </div>
  );
}
