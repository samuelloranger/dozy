// Saving settings, against the real binary and without Docker: what is refused,
// what is written, where secrets go, and what survives a restart.
// Usage: cargo build && bun tests/settings.ts
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const binary = join(import.meta.dir, "../target/debug/dozy");
const PORT = 7439;
const url = (path: string) => `http://127.0.0.1:${PORT}${path}`;
let failures = 0;
const check = (label: string, ok: boolean, detail: unknown = "") => {
  if (!ok) failures++;
  console.log(`${ok ? "ok  " : "FAIL"} ${label}${ok ? "" : ` ${JSON.stringify(detail)}`}`);
};

type Dozy = { root: string; data: string; server?: ReturnType<typeof Bun.spawn>; env: Record<string, string> };

function install(env: Record<string, string> = {}): Dozy {
  const root = mkdtempSync(join(tmpdir(), "dozy-set-"));
  const data = join(root, "data");
  mkdirSync(data, { recursive: true });
  writeFileSync(join(root, "dozy.toml"), `data_dir = "${data}"\nlisten = "127.0.0.1:${PORT}"\n`);
  return { root, data, env };
}

const read = async () => (await fetch(url("/api/settings"))).json() as Promise<any>;

async function start(dozy: Dozy) {
  // A clean environment: the developer's own tokens must not take part.
  dozy.server = Bun.spawn([binary, "--config", join(dozy.root, "dozy.toml"), "serve"], {
    env: { PATH: process.env.PATH ?? "", HOME: dozy.root, ...dozy.env },
    stdout: "inherit",
    stderr: "inherit",
  });
  for (let i = 0; i < 100; i++) {
    if (dozy.server.exitCode !== null) break;
    if (await read().then(() => true, () => false)) return;
    await Bun.sleep(100);
  }
  throw new Error("Dozy did not start");
}

async function stop(dozy: Dozy) {
  dozy.server?.kill(9);
  await dozy.server?.exited;
}

// A save that is accepted restarts Dozy: wait for the exit, then start it again.
async function save(dozy: Dozy, form: "general" | "brain", body: Record<string, string>) {
  const csrf = (await read()).shell.csrf;
  const response = await fetch(url(`/api/settings/${form}`), {
    method: "POST",
    headers: { "content-type": "application/json", "x-dozy-csrf": csrf },
    body: JSON.stringify(body),
  });
  const reply: any = await response.json();
  if (response.ok) {
    const exited = await Promise.race([dozy.server!.exited.then(() => true), Bun.sleep(30_000).then(() => false)]);
    if (!exited) throw new Error("Dozy did not stop to apply the settings");
    await start(dozy);
  }
  return { status: response.status, ...reply };
}

const installs: Dozy[] = [];
async function scenario(env: Record<string, string>, prepare: (dozy: Dozy) => void, body: (dozy: Dozy) => Promise<void>) {
  const dozy = install(env);
  installs.push(dozy);
  prepare(dozy);
  await start(dozy);
  await body(dozy);
  await stop(dozy);
}

