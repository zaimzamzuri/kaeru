import { Copy, FolderPlus, X } from "lucide-react";
import { useState } from "react";
import type { Try } from "./App";
import { ask, choose } from "./bridge";
import { agentDid, when } from "./format";
import { Box } from "./SyncForms";
import type { AgentAsk, Agents } from "./types";

/** An agent wants something. It says everything that would happen, and nothing happens before a yes. */
export function AgentAsks({ asks, attempt }: { asks: AgentAsk[]; attempt: Try }) {
  const [one] = asks;
  if (!one) return null;
  const say = (yes: boolean) => () => attempt(() => ask("agents_answer", { id: one.id, yes }));
  return (
    <Box key={one.id} title={one.title} close={say(false)}>
      <p><b>{one.agent}</b> asks for this. That is the name it gave itself.</p>
      <ul className="asked">{one.lines.map((l, i) => <li key={i} title={l}>{l}</li>)}</ul>
      {one.warn && <p className="notice warn">{one.warn}</p>}
      {asks.length > 1 && <p className="more">{asks.length - 1} more {asks.length === 2 ? "waits" : "wait"} behind it.</p>}
      <footer><button data-first onClick={say(false)}>No</button><button className="main" onClick={say(true)}>Yes, do it</button></footer>
    </Box>
  );
}

export function AgentSettings({ agents, attempt }: { agents: Agents; attempt: Try }) {
  const [copied, setCopied] = useState(false);
  const [all, setAll] = useState(false);
  const add = () => attempt(async () => { const [path] = await choose("folder"); if (path) await ask("agents_share", { path, may: "look" }); });
  const config = JSON.stringify({ mcpServers: { kaeru: { command: agents.program, args: ["mcp"] } } }, null, 2);
  const copy = () => attempt(async () => { await navigator.clipboard.writeText(config); setCopied(true); setTimeout(() => setCopied(false), 2000); });
  const did = all ? agents.log : agents.log.slice(0, 5);
  return (
    <section className="card choices agents">
      <label>
        <span>Let AI agents ask Kaeru<small>Claude Code, and other programs with an AI in them. They see only the folders below, and never what is in a file. Whatever changes something waits for your yes.</small></span>
        <input type="checkbox" role="switch" checked={agents.on} onChange={(e) => attempt(() => ask("agents_set", { on: e.target.checked }))} />
      </label>
      {agents.on && (
        <>
          <div className="part">
            <b>What they see</b>
            {agents.folders.length > 0 && (
              <ul>
                {agents.folders.map((f) => (
                  <li key={f.id}>
                    <span title={f.path}>{f.path}{!f.there && <small className="bad">Not there right now</small>}</span>
                    <select aria-label={`What agents may do in ${f.path}`} value={f.may} onChange={(e) => attempt(() => ask("agents_share", { path: f.path, may: e.target.value }))}>
                      <option value="look">Look, and copy from there</option>
                      <option value="change">Also ask to put something there</option>
                    </select>
                    <button className="icon" aria-label={`Do not show them ${f.path}`} onClick={() => attempt(() => ask("agents_unshare", { id: f.id }))}><X size={16} /></button>
                  </li>
                ))}
              </ul>
            )}
            <button onClick={add}><FolderPlus size={16} />Add a folder</button>
          </div>
          <div className="part">
            <b>What the agent needs</b>
            <small>Put this into its settings, where its MCP servers are. It starts Kaeru on this computer. Nothing goes over the network.</small>
            <pre>{config}</pre>
            <button onClick={copy}><Copy size={15} />{copied ? "Copied" : "Copy it"}</button>
          </div>
          {agents.log.length > 0 && (
            <div className="part">
              <b>What they did</b>
              <ol>
                {did.map((e, i) => {
                  const { what, how, mood } = agentDid(e);
                  return <li key={`${e.at} ${i}`}><small>{when(e.at)}</small><span title={what}><b>{e.agent}</b> {what}</span>{how && <em data-mood={mood || undefined}>{how}</em>}</li>;
                })}
              </ol>
              <div className="actions">
                {agents.log.length > 5 && <button className="quiet" onClick={() => setAll(!all)}>{all ? "Fewer" : "All of it"}</button>}
                <button className="quiet" onClick={() => attempt(() => ask("agents_forget"))}>Clear the list</button>
              </div>
            </div>
          )}
        </>
      )}
    </section>
  );
}
