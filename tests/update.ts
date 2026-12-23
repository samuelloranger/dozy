// End to end of everything that changes Docker, on a throwaway project and registry:
// apply, wait, ripen, roll back, keep the old image through a prune, dependents, webhook,
// the page's buttons, and Dozy being stopped or killed in the middle of a change.
// Usage: cargo build && bun tests/update.ts
import { $ } from "bun";
import { Database } from "bun:sqlite";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const root = mkdtempSync(join(tmpdir(), "dozy-upd-"));
const stacks = join(root, "stacks");
const binary = join(import.meta.dir, "../target/debug/dozy");
const toml = join(root, "dozy.toml");
const [REG, PORT] = [5055, 7438];
const sleeper = `trap 'exit 0' TERM; while :; do sleep 1; done`;
const stubborn = `trap '' TERM; while :; do sleep 1; done`; // makes a recreation take its whole grace period
const ref = (name: string, tag = "latest") => `localhost:${REG}/dozye2e/${name}:${tag}`;

// name → [command of the old image, command of the new one, old version, new version]
const images: Record<string, [string, string, string, string]> = {
  good: [sleeper, sleeper, "1.0.0", "1.1.0"],
  broken: [sleeper, "exit 1", "1.0.0", "1.1.0"],
  brokendata: [sleeper, "exit 1", "1.0.0", "1.1.0"],
  stale: [sleeper, sleeper, "1.0.0", "1.1.0"],
  major: [sleeper, sleeper, "1.0.0", "2.0.0"],
  frozen: [sleeper, sleeper, "1.0.0", "1.1.0"],
  owner: [sleeper, sleeper, "1.0.0", "1.1.0"],
  hooked: [sleeper, sleeper, "1.0.0", "1.1.0"],
  grace: [sleeper, sleeper, "1.0.0", "1.1.0"],
  slow: [stubborn, sleeper, "1.0.0", "1.1.0"],
  killed: [stubborn, sleeper, "1.0.0", "1.1.0"],
  ondemand: [sleeper, sleeper, "1.0.0", "1.1.0"],
};

async function build(name: string, tag: string, command: string, version: string) {
  const dir = join(root, "build", name, tag);
  mkdirSync(dir, { recursive: true });
  await Bun.write(join(dir, "Dockerfile"),
    `FROM docker:cli\nLABEL dozy.e2e=1 org.opencontainers.image.version=${version}\nENV V=${name}-${tag}\n` +
    `HEALTHCHECK --interval=1s CMD true\nENTRYPOINT ["sh","-c",${JSON.stringify(command)}]\n`);
  await $`docker build -q --provenance=false -t ${ref(name)} ${dir}`.quiet();
  await $`docker push -q ${ref(name)}`.quiet();
  return (await $`docker image inspect ${ref(name)} --format ${"{{.Id}}"}`.text()).trim();
}

const messages: any[] = [];
const ntfy = Bun.serve({ port: 0, async fetch(req) { messages.push(await req.json()); return new Response("{}"); } });
let server: ReturnType<typeof Bun.spawn> | undefined;
const logs: string[] = [];
function start() {
  const log = join(root, `dozy-${logs.length}.log`);
  logs.push(log);
  server = Bun.spawn([binary, "--config", toml, "serve"], { stdout: Bun.file(log), stderr: Bun.file(log) });
}
const allLogs = async () => (await Promise.all(logs.map((l) => Bun.file(l).text().catch(() => "")))).join("\n---\n");

