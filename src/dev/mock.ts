// Browser preview: fakes the Rust core so the UI can be developed and
// screenshotted with `pnpm dev` in a normal browser. Never used in the app.
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { Message, Settings } from "../lib/api";

const before = `export function total(items: Item[]) {
  let sum = 0;
  for (const i of items) sum += i.price;
  return sum;
}
`;
const after = `export function total(items: Item[], taxRate = 0) {
  const subtotal = items.reduce((sum, i) => sum + i.price * i.qty, 0);
  return Math.round(subtotal * (1 + taxRate) * 100) / 100;
}
`;

let messages: Message[] = [
  {
    role: "user",
    content: [
      { type: "text", text: "The cart total ignores quantity and tax. Fix it and add a test." },
      { type: "file", name: "bug-report.txt", text: "Cart shows $10 for 3 items at $10 each." },
    ],
  },
  {
    role: "assistant",
    content: [
      { type: "thinking", thinking: "Find where totals are computed, check the tests, then patch.", signature: "x" },
      { type: "text", text: "I'll find where the total is computed and check the existing tests first." },
      { type: "tool_use", id: "t0", name: "update_plan", input: { items: [
        { text: "Find the cart total logic", description: "Search for where the cart total is computed and read the existing tests.", status: "done" },
        { text: "Fix quantity and tax handling", description: "Multiply each line by its quantity, apply an optional tax rate and round to cents.", status: "done" },
        { text: "Add a regression test", description: "Cover multiple quantities and a non-zero tax rate in src/cart/total.test.ts.", status: "in_progress" },
        { text: "Run the test suite", description: "Run vitest on src/cart and fix anything that fails.", status: "pending" },
      ] } },
      { type: "tool_use", id: "tm", name: "mcp__github__search_issues", input: { query: "cart total quantity is:open" } },
      { type: "tool_use", id: "t1", name: "search", input: { pattern: "function total", glob: "**/*.ts" } },
      { type: "tool_use", id: "t2", name: "read_file", input: { path: "src/cart/total.ts" } },
      { type: "tool_use", id: "t3", name: "edit_file", input: { path: "src/cart/total.ts", old_string: before, new_string: after } },
    ],
  },
  {
    role: "user",
    content: [
      { type: "tool_result", tool_use_id: "t0", content: "Plan updated.", is_error: false },
      { type: "tool_result", tool_use_id: "tm", content: "#142 Cart total ignores quantity (open)", is_error: false, meta: { kind: "mcp", server: "github", tool: "search_issues" } },
      { type: "tool_result", tool_use_id: "t1", content: "1 matches in 1 files\nsrc/cart/total.ts:1: export function total(items: Item[]) {", is_error: false },
      { type: "tool_result", tool_use_id: "t2", content: before, is_error: false },
      { type: "tool_result", tool_use_id: "t3", content: "Edited src/cart/total.ts (1 replacement).", is_error: false, meta: { kind: "diff", path: "src/cart/total.ts", before, after, created: false, added: 4, removed: 5 } },
    ],
  },
  {
    role: "assistant",
    content: [
      { type: "text", text: "The total now multiplies by **quantity** and applies an optional `taxRate`, rounded to cents. Next I'll add a test and run the suite." },
      // Only the steps that are left: the panel keeps the finished ones.
      { type: "tool_use", id: "t5", name: "update_plan", input: { items: [
        { text: "Run the test suite", description: "Run vitest on src/cart and fix anything that fails.", status: "in_progress" },
      ] } },
      { type: "tool_use", id: "t4", name: "run_command", input: { command: "pnpm vitest run src/cart" } },
    ],
  },
];

let settings: Settings = {
  provider: "anthropic",
  model: "claude-opus-5-5",
  permission_mode: "ask",
  theme: (new URLSearchParams(location.search).get("theme") as any) ?? "dark",
  palette: new URLSearchParams(location.search).get("palette") ?? "casylum",
  thinking: "high",
  ollama_base_url: "http://localhost:11434/v1",
  provider_urls: {},
  custom_base_url: "",
  lmstudio_base_url: "http://localhost:1234/v1",
  recent_projects: ["/Users/you/code/shopfront"],
  disabled_skills: [],
  auto_update: true,
  auto_continue: true,
  prompt_cache: true,
  cache_keepalive_min: 15,
  long_context: "off",
  long_context_at: 150000,
  disabled_models: ["anthropic:claude-haiku-5-5"],
  custom_providers: [{ id: "custom-work-gateway-x1y2", name: "Work gateway", base_url: "https://llm.internal.example.com/v1", models: [] }],
};

