import type { Try } from "./App";
import { ask } from "./bridge";
import { Drives } from "./Drives";
import { Duplicates } from "./Duplicates";
import { Hidden } from "./Hidden";
import { InUse } from "./InUse";
import type { Check, HideWishes, Rule, Who } from "./types";

export type Tool = "in_use" | "drives" | "duplicates" | "hidden";
const TOOLS: [Tool, string][] = [["in_use", "In use"], ["drives", "Drives"], ["duplicates", "Duplicates"], ["hidden", "Hidden folders"]];

type Props = { tool: Tool; pick: (t: Tool) => void; who: Who | null; checks: Check[]; hide: HideWishes; rules: Record<string, Rule>; attempt: Try; drop: React.RefObject<((paths: string[]) => void) | null> };

export function Tools({ tool, pick, who, checks, hide, attempt, rules, drop }: Props) {
  const look = (paths: string[]) => void attempt(async () => { await ask("who", { paths }); pick("in_use"); });
  return (
    <div className="page">
      <header className="top">
        <h1>Tools</h1>
        <div className="choice" role="radiogroup" aria-label="Tool">
          {TOOLS.map(([name, title]) => <button key={name} role="radio" aria-checked={tool === name} onClick={() => pick(name)}>{title}</button>)}
        </div>
      </header>
      {tool === "in_use" && <InUse who={who} attempt={attempt} drop={drop} />}
      {tool === "drives" && <Drives rules={rules} attempt={attempt} look={look} />}
      {tool === "duplicates" && <Duplicates checks={checks} attempt={attempt} drop={drop} />}
      {tool === "hidden" && <Hidden wishes={hide} attempt={attempt} drop={drop} />}
    </div>
  );
}