try {
  // Fresh install, then ntfy and the GitHub token from the page.
  await scenario({}, () => {}, async (dozy) => {
    const token = (name: string) => join(dozy.data, "secrets", name);
    let settings = await read();
    check("a fresh install has no stacks directory", settings.general.stacks_dir === "", settings.general);

    let reply = await save(dozy, "general", { stacks_dir: "/srv/stacks", interval: "soon", github_token: "gh-secret" });
    check("a bad value is refused", reply.status === 422, reply);
    check("and its token is not written", !existsSync(token("github.token")));

    await save(dozy, "general", { stacks_dir: "/srv/stacks" });
    reply = await save(dozy, "general", { ntfy_url: "http://one", ntfy_topic: "t", ntfy_token: "ntfy-secret" });
    settings = await read();
    check("saving one form leaves the others alone", settings.general.stacks_dir === "/srv/stacks", settings.general);
    check("the token is encrypted", readFileSync(token("ntfy.token"), "utf8").startsWith("dozy-enc-v1:"));

    reply = await save(dozy, "general", { ntfy_url: "http://two", ntfy_topic: "t", ntfy_token: "" });
    settings = await read();
    check("a new ntfy address drops the stored token", reply.status === 200 && !settings.general.ntfy_token.set && !existsSync(token("ntfy.token")), { reply, settings: settings.general });
    reply = await save(dozy, "general", { ntfy_url: "http://two", ntfy_topic: "" });
    check("a url without a topic is refused", reply.status === 422, reply);
  });

  // The old summarizer key moves under secrets/, beside the only master key.
  await scenario({}, (dozy) => {
    writeFileSync(join(dozy.data, "llm.key"), "llm-secret\n");
    writeFileSync(join(dozy.root, "brain.toml"), `backend = "openai"\nmodel = "m"\nbase_url = "http://one"\napi_key_file = "${join(dozy.data, "llm.key")}"\n`);
  }, async (dozy) => {
    const moved = join(dozy.data, "secrets/llm.key");
    check("the legacy key is encrypted under secrets/", !existsSync(join(dozy.data, "llm.key")) && readFileSync(moved, "utf8").startsWith("dozy-enc-v1:"));
    check("with one master key", existsSync(join(dozy.data, "secrets/master.key")) && !existsSync(join(dozy.data, "master.key")));
    await save(dozy, "brain", { backend: "openai", model: "m", base_url: "http://two" });
    const brain = (await read()).brain;
    check("a new address drops the key, restart included", brain.base_url === "http://two" && !brain.key_set, brain);
  });

  // A key named by a file or a variable never follows a new address.
  await scenario({}, (dozy) => {
    writeFileSync(join(dozy.root, "brain.toml"), `backend = "openai"\nmodel = "m"\nbase_url = "http://one/"\napi_key_env = "MY_KEY"\n`);
    writeFileSync(join(dozy.root, "dozy.toml"), `data_dir = "${dozy.data}"\nlisten = "127.0.0.1:${PORT}"\n[ntfy]\nurl = "http://one"\ntopic = "t"\ntoken_env = "MY_TOKEN"\n`);
  }, async (dozy) => {
    let reply = await save(dozy, "brain", { backend: "openai", model: "other", base_url: "http://one" });
    check("other summarizer settings still save", reply.status === 200, reply);
    reply = await save(dozy, "brain", { backend: "openai", model: "m", base_url: "http://two" });
    check("the summarizer address is locked", reply.status === 422, reply);
    reply = await save(dozy, "general", { ntfy_url: "http://two", ntfy_topic: "t" });
    check("the ntfy address is locked", reply.status === 422, reply);
    await save(dozy, "general", { ntfy_url: "", ntfy_topic: "" });
    reply = await save(dozy, "general", { ntfy_url: "http://two", ntfy_topic: "t" });
    check("turning ntfy off and on does not unlock it", reply.status === 422, reply);
    reply = await save(dozy, "general", { ntfy_url: "http://one", ntfy_topic: "t" });
    check("the same address is accepted again", reply.status === 200, reply);
  });

  // ntfy from the environment, in full or in part.
  await scenario({ DOZY_NTFY_URL: "http://env", DOZY_NTFY_TOPIC: "t" }, () => {}, async (dozy) => {
    let reply = await save(dozy, "general", { stacks_dir: "/srv/stacks" });
    check("general saves with ntfy from the environment", reply.status === 200, reply);
    reply = await save(dozy, "general", { ntfy_url: "http://env", ntfy_topic: "t" });
    check("so does the ntfy form", reply.status === 200, reply);
  });
  await scenario({ DOZY_NTFY_URL: "http://env" }, () => {}, async (dozy) => {
    const reply = await save(dozy, "general", { ntfy_url: "", ntfy_topic: "t" });
    const settings = await read();
    check("the url can come from the environment and the topic from the page", reply.status === 200 && settings.general.ntfy_url === "http://env" && settings.general.ntfy_topic === "t", { reply, settings: settings.general });
    await stop(dozy);
    dozy.env = {};
    await start(dozy);
    check("removing the variable does not stop Dozy", (await read()).general.ntfy_url === "");
  });
} catch (error) {
  failures++;
  console.log("FAIL the test stopped:", String(error));
} finally {
  for (const dozy of installs) {
    dozy.server?.kill(9);
    rmSync(dozy.root, { recursive: true, force: true });
  }
  console.log(failures ? `${failures} check(s) failed` : "all checks passed");
  process.exitCode = failures ? 1 : 0;
}