let failures = 0;
const check = (label: string, ok: boolean, detail: unknown = "") => {
  if (!ok) failures++;
  console.log(`${ok ? "ok  " : "FAIL"} ${label} ${ok ? "" : JSON.stringify(detail)}`);
};
const dozy = (...args: string[]) => $`${binary} --config ${toml} ${args}`.text();
const rows = () => {
  const db = new Database(join(root, "data/dozy.db"), { readonly: true });
  const all = db.query("select id, key, status, reason, origin, last_error from updates order by id").all() as any[];
  db.close();
  return all;
};
const latest = (key: string) => rows().filter((r) => r.key === key).at(-1);
const running = async (project: string, service: string) => {
  const id = (await $`docker compose -p ${project} ps -aq ${service}`.text()).trim().split("\n")[0];
  const [image, state, cid, network, started] = (await $`docker inspect ${id} --format ${"{{.Image}} {{.State.Status}} {{.Id}} {{.HostConfig.NetworkMode}} {{.State.StartedAt}}"}`.text()).trim().split(" ");
  return { image, state, cid, network, started };
};
const holds = async () => (await $`docker ps -a --filter label=dozy.hold=1 --format ${"{{.Names}}"}`.text()).trim().split("\n").filter((n) => n.includes("dozye2e"));
const url = (path: string) => `http://127.0.0.1:${PORT}${path}`;
const page = async (path: string) => (await fetch(url(path))).text();
const csrf = async () => (await page("/settings")).match(/name="csrf" value="([0-9a-f]+)"/)?.[1] ?? "";
const post = (path: string, fields: Record<string, string>) =>
  fetch(url(path), { method: "POST", redirect: "manual", headers: { "content-type": "application/x-www-form-urlencoded" }, body: new URLSearchParams(fields).toString() });