const mockContents = {
  skills: [
    { name: "brainstorming", description: "Explore what the user wants before writing any code" },
    { name: "systematic-debugging", description: "Use when encountering any bug or test failure, before proposing fixes" },
    { name: "test-driven-development", description: "Write the failing test first, then the code" },
  ],
  commands: [{ name: "write-plan", description: "Turn a design into small, checkable steps" }],
  agents: [{ name: "code-reviewer", description: "Reviews a finished step against the plan" }],
  servers: [{ name: "linear", target: "https://mcp.linear.app/mcp" }, { name: "browser", target: "npx -y @playwright/mcp@latest" }],
  hooks: [{ event: "SessionStart", matcher: "startup|clear|compact", command: '"${CLAUDE_PLUGIN_ROOT}/hooks/run-hook.cmd" session-start' }],
  context: [],
  unsupported: ["output styles"],
};
const mockPreview = {
  staging_id: "s1", name: "superpowers", display_name: "Superpowers", version: "6.0.0", description: "Core skills library: TDD, debugging, collaboration patterns.", format: "claude", source: "market:superpowers-marketplace/superpowers",
  contents: mockContents, config: {}, replaces: null,
  fields: [{ key: "LINEAR_API_KEY", title: "LINEAR_API_KEY", description: "Used by this plugin's MCP server.", sensitive: true, required: false, default: "" }],
};
const mockMarket = {
  name: "claude-plugins-official", description: "Directory of popular Claude Code plugins", source: "anthropics/claude-plugins-official",
  entries: ["github", "linear", "code-review", "frontend-design", "playwright", "figma", "sentry", "stripe", "notion"].map((n, i) => ({ name: n, category: ["development", "productivity", "design"][i % 3], description: `Connect Casylum to ${n}: skills, commands and an MCP server set up for you.`, installed: n === "linear" })),
};

const mockKeys = ["sk-…9f2c", "sk-…41ad", "sk-…c07e"];

const mockSkills = [
  { name: "release-notes", description: "Write release notes from merged changes", scope: "project", dir: "/x/.casylum/skills/release-notes", enabled: true, source: "casylum", editable: true },
  { name: "api-docs", description: "Write reference docs for a public API", scope: "global", dir: "/home/.casylum/skills/api-docs", enabled: true, source: "casylum", editable: true },
  { name: "pdf-tools", description: "Read, merge and fill in PDF files", scope: "global", dir: "/home/.casylum/skills/pdf-tools", enabled: true, source: "casylum", editable: true },
  { name: "react-review", description: "Review React components for accessibility and performance", scope: "global", dir: "/home/.claude/skills/react-review", enabled: true, source: "claude", editable: false },
  { name: "superpowers:systematic-debugging", description: "Use when encountering any bug or test failure, before proposing fixes", scope: "plugin", dir: "/x/p/debug", enabled: true, source: "superpowers", editable: false },
];

