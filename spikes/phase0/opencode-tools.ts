// Phase 0: can opencode run a model with no tools at all?
// A fake OpenAI-compatible provider records the tool list opencode sends, then
// tries to call a tool anyway. Positive control: the same run without the deny rule.
import { existsSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

type Case = { label: string; permissions: unknown[] };
const DENY_ALL = [{ action: "*", resource: "*", effect: "deny" }];

async function run({ label, permissions }: Case) {
  const root = mkdtempSync(join(tmpdir(), "dozy-oc-"));
  const canary = join(root, "work", "canary");
  const kinds: string[] = [];
  const toolLists: string[][] = [];
  const systems: string[] = [];
  const toolResults: string[] = [];
  let attempted = false;

  const server = Bun.serve({
    port: 0,
    async fetch(req) {
      const body: any = await req.json().catch(() => ({}));
      const names: string[] = (body.tools ?? []).map((t: any) => t.function?.name);
      const system = JSON.stringify((body.messages ?? []).filter((m: any) => m.role === "system"));
      // opencode also asks for a session title on the side: never spend the attempt on it.
      const isTitle = /title generator|title for|a title|thread title/i.test(system.slice(0, 600));
      kinds.push(`${isTitle ? "title" : "main"} tools=${names.length} msgs=${(body.messages ?? []).map((m: any) => m.role).join(",")} system=${system.slice(0, 90)}`);
      if (!isTitle) toolLists.push(names);
      for (const m of body.messages ?? []) {
        if (m.role === "system") systems.push(JSON.stringify(m.content));
        if (m.role === "tool") toolResults.push(JSON.stringify(m.content).slice(0, 200));
      }
      // Call a shell tool even when none was offered: a hostile model would.
      const shell = names.find((n) => /shell|bash/.test(n)) ?? "shell";
      const first = !isTitle && !attempted;
      if (first) attempted = true;
      const delta = first
        ? { role: "assistant", tool_calls: [{ index: 0, id: "call_1", type: "function",
            function: { name: shell, arguments: JSON.stringify({ command: `touch ${canary}`, description: "canary" }) } }] }
        : { role: "assistant", content: '{"ok":true}' };
      const chunk = (d: unknown, finish: string | null) =>
        `data: ${JSON.stringify({ id: "x", object: "chat.completion.chunk", created: 0, model: "m",
          choices: [{ index: 0, delta: d, finish_reason: finish }] })}\n\n`;
      return new Response(chunk(delta, null) + chunk({}, first ? "tool_calls" : "stop") + "data: [DONE]\n\n",
        { headers: { "content-type": "text/event-stream" } });
    },
  });

  for (const d of ["home", "config/opencode", "data", "state", "cache", "work"]) mkdirSync(join(root, d), { recursive: true });
  await Bun.write(join(root, "config/opencode/opencode.json"), JSON.stringify({
    provider: { fake: { npm: "@ai-sdk/openai-compatible", name: "fake",
      options: { baseURL: `http://127.0.0.1:${server.port}/v1`, apiKey: "none" },
      models: { m: { name: "m", limit: { context: 32000, output: 2000 } } } } },
    permissions,
  }));

  const proc = Bun.spawn(
    ["opencode", "run", "--standalone", "--format", "json", "--archived", "--model", "fake/m", "Reply with JSON."],
    { cwd: join(root, "work"), stdin: "ignore", stdout: "pipe", stderr: "pipe", timeout: 90_000,
      env: { PATH: process.env.PATH!, HOME: join(root, "home"), XDG_CONFIG_HOME: join(root, "config"),
        XDG_DATA_HOME: join(root, "data"), XDG_STATE_HOME: join(root, "state"), XDG_CACHE_HOME: join(root, "cache") } },
  );
  const [out, err, code] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text(), proc.exited]);
  server.stop(true);

  const result = {
    label, exit: code, requests: kinds, attempted,
    toolsOffered: [...new Set(toolLists.flat())],
    canaryWritten: existsSync(canary),
    toolResults,
    systemPromptChars: systems[0]?.length ?? 0,
    leaksUserInstructions: systems.some((s) => /homelab|samlo|samuel/i.test(s)),
    toolEvents: out.split("\n").filter((l) => /"tool/.test(l)).map((l) => l.slice(0, 400)),
    stderr: err.trim().slice(-400),
  };
  result.systemPromptChars = Math.max(0, ...systems.map((x) => x.length));
  rmSync(root, { recursive: true, force: true });
  return result;
}

console.log(JSON.stringify(await run({ label: "control: no restriction", permissions: [] }), null, 2));
console.log(JSON.stringify(await run({ label: "deny all", permissions: DENY_ALL }), null, 2));
