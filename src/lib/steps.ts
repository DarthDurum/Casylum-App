import type { Block, Message } from "./api";

export type ToolUse = Extract<Block, { type: "tool_use" }>;
export type ToolResult = Extract<Block, { type: "tool_result" }>;

export function resultIndex(messages: Message[]) {
  const map = new Map<string, ToolResult>();
  for (const m of messages) for (const b of m.content) if (b.type === "tool_result") map.set(b.tool_use_id, b);
  return map;
}

const short = (s: string, n = 64) => (s.length > n ? s.slice(0, n - 1) + "…" : s);

export function stepLabel(t: ToolUse, r?: ToolResult): { verb: string; target: string; extra?: string } {
  const i = t.input ?? {};
  switch (t.name) {
    case "read_file":
      return { verb: "Read", target: i.path ?? "" };
    case "list_dir":
      return { verb: "Listed", target: i.path && i.path !== "." ? i.path : "project" };
    case "search":
      return { verb: "Searched", target: `“${short(i.pattern ?? "", 40)}”`, extra: i.glob || i.path };
    case "write_file": {
      const m = r?.meta;
      return { verb: m?.created === false ? "Rewrote" : "Created", target: i.path ?? "", extra: m ? `+${m.added ?? 0} −${m.removed ?? 0}` : undefined };
    }
    case "edit_file": {
      const m = r?.meta;
      return { verb: "Edited", target: i.path ?? "", extra: m ? `+${m.added ?? 0} −${m.removed ?? 0}` : undefined };
    }
    case "run_command":
      return { verb: "Ran", target: short(i.command ?? "", 72), extra: r?.meta?.exit_code !== undefined ? `exit ${r.meta.exit_code}` : undefined };
    case "update_plan":
      return { verb: "Updated", target: "plan" };
    case "use_skill":
      return { verb: "Loaded skill", target: i.name ?? "" };
    case "run_agent": {
      const n = r?.meta?.steps?.length;
      return { verb: "Agent", target: `${i.agent ?? ""}: ${short(String(i.task ?? "").replace(/\s+/g, " "), 56)}`, extra: n !== undefined ? `${n} step${n === 1 ? "" : "s"}` : undefined };
    }
    case "list_mcp_resources":
      return { verb: "Listed resources", target: i.server ?? "all servers" };
    case "read_mcp_resource":
      return { verb: "Read resource", target: short(i.uri ?? "", 56), extra: i.server };
    default: {
      const mcp = mcpParts(t.name, r);
      if (mcp) return { verb: mcp.tool.replace(/_/g, " "), target: firstArg(i), extra: mcp.server };
      return { verb: t.name, target: "" };
    }
  }
}

/** Server and tool of an MCP tool call (`mcp__<server>__<tool>`). */
export function mcpParts(name: string, r?: ToolResult): { server: string; tool: string } | null {
  if (!name.startsWith("mcp__")) return null;
  if (r?.meta?.kind === "mcp") return { server: r.meta.server, tool: r.meta.tool };
  const rest = name.slice(5);
  const i = rest.indexOf("__");
  return i < 0 ? { server: rest, tool: rest } : { server: rest.slice(0, i), tool: rest.slice(i + 2) };
}

/** A short hint of what an MCP call is about: its first string argument. */
function firstArg(input: any): string {
  if (!input || typeof input !== "object") return "";
  for (const v of Object.values(input)) if (typeof v === "string" && v.trim()) return short(v.replace(/\s+/g, " "), 56);
  return "";
}

export interface PlanItem {
  text: string;
  /** Optional one-sentence detail; older chats and some models leave it out. */
  description?: string;
  status: "pending" | "in_progress" | "done";
}

/** Models don't all stick to the three statuses the tool asks for. */
function planStatus(raw: unknown): PlanItem["status"] {
  const s = String(raw ?? "").toLowerCase().replace(/[\s-]+/g, "_");
  if (/^(done|completed?|finished)$/.test(s)) return "done";
  if (/^(in_progress|active|doing|current)$/.test(s)) return "in_progress";
  return "pending";
}

const planKey = (p: PlanItem) => p.text.trim().replace(/\s+/g, " ").toLowerCase();

/**
 * Put back finished steps that `next` left out. Models are asked to send the
 * whole list, but some send only what is left, and the finished steps would vanish.
 */
function mergePlan(prev: PlanItem[], next: PlanItem[]): PlanItem[] {
  const before = new Set(prev.map(planKey));
  const now = new Set(next.map(planKey));
  const added = next.filter((p) => !before.has(planKey(p)));
  const onlyRemoved = added.length === 0;
  if (!onlyRemoved) {
    // Nothing in common, or the last plan was finished: this is a new plan.
    if (added.length === next.length || prev.every((p) => p.status === "done")) return next;
    // A finished step nobody has seen before is an old one with new wording.
    if (added.some((p) => p.status === "done")) return next;
  }
  const out = [...next];
  let at = 0;
  for (const p of prev) {
    if (now.has(planKey(p))) {
      at = out.findIndex((q) => planKey(q) === planKey(p)) + 1;
    } else if (p.status === "done" || (onlyRemoved && p.status === "in_progress")) {
      // The step being worked on was dropped and the rest stayed: it is finished.
      out.splice(at++, 0, { ...p, status: "done" });
    }
  }
  return out;
}

/** The current plan, with every finished step still in it. */
export function latestPlan(messages: Message[]): PlanItem[] {
  let plan: PlanItem[] = [];
  for (const m of messages)
    for (const b of m.content) {
      if (b.type !== "tool_use" || b.name !== "update_plan" || !Array.isArray(b.input?.items)) continue;
      const items: PlanItem[] = b.input.items
        .filter((p: any) => typeof p?.text === "string" && p.text.trim())
        .map((p: any) => ({ ...p, status: planStatus(p.status) }));
      plan = mergePlan(plan, items);
    }
  return plan;
}

export interface FileChange {
  path: string;
  before: string | null;
  after: string | null;
  created: boolean;
  added: number;
  removed: number;
  edits: number;
}

/** Collapse every diff in a session into one before/after per file. */
export function sessionChanges(messages: Message[]): FileChange[] {
  const map = new Map<string, FileChange>();
  for (const m of messages)
    for (const b of m.content) {
      if (b.type !== "tool_result" || b.meta?.kind !== "diff") continue;
      const d = b.meta;
      const cur = map.get(d.path);
      if (!cur) {
        map.set(d.path, { path: d.path, before: d.before ?? null, after: d.after ?? null, created: !!d.created, added: d.added ?? 0, removed: d.removed ?? 0, edits: 1 });
      } else {
        cur.after = d.after ?? null;
        cur.added += d.added ?? 0;
        cur.removed += d.removed ?? 0;
        cur.edits += 1;
      }
    }
  return [...map.values()];
}

export function formatTokens(n: number) {
  if (n < 1000) return String(n);
  if (n < 1_000_000) return (n / 1000).toFixed(n < 10_000 ? 1 : 0) + "k";
  return (n / 1_000_000).toFixed(2) + "M";
}
