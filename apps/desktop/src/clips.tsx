import { File, Link2, Lock, Type } from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { ask, hear } from "./bridge";
import { files, leaf, when } from "./format";
import type { Clip, ClipKind, Clips } from "./types";

const PAGE = 60;

/** What was copied, always as it is now. */
export function useClips(search: string, kind: ClipKind | null) {
  const [list, setList] = useState<Clips | null>(null);
  const [wrong, setWrong] = useState<string | null>(null);
  const [pages, setPages] = useState(1);
  const turn = useRef(0);
  const load = useCallback(async () => {
    const mine = ++turn.current;
    try {
      const all = await Promise.all(Array.from({ length: pages }, (_, i) => ask<Clips>("clips", { search, kind, from: i * PAGE })));
      if (mine !== turn.current) return;
      setList({ ...all[0], clips: all.flatMap((a) => a.clips).filter((c, i, every) => every.findIndex((o) => o.id === c.id) === i) });
      setWrong(null);
    } catch (e) {
      if (mine === turn.current) setWrong(String(e));
    }
  }, [search, kind, pages]);
  useEffect(() => {
    void load();
    let gone = false;
    let leave = () => {};
    void hear((e) => (e.event === "clips" || (e.event === "link" && e.up)) && void load()).then((stop) => (gone ? stop() : (leave = stop)));
    return () => {
      gone = true;
      leave();
    };
  }, [load]);
  useEffect(() => setPages(1), [search, kind]);
  return { list, wrong, load, more: () => setPages((n) => n + 1) };
}

type Do = { take: (c: Clip, plain: boolean) => void; pin: (c: Clip) => void; remove: (c: Clip) => void };

/** Up and down in the list while the search keeps the keyboard. */
export function useKeys(clips: Clip[], { take, pin, remove }: Do) {
  const [at, setAt] = useState(0);
  const here = Math.min(at, Math.max(clips.length - 1, 0));
  const onKeyDown = (e: React.KeyboardEvent) => {
    const go = { ArrowDown: here + 1, ArrowUp: here - 1, PageDown: here + 6, PageUp: here - 6 }[e.key];
    const clip = clips[here];
    if (go !== undefined) setAt(Math.max(0, Math.min(go, clips.length - 1)));
    else if (e.key === "Enter" && clip) take(clip, e.shiftKey);
    else if (e.key === "p" && e.ctrlKey && clip) pin(clip);
    else if (e.key === "Delete" && e.ctrlKey && clip) remove(clip);
    else return;
    e.preventDefault();
  };
  return { here, setAt, onKeyDown };
}

const seen = new Map<number, string>();

function Small({ clip }: { clip: Clip }) {
  const [data, setData] = useState(seen.get(clip.id));
  useEffect(() => {
    if (data) return;
    let gone = false;
    ask<string>("clip_small", { id: clip.id }).then((d) => {
      if (seen.size > 200) seen.clear();
      seen.set(clip.id, d);
      if (!gone) setData(d);
    }, () => {});
    return () => void (gone = true);
  }, [clip.id, data]);
  return data ? <img src={data} alt={`Picture, ${clip.width} by ${clip.height}`} draggable={false} /> : <span className="small-wait" />;
}

/** One entry. `text`: all of it, once somebody asked for that. */
export function Look({ clip, text }: { clip: Clip; text?: string }) {
  if (clip.kind === "picture") return <Small clip={clip} />;
  if (text !== undefined) return <span className="words all">{text}</span>;
  if (clip.hidden) return <span className="words"><Lock size={14} /> <i>Looks like a password</i></span>;
  if (clip.kind === "files") {
    const all = clip.text.split("\n").map(leaf);
    return <span className="words"><File size={14} /> {all.slice(0, 3).join(", ")}{clip.files > 3 && ` and ${clip.files - 3} more`}</span>;
  }
  return <span className={clip.kind === "link" ? "words link" : "words"}>{clip.kind === "link" && <><Link2 size={14} /> </>}{clip.text.trim() || <><Type size={14} /> <i>Only spaces</i></>}</span>;
}

export function about(clip: Clip): string {
  const what = clip.kind === "picture" ? `${clip.width} × ${clip.height}` : clip.kind === "files" ? files(clip.files) : null;
  return [when(clip.at), clip.from, what].filter(Boolean).join(" · ");
}
