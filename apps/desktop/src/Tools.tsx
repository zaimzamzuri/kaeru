import type { Try } from "./App";
import { ask } from "./bridge";
import { Drives } from "./Drives";
import { InUse } from "./InUse";
import type { Who } from "./types";

export type Tool = "in_use" | "drives";
const TOOLS: [Tool, string][] = [["in_use", "In use"], ["drives", "Drives"]];

type Props = { tool: Tool; pick: (t: Tool) => void; who: Who | null; attempt: Try; drop: React.RefObject<((paths: string[]) => void) | null> };

export function Tools({ tool, pick, who, attempt, drop }: Props) {
  const look = (paths: string[]) => void attempt(async () => { await ask("who", { paths }); pick("in_use"); });
  return (
    <div className="page">
      <header className="top">
        <h1>Tools</h1>
        <div className="choice" role="radiogroup" aria-label="Tool">
          {TOOLS.map(([name, title]) => <button key={name} role="radio" aria-checked={tool === name} onClick={() => pick(name)}>{title}</button>)}
        </div>
      </header>
      {tool === "in_use" ? <InUse who={who} attempt={attempt} drop={drop} /> : <Drives attempt={attempt} look={look} />}
    </div>
  );
}