export function installMock() {
  localStorage.setItem("onboarded", new URLSearchParams(location.search).has("onboard") ? "0" : "1");
  mockWindows("main");
  mockIPC(
    (cmd, args: any) => {
      switch (cmd) {
        case "get_settings":
          return settings;
        case "save_settings":
          settings = args.settings;
          return;
        case "add_api_key":
          mockKeys.push(`${String(args.key).slice(0, 3)}…${String(args.key).slice(-4)}`);
          return;
        case "delete_api_key":
          if (args.index == null) mockKeys.length = 0;
          else mockKeys.splice(args.index, 1);
          return;
        case "move_api_key": {
          const [k] = mockKeys.splice(args.from, 1);
          mockKeys.splice(args.to, 0, k);
          return;
        }
        case "list_providers":
          return [
            { id: "anthropic", name: "Anthropic", needs_key: true, models: ["claude-opus-5-5", "claude-sonnet-5-5", "claude-haiku-5-5"], key_url: "", base_url: "", url_setting: null, local: false, tools: true, has_key: !new URLSearchParams(location.search).has("onboard"), key_hint: "sk-…9f2c", key_hints: new URLSearchParams(location.search).has("onboard") ? [] : mockKeys },
            { id: "openai", name: "OpenAI", needs_key: true, models: ["gpt-5", "gpt-5-mini"], key_url: "", base_url: "", url_setting: null, local: false, tools: true, has_key: true, key_hint: null, key_hints: [] },
            { id: "gemini", name: "Google Gemini", needs_key: true, models: ["gemini-2.5-pro"], key_url: "", base_url: "", url_setting: null, local: false, tools: true, has_key: true, key_hint: null, key_hints: [] },
            { id: "openrouter", name: "OpenRouter", needs_key: true, models: [], key_url: "", base_url: "", url_setting: null, local: false, tools: true, has_key: false, key_hint: null, key_hints: [] },
            { id: "groq", name: "Groq", needs_key: true, models: ["openai/gpt-oss-120b"], key_url: "", base_url: "https://api.groq.com/openai/v1", url_setting: null, local: false, tools: true, has_key: true, key_hint: null, key_hints: [] },
            { id: "perplexity", name: "Perplexity", needs_key: true, models: ["sonar-pro"], key_url: "", base_url: "https://api.perplexity.ai", url_setting: null, local: false, tools: false, has_key: false, key_hint: null, key_hints: [] },
            { id: "ollama", name: "Ollama (local)", needs_key: false, models: ["qwen3-coder"], key_url: "", base_url: "http://localhost:11434/v1", url_setting: "ollama_base_url", local: true, tools: true, has_key: false, key_hint: null, key_hints: [] },
            { id: "mistral", name: "Mistral", needs_key: true, models: ["mistral-large-latest"], key_url: "https://console.mistral.ai/api-keys", base_url: "https://api.mistral.ai/v1", url_setting: null, local: false, tools: true, has_key: false, key_hint: null, key_hints: [] },
            { id: "deepseek", name: "DeepSeek", needs_key: true, models: ["deepseek-chat"], key_url: "https://platform.deepseek.com/api_keys", base_url: "https://api.deepseek.com/v1", url_setting: null, local: false, tools: true, has_key: false, key_hint: null, key_hints: [] },
            { id: "poe", name: "Poe", needs_key: true, models: ["Claude-Sonnet-4.5", "GPT-5"], key_url: "https://poe.com/api_key", base_url: "https://api.poe.com/v1", url_setting: null, local: false, tools: true, has_key: false, key_hint: null, key_hints: [] },
            { id: "vllm", name: "vLLM (local)", needs_key: false, models: [], key_url: "", base_url: "http://localhost:8000/v1", url_setting: "provider_urls", local: true, tools: true, has_key: false, key_hint: null, key_hints: [] },
            { id: "cloudflare", name: "Cloudflare Workers AI", needs_key: true, models: [], key_url: "", base_url: "https://api.cloudflare.com/client/v4/accounts/<account-id>/ai/v1", url_setting: "provider_urls", local: false, tools: true, has_key: false, key_hint: null, key_hints: [] },
            { id: "custom", name: "Custom (OpenAI-compatible)", needs_key: false, models: [], key_url: "", base_url: "", url_setting: "custom_base_url", local: false, tools: true, has_key: false, key_hint: null, key_hints: [] },
            ...settings.custom_providers.map((c) => ({ id: c.id, name: c.name, needs_key: false, models: c.models, key_url: "", base_url: c.base_url, url_setting: null, local: false, tools: true, custom: true, has_key: false, key_hint: null, key_hints: [] })),
          ].map((p) => ({ custom: false, ...p }));
        case "list_models": {
          const lists: Record<string, Array<{ id: string; name?: string }>> = {
            anthropic: [
              { id: "claude-opus-5-5", name: "Claude Opus 5.5" },
              { id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5" },
              { id: "claude-haiku-5-5", name: "Claude Haiku 5.5" },
            ],
            gemini: [{ id: "gemini-4-argon", name: "Gemini 4 Argon" }, { id: "gemini-2.5-pro", name: "Gemini 2.5 Pro" }],
            "custom-work-gateway-x1y2": [{ id: "gpt-5" }, { id: "claude-sonnet-5-5" }, { id: "qwen3-coder-480b" }],
          };
          // Local servers are off, except Ollama with ?ollama.
          if (args.provider === "vllm" || (args.provider === "ollama" && !new URLSearchParams(location.search).has("ollama")))
            return { provider: args.provider, models: args.provider === "ollama" ? [{ id: "qwen3-coder" }] : [], source: "fallback", fetched_at: null, error: "connection refused" };
          if (args.provider === "ollama") lists.ollama = [{ id: "qwen3-coder" }];
          return { provider: args.provider, models: lists[args.provider] ?? [], source: "live", fetched_at: Date.now(), error: null };
        }
        case "set_messages":
          messages = args.messages;
          return;
        case "read_attachment":
          return { type: "file", name: String(args.path).split("/").pop(), text: "" };
        case "agent_running":
          return [];
        case "list_sessions":
          return [
            { id: "s1", project: settings.recent_projects[0], title: "Fix cart total with quantity and tax", updated_at: Date.now() - 60_000, model: "claude-opus-5-5", project_id: "p1" },
            { id: "s2", project: settings.recent_projects[0], title: "Explain the checkout flow", updated_at: Date.now() - 3_600_000 * 5, model: "claude-sonnet-5-5", project_id: "p1" },
            { id: "s3", project: settings.recent_projects[0], title: "Add dark mode to settings page", updated_at: Date.now() - 86_400_000 * 2, model: "gpt-5" },
          ];
        case "load_session":
          return { id: args.id, project: settings.recent_projects[0], title: "", created_at: 0, updated_at: 0, provider: "anthropic", model: "claude-opus-5-5", messages: args.id === "s1" ? messages : [], runs: [], usage: { input_tokens: 48210, output_tokens: 3120, cached_tokens: 41000, cost_usd: 0.31, peak_turns: 3, context_tokens: 182400, context_window: 1000000, by_model: { "claude-fable-5-2": { input_tokens: 40210, output_tokens: 2620, cached_tokens: 36000, cost_usd: 0.27 }, "claude-opus-5-5": { input_tokens: 8000, output_tokens: 500, cached_tokens: 5000, cost_usd: 0.04 } } } };
        case "skills_list":
          return mockSkills.map((s) => ({ ...s }));
        case "skill_toggle":
        case "skills_toggle": {
          const refs: Array<{ scope: string; name: string }> = args.skills ?? [args];
          for (const s of mockSkills) if (refs.some((r) => r.scope === s.scope && r.name === s.name)) s.enabled = args.enabled;
          return;
        }
        case "skill_delete":
        case "skills_delete": {
          const dirs: string[] = args.dirs ?? [args.dir];
          for (const d of dirs) mockSkills.splice(mockSkills.findIndex((s) => s.dir === d), 1);
          return { deleted: dirs, errors: [] };
        }
        case "projects_list":
          return [
            { id: "p1", name: "Shopfront", folder: "/Users/you/code/shopfront", instructions: "TypeScript + React. Keep components small.", created_at: 0 },
            { id: "p2", name: "Research notes", folder: "", instructions: "", created_at: 0 },
          ];
        case "mcp_status":
          return [
            { name: "github", transport: "http", target: "https://api.githubcopilot.com/mcp/", status: "connected", error: null, server_name: "github", server_version: "1.0", auto_approve_all: false, tools: [
              { name: "search_issues", description: "Search issues and pull requests across GitHub repositories.", read_only: true },
              { name: "create_issue", description: "Create a new issue in a repository.", read_only: false },
              { name: "get_file_contents", description: "Get the contents of a file or directory from a repository.", read_only: true },
            ] },
            { name: "filesystem", transport: "stdio", target: "npx -y @modelcontextprotocol/server-filesystem /Users/you/notes", status: "connected", error: null, server_name: null, server_version: null, auto_approve_all: true, tools: [{ name: "read_text_file", description: "Read a file", read_only: true }] },
            { name: "postgres", transport: "stdio", target: "uvx mcp-server-postgres postgresql://localhost/shop", status: "error", error: "Couldn't start \"uvx\": No such file or directory. Check that it is installed and on your PATH.", server_name: null, server_version: null, auto_approve_all: false, tools: [] },
            { name: "browser", transport: "sse", target: "http://localhost:8931/sse", status: "disabled", error: null, server_name: null, server_version: null, auto_approve_all: false, tools: [] },
            { name: "zapier", transport: "http", target: "https://mcp.zapier.com/api/mcp/s/…/mcp", status: "connected", error: null, server_name: "zapier", server_version: "1.0", auto_approve_all: false, signed_in: true, tools: [
              { name: "gmail_send_email", description: "Send an email from Gmail.", read_only: false },
              { name: "google_calendar_create_event", description: "Create a calendar event.", read_only: false },
            ] },
            { name: "notion", transport: "http", target: "https://mcp.notion.com/mcp", status: "error", error: "This server needs you to sign in.", server_name: null, server_version: null, auto_approve_all: false, tools: [], needs_auth: true, signed_in: false },
            { name: "gmail", transport: "stdio", target: "npx -y @gongrzhe/server-gmail-autoauth-mcp", status: "error", error: "Error: OAuth keys file not found.", server_name: null, server_version: null, auto_approve_all: false, tools: [] },
            { name: "slack", transport: "stdio", target: "npx -y @zencoderai/slack-mcp-server", status: "disabled", error: null, server_name: null, server_version: null, auto_approve_all: false, tools: [] },
          ];
        case "mcp_config":
          return {
            path: "~/.config/casylum/mcp.json",
            text: JSON.stringify({
              mcpServers: {
                github: { type: "http", url: "https://api.githubcopilot.com/mcp/" },
                zapier: { plugin: "zapier", type: "http", url: "https://mcp.zapier.com/api/v1/connect" },
                notion: { plugin: "notion", type: "http", url: "https://mcp.notion.com/mcp" },
                gmail: { plugin: "gmail", command: "npx", args: ["-y", "@gongrzhe/server-gmail-autoauth-mcp"] },
                slack: { plugin: "slack", command: "npx", args: ["-y", "@zencoderai/slack-mcp-server"], env: { SLACK_BOT_TOKEN: "xoxb-1" }, disabled: true },
              },
            }),
          };
        case "google_status":
          return { available: true, signed_in: false };
        case "mcp_logs":
          return ["$ uvx mcp-server-postgres postgresql://localhost/shop", "Couldn't start"];
        case "plugin_list":
          return [{ name: "superpowers", display_name: "Superpowers", version: "6.0.0", description: "Core skills library: TDD, debugging, collaboration patterns.", format: "claude", source: "market:superpowers-marketplace/superpowers", marketplace: "superpowers-marketplace", enabled: true, config: {}, dir: "/x", fields: [], contents: mockContents }];
        case "marketplace_list":
          return [mockMarket];
        case "plugin_inspect":
          return args.source.includes("skills") || args.source.includes("market") ? { kind: "marketplace", catalog: mockMarket } : { kind: "plugin", preview: mockPreview };
        case "plugin_inspect_entry":
          return mockPreview;
        case "commands_list":
          return [
            { name: "code-review:code-review", description: "Review the pending changes for bugs", hint: "[pr-number]", kind: "command", source: "code-review" },
            { name: "deploy", description: "Ship the current branch to staging or production", hint: "[env]", kind: "command", source: "project" },
            { name: "github:triage", description: "Triage open issues", hint: "[repo]", kind: "prompt", source: "github" },
            { name: "release-notes", description: "Write release notes from merged changes", hint: "", kind: "skill", source: "project" },
          ];
        case "skills_paths":
          return { global: "~/.casylum/skills", project: "shopfront/.casylum/skills" };
        case "skill_import_files":
          return { imported: [{ name: "code-review-notes", dir: "~/.casylum/skills/code-review-notes", replaced: false }], errors: [] };
        case "skill_read":
          return "---\nname: release-notes\ndescription: Write release notes from merged changes\n---\n\n# Release notes\n\n1. Read the git log since the last tag.\n2. Group changes by area.\n";
        case "fs_list":
          return [
            { name: "src", path: "src", is_dir: true },
            { name: "package.json", path: "package.json", is_dir: false },
            { name: "README.md", path: "README.md", is_dir: false },
          ];
        case "plugin:event|listen":
          return 1;
        default:
          return null;
      }
    },
    { shouldMockEvents: true },
  );
}