const main = join(stacks, "dozye2e/compose.yml");
const hook = join(stacks, "dozyhook/compose.yml");
const bad = join(stacks, "dozybad/compose.yml");
try {
  await $`docker rm -f dozye2e-registry`.quiet().nothrow();
  await $`docker run -d --name dozye2e-registry -p 127.0.0.1:${REG}:5000 registry:2`.quiet();
  await Bun.sleep(1500);
  const old: Record<string, string> = {};
  const next: Record<string, string> = {};
  for (const [name, [command, , from]] of Object.entries(images)) old[name] = await build(name, "v1", command, from);
  // A version written in the compose file: 1.0.0 runs, 1.1.0 exists.
  for (const tag of ["1.0.0", "1.1.0"]) {
    await $`docker tag ${old.good} ${ref("pinned", tag)}`;
    await $`docker push -q ${ref("pinned", tag)}`.quiet();
  }

  for (const project of ["dozye2e", "dozyhook", "dozybad"]) mkdirSync(join(stacks, project), { recursive: true });
  let services = "";
  for (const name of Object.keys(images).filter((n) => n !== "hooked")) {
    services += `  ${name}:\n    image: ${ref(name)}\n    restart: unless-stopped\n`;
    if (name === "slow" || name === "killed") services += "    stop_grace_period: 20s\n";
  }
  services += `  pinned:\n    image: ${ref("pinned", "1.0.0")}\n    restart: unless-stopped\n`;
  services += `  client:\n    image: ${ref("good")}\n    network_mode: "service:owner"\n    restart: unless-stopped\n`;
  await Bun.write(main, `name: dozye2e\nservices:\n${services}`);
  // As an app with a migration: a one-shot job (which Docker will call unhealthy) before the service.
  await Bun.write(hook, `name: dozyhook\nservices:\n  job:\n    image: ${ref("hooked")}\n    entrypoint: ["sh", "-c", "sleep 3"]\n    restart: "no"\n  web:\n    image: ${ref("hooked")}\n    restart: unless-stopped\n    depends_on:\n      job: { condition: service_completed_successfully }\n`);
  await Bun.write(bad, `name: dozybad\nservices:\n  web:\n    image: ${ref("never-pushed")}\n`);
  await $`docker compose -f ${main} up -d`.quiet();
  await $`docker compose -f ${hook} up -d`.quiet();

  mkdirSync(join(root, "backups/db"), { recursive: true });
  writeFileSync(join(root, "backups/db/brokendata_today.dump"), "dump");
  const token = "arc_wh_" + "a1".repeat(32);
  const badToken = "arc_wh_" + "b2".repeat(32);
  const sha = (t: string) => new Bun.CryptoHasher("sha256").update(t).digest("hex");
  await Bun.write(toml, `
stacks_dir = "${stacks}"
data_dir = "${join(root, "data")}"
listen = "127.0.0.1:${PORT}"
interval = "2s"
checkpoints = ["10s", "14s", "20s", "30s"]
digest_at = "00:00"
default_lane = "auto"
backup_dir = "${join(root, "backups")}"
backup_command = ["sh", "-c", "sleep 3; test -f ${join(root, "dump-works")} && echo dump > ${join(root, "backups/db/stale_now.dump")}; exit 1"]

[ntfy]
url = "http://127.0.0.1:${ntfy.port}"
topic = "e2e"

[[webhooks]]
name = "hook"
token_sha256 = "${sha(token)}"
project = "dozyhook"
services = ["job", "web"]

[[webhooks]]
name = "badhook"
token_sha256 = "${sha(badToken)}"
project = "dozybad"
services = ["web"]

[services."dozye2e/frozen"]
lane = "never"
[services."dozye2e/brokendata"]
backup = "db/brokendata_"
[services."dozye2e/stale"]
backup = "db/stale_"
[services."dozye2e/grace"]
min_age = "40s"
[services."dozye2e/slow"]
lane = "ask"
[services."dozye2e/killed"]
lane = "ask"
[services."dozye2e/ondemand"]
lane = "ask"
`);
  start();
  await Bun.sleep(5000);

  const publish = async (name: string) => {
    const [, command, , to] = images[name];
    // `docker build -t` deletes the image that loses its tag (a `pull` does not): keep a second name meanwhile.
    await $`docker tag ${old[name]} dozye2e-keep/${name}:v1`;
    next[name] = await build(name, "v2", command, to);
    await $`docker tag dozye2e-keep/${name}:v1 ${ref(name)}`;
    await $`docker rmi dozye2e-keep/${name}:v1`.quiet();
    // Forget the new image locally, as on a server that has not seen it.
    await $`docker rmi ${"localhost:" + REG + "/dozye2e/" + name + "@" + next[name]}`.quiet().nothrow();
  };
  for (const name of Object.keys(images).filter((n) => n !== "ondemand")) await publish(name);

  const dry = await dozy("update", "--dry-run");
  console.log(dry.trim());
  check("dry run changes nothing", (await running("dozye2e", "good")).image === old.good && rows().length === 0, rows());

  console.log((await dozy("update")).trim());
  await Bun.sleep(45_000);

  check("good: applied then healthy", (await running("dozye2e", "good")).image === next.good && latest("dozye2e/good")?.status === "ok", latest("dozye2e/good"));
  check("broken stateless: previous image back", (await running("dozye2e", "broken")).image === old.broken && latest("dozye2e/broken")?.status === "rolled_back", latest("dozye2e/broken"));
  check("broken with data: left alone for the owner", (await running("dozye2e", "brokendata")).image === next.brokendata && latest("dozye2e/brokendata")?.status === "failed", latest("dozye2e/brokendata"));
  check("stale backup: not applied", (await running("dozye2e", "stale")).image === old.stale && latest("dozye2e/stale")?.reason === "no fresh backup", latest("dozye2e/stale"));
  check("major version: waits", (await running("dozye2e", "major")).image === old.major && latest("dozye2e/major")?.status === "pending", latest("dozye2e/major"));
  check("never lane: untouched", (await running("dozye2e", "frozen")).image === old.frozen && !latest("dozye2e/frozen"));
  check("webhook services are skipped by the daily run", (await running("dozyhook", "web")).image === old.hooked);
  const [owner, client] = [await running("dozye2e", "owner"), await running("dozye2e", "client")];
  check("network dependent follows its owner", owner.image === next.owner && client.state === "running" && client.network === `container:${owner.cid}`, [owner, client]);
  check("tag of a waiting image still points at what runs", (await $`docker image inspect ${ref("major")} --format ${"{{.Id}}"}`.text()).trim() === old.major);
  check("holds released after a healthy verdict", !(await holds()).some((n) => n.endsWith("_good")), await holds());
  check("a young image waits", (await running("dozye2e", "grace")).image === old.grace && latest("dozye2e/grace")?.reason === "maturing", latest("dozye2e/grace"));
  check("newer version of a written tag is reported", (await page("/services?tab=newer")).includes("1.1.0"));

  const again = await dozy("update");
  check("a rolled back image is not proposed again", !again.includes("dozye2e/broken ") && (await running("dozye2e", "broken")).image === old.broken, again);
  check("the image is applied once it has aged", (await running("dozye2e", "grace")).image === next.grace, latest("dozye2e/grace"));
  check("the same waiting image is not recorded twice", rows().filter((r) => r.key === "dozye2e/major").length === 1);

  // --- the page's buttons ---
  const token_ = await csrf();
  check("form without the right token is refused", (await post("/check", { csrf: "wrong" })).status === 403);
  await publish("ondemand");
  check("check now is accepted", (await post("/check", { csrf: token_ })).status === 303);
  await Bun.sleep(8000);
  check("check now records without applying", (await running("dozye2e", "ondemand")).image === old.ondemand && latest("dozye2e/ondemand")?.status === "pending", latest("dozye2e/ondemand"));

  const stale = latest("dozye2e/stale");
  await post(`/update/${stale.id}/apply`, { csrf: token_ });
  check("a refused apply says why on the page", (await page(`/update/${stale.id}`)).includes("pas de sauvegarde récente"));
  check("the page offers to back up first", (await page(`/update/${stale.id}`)).includes("Sauvegarder puis appliquer"));
  check("nothing shown as applied before it is", !/Appliquée|Points de contrôle/.test(await page(`/update/${stale.id}`)));
  await post(`/update/${stale.id}/backup`, { csrf: token_ });
  await Bun.sleep(5000);
  check("a backup that leaves no dump refuses the update", (await running("dozye2e", "stale")).image === old.stale && (await page(`/update/${stale.id}`)).includes("la sauvegarde a échoué"), latest("dozye2e/stale"));
  writeFileSync(join(root, "dump-works"), "");
  await post(`/update/${stale.id}/backup`, { csrf: token_ });
  check("the page says the backup is running", (await page(`/update/${stale.id}`)).includes("Sauvegarde en cours"));
  await Bun.sleep(9000);
  check("backed up, then applied", (await running("dozye2e", "stale")).image === next.stale && latest("dozye2e/stale")?.status === "watching", latest("dozye2e/stale"));
  check("the failure reported by the backup job is announced", messages.some((m) => m.title === "Dozy : sauvegarde incomplète"), messages.map((m) => m.title));

  const major = latest("dozye2e/major");
  check("approve from the page", (await post(`/update/${major.id}/apply`, { csrf: token_ })).status === 303);
  await Bun.sleep(5000);
  check("approved version runs and is watched", (await running("dozye2e", "major")).image === next.major && latest("dozye2e/major")?.status === "watching", latest("dozye2e/major"));
  await $`docker image prune -a -f --filter label=dozy.e2e=1`.quiet();
  await dozy("rollback", String(major.id));
  check("previous image survived the prune, rollback works", (await running("dozye2e", "major")).image === old.major && latest("dozye2e/major")?.status === "rolled_back", latest("dozye2e/major"));

  const service = await page("/service/dozye2e/good");
  check("service page shows its journal and buttons", service.includes("Journal") && service.includes("Redémarrer"));
  const before = (await running("dozye2e", "good")).started;
  await post("/service/dozye2e/good/restart", { csrf: token_ });
  check("restart from the page", (await running("dozye2e", "good")).started !== before);
  const found = await page("/services?q=grac");
  check("search keeps only what matches", found.includes("/service/dozye2e/grace") && !found.includes("/service/dozye2e/good"));
  check("unknown service is refused", (await fetch(url("/service/dozye2e/nope"))).status === 404);
  check("health answers", (await fetch(url("/healthz"))).status === 200);

  // --- webhooks ---
  check("unknown webhook token", (await post("/api/webhooks/trigger/arc_wh_nope", {})).status === 404);
  check("webhook accepted", (await post(`/api/webhooks/trigger/${token}`, {})).status === 202);
  await post(`/api/webhooks/trigger/${badToken}`, {});
  await Bun.sleep(20_000);
  check("webhook deployed the new image", (await running("dozyhook", "web")).image === next.hooked);
  const deploys = await page("/updates?tab=deploys");
  check("a finished one-shot job is noted as done, never as a failure", rows().filter((r) => r.key === "dozyhook/job").map((r) => r.status).join() === "done", rows().filter((r) => r.key.startsWith("dozyhook")));
  check("no alert for it", !messages.some((m) => m.message.startsWith("dozyhook/job")), messages.map((m) => m.message));
  check("deploys, failed ones included, are on the page", deploys.includes("badhook") && deploys.includes("Échec") && deploys.includes("Déployé"));
  check("deploy announced", messages.some((m) => m.title === "Dozy : déploiement réussi"), messages.map((m) => m.title));
  check("rollback announced", messages.some((m) => m.message.includes("L’ancienne image est remise")), messages.map((m) => m.message));

  // --- stopped in the middle of a change ---
  const slow = latest("dozye2e/slow");
  await post(`/update/${slow.id}/apply`, { csrf: token_ });
  await Bun.sleep(4000);
  const asked = Date.now();
  server!.kill("SIGTERM");
  await server!.exited;
  const waited = (Date.now() - asked) / 1000;
  const slowNow = await running("dozye2e", "slow");
  check("a stop waits for the change in progress", waited > 8 && slowNow.image === next.slow && slowNow.state === "running" && latest("dozye2e/slow")?.status === "watching", { waited, slowNow, row: latest("dozye2e/slow") });

  start();
  await Bun.sleep(4000);
  const killed = latest("dozye2e/killed");
  await post(`/update/${killed.id}/apply`, { csrf: await csrf() });
  await Bun.sleep(4000);
  server!.kill(9);
  await $`pkill -9 -f ${"up -d --no-deps --pull never killed"}`.quiet().nothrow();
  await Bun.sleep(25_000); // the daemon finishes stopping the old container on its own
  const down = await running("dozye2e", "killed").catch(() => ({ state: "gone", image: "" }));
  start();
  await Bun.sleep(30_000);
  const back = await running("dozye2e", "killed");
  const row = latest("dozye2e/killed");
  check("after a kill the service runs again", back.state === "running", { down, back, row });
  check("and the update says what happened", (row.status === "failed" && row.reason === "interrupted" && back.image === old.killed) || (["watching", "ok"].includes(row.status) && back.image === next.killed), { back, row });

  // --- settings ---
  const saving = await csrf();
  check("a bad setting is refused", (await post("/settings/updates", { csrf: saving, update_at: "25:99", digest_at: "07:00", default_lane: "auto", min_age: "0s", auto_rollback: "yes" })).status === 422);
  check("a setting is saved", (await post("/settings/updates", { csrf: saving, update_at: "", digest_at: "00:00", default_lane: "ask", min_age: "3d", auto_rollback: "yes" })).status === 200);
  const exited = await Promise.race([server!.exited.then(() => true), Bun.sleep(30_000).then(() => false)]);
  check("Dozy stops cleanly to apply it", exited);
  start();
  await Bun.sleep(4000);
  check("the new setting is in force", (await page("/settings")).includes('value="3d"'));
  check("the registry was asked, not pulled around", !(await allLogs()).includes("asking the registry failed"));
  if (failures) console.log(await allLogs());
} catch (error) {
  failures++;
  console.log("FAIL the test stopped:", String((error as any).stderr ?? error));
  console.log(await allLogs());
} finally {
  server?.kill(9);
  ntfy.stop(true);
  for (const file of [main, hook]) await $`docker compose -f ${file} down -t 1 --remove-orphans`.quiet().nothrow();
  for (const name of await holds()) if (name) await $`docker rm -f -v ${name}`.quiet().nothrow();
  await $`docker rm -f -v dozye2e-registry`.quiet().nothrow();
  for (const name of Object.keys(images)) await $`docker rmi -f ${ref(name)}`.quiet().nothrow();
  for (const tag of ["1.0.0", "1.1.0"]) await $`docker rmi -f ${ref("pinned", tag)}`.quiet().nothrow();
  await $`docker image prune -a -f --filter label=dozy.e2e=1`.quiet().nothrow();
  rmSync(root, { recursive: true, force: true });
  console.log(failures ? `${failures} check(s) failed` : "all checks passed");
  process.exitCode = failures ? 1 : 0;
}
