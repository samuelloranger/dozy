// End to end on a throwaway compose project: injected failures must all be caught.
// Windows are seconds instead of hours; ntfy is a local fake.
// Usage: cargo build && bun tests/e2e.ts [--keep-serving]
import { $ } from "bun";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = mkdtempSync(join(tmpdir(), "dozy-e2e-"));
const stacks = join(root, "stacks/dozye2e");
const compose = join(stacks, "compose.yml");
const binary = join(import.meta.dir, "../target/debug/dozy");
const PORT = 7439;

const sleeper = `trap 'exit 0' TERM; while :; do sleep 1; done`;
// name → [command of v2, extra Dockerfile line, expected status, expected reason]
const scenarios: Record<string, [string, string, string, string]> = {
  healthy: [sleeper, "HEALTHCHECK --interval=1s CMD true", "ok", ""],
  noproof: [sleeper, "", "untested", ""],
  crashloop: ["echo KeyError default_theme; exit 1", "", "failed", "restart loop"],
  unhealthy: [sleeper, "HEALTHCHECK --interval=1s --retries=1 CMD false", "failed", "healthcheck unhealthy"],
  memory: ["sleep 4; tail /dev/zero", "", "failed", "out of memory"],
  deadprobe: [sleeper, "", "failed", "probe failing"],
  stopped: [sleeper, "", "stopped", ""],
};

async function build(name: string, tag: string, command: string, extra: string) {
  const dir = join(root, "build", name, tag);
  mkdirSync(dir, { recursive: true });
  await Bun.write(join(dir, "Dockerfile"),
    `FROM docker:cli\nLABEL dozy.e2e=1\nENV V=${tag}\n${extra}\nENTRYPOINT ["sh","-c",${JSON.stringify(command)}]\n`);
  await $`docker build -q --provenance=false -t dozye2e/${name}:${tag} ${dir}`.quiet();
}

const messages: any[] = [];
const ntfy = Bun.serve({ port: 0, async fetch(req) { messages.push(await req.json()); return new Response("{}"); } });
let server: ReturnType<typeof Bun.spawn> | undefined;
let failures = 0;
const check = (label: string, ok: boolean, detail = "") => {
  if (!ok) failures++;
  console.log(`${ok ? "ok  " : "FAIL"} ${label} ${detail}`);
};

try {
  mkdirSync(stacks, { recursive: true });
  let services = "";
  for (const [name, [command, extra]] of Object.entries(scenarios)) {
    await build(name, "v1", sleeper, "");
    await build(name, "v2", command, extra);
    await $`docker tag dozye2e/${name}:v1 dozye2e/${name}:stable`;
    const restart = name === "crashloop" ? "always" : name === "memory" ? '"no"' : "unless-stopped";
    services += `  ${name}:\n    image: dozye2e/${name}:stable\n    restart: ${restart}\n` +
      (name === "memory" ? "    mem_limit: 32m\n    memswap_limit: 32m\n" : "");
  }
  await Bun.write(compose, `name: dozye2e\nservices:\n${services}`);
  await $`docker compose -f ${compose} up -d --pull never`.quiet();

  await Bun.write(join(root, "dozy.toml"), `
stacks_dir = "${join(root, "stacks")}"
data_dir = "${join(root, "data")}"
listen = "127.0.0.1:${PORT}"
interval = "2s"
checkpoints = ["6s", "10s", "20s", "40s"]
digest_at = "00:00"
language = "fr"

[ntfy]
url = "http://127.0.0.1:${ntfy.port}"
topic = "e2e"

[services."dozye2e/deadprobe"]
probe = "http://127.0.0.1:1/health"
`);
  server = Bun.spawn([binary, "--config", join(root, "dozy.toml"), "serve"], {
    stdout: Bun.file(join(root, "dozy.log")), stderr: Bun.file(join(root, "dozy.log")),
  });
  await Bun.sleep(6000);

  for (const name of Object.keys(scenarios)) await $`docker tag dozye2e/${name}:v2 dozye2e/${name}:stable`;
  await $`docker compose -f ${compose} up -d --pull never`.quiet();
  await Bun.sleep(5000);
  await $`docker compose -f ${compose} stop stopped`.quiet();
  await Bun.sleep(65_000);

  const status = await $`${binary} --config ${join(root, "dozy.toml")} status`.text();
  console.log(status);
  const { Database } = await import("bun:sqlite");
  const db = new Database(join(root, "data/dozy.db"), { readonly: true });
  const rows = db.query("select id, key, status, reason, log_excerpt from updates").all() as any[];
  for (const [name, [, , expected, reason]] of Object.entries(scenarios)) {
    const row = rows.filter((r) => r.key === `dozye2e/${name}`);
    check(`${name} → ${expected}`, row.length === 1 && row[0].status === expected && (row[0].reason ?? "") === reason,
      JSON.stringify(row.map((r) => [r.status, r.reason])));
  }
  check("crash log kept as evidence", rows.some((r) => r.key.endsWith("crashloop") && r.log_excerpt?.includes("KeyError")));
  const alerts = messages.filter((m) => m.priority === 4 && m.message.includes("Dozy n’a rien changé"));
  check("one alert per failure", alerts.length === 4, `${alerts.length}`);

  const failed = rows.find((r) => r.key.endsWith("crashloop"));
  for (const path of ["/", "/updates", "/updates?tab=failed", `/update/${failed?.id}`, "/services?tab=blind", "/settings",
    "/assets/style.css", "/assets/owl.svg", "/assets/plex-400.woff2"]) {
    const response = await fetch(`http://127.0.0.1:${PORT}${path}`);
    check(`GET ${path}`, response.status === 200, `${response.status}`);
  }
  const home = await (await fetch(`http://127.0.0.1:${PORT}/api/home`)).json();
  check("home shows the failures first", home.attention?.length === 4, home.attention?.length);
  await $`${binary} --config ${join(root, "dozy.toml")} digest --send`.quiet();
  check("daily message sent", messages.some((m) => m.title === "Dozy : 4 échecs"), messages.at(-1)?.title);
  check("nothing was changed by dozy", (await $`docker compose -f ${compose} ps -a -q`.text()).trim().split("\n").length === 7);

  if (process.argv.includes("--keep-serving")) {
    const out = join(tmpdir(), "dozy-e2e-shots");
    mkdirSync(out, { recursive: true });
    for (const [file, path, size] of [["home", "/", "1440,1100"], ["phone", "/", "500,1500"], ["detail", `/update/${failed?.id}`, "1440,1000"]]) {
      await $`google-chrome --headless=new --disable-gpu --hide-scrollbars --window-size=${size} --screenshot=${out}/${file}.png ${`http://127.0.0.1:${PORT}${path}`}`.quiet();
    }
    console.log("screenshots:", out);
  }
  if (failures) console.log(await Bun.file(join(root, "dozy.log")).text());
} catch (error) {
  failures++;
  console.log("FAIL the test stopped:", String(error));
} finally {
  server?.kill();
  ntfy.stop(true);
  await $`docker compose -f ${compose} down -t 2`.quiet().nothrow();
  for (const name of Object.keys(scenarios)) {
    await $`docker rmi -f dozye2e/${name}:v1 dozye2e/${name}:v2 dozye2e/${name}:stable`.quiet().nothrow();
  }
  await $`docker image prune -f --filter label=dozy.e2e=1`.quiet().nothrow();
  rmSync(root, { recursive: true, force: true });
  console.log(failures ? `${failures} check(s) failed` : "all checks passed");
  process.exitCode = failures ? 1 : 0;
}
