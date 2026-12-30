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

async function build(name: string, tag: string, command: string, version: string, imageTag = "latest") {
  const dir = join(root, "build", name, tag);
  mkdirSync(dir, { recursive: true });
  await Bun.write(join(dir, "Dockerfile"),
    `FROM docker:cli\nLABEL dozy.e2e=1 org.opencontainers.image.version=${version}\nENV V=${name}-${tag}\n` +
    `HEALTHCHECK --interval=1s CMD true\nENTRYPOINT ["sh","-c",${JSON.stringify(command)}]\n`);
  await $`docker build -q --provenance=false -t ${ref(name, imageTag)} ${dir}`.quiet();
  await $`docker push -q ${ref(name, imageTag)}`.quiet();
  return (await $`docker image inspect ${ref(name, imageTag)} --format ${"{{.Id}}"}`.text()).trim();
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
  const all = db.query("select id, key, status, reason, origin, last_error, verify_verdict, verify_reason, verify_recommend_rollback from updates order by id").all() as any[];
  db.close();
  return all;
};
const latest = (key: string) => rows().filter((r) => r.key === key).at(-1);
const running = async (project: string, service: string) => {
  const id = (await $`docker compose -p ${project} ps -aq ${service}`.text()).trim().split("\n")[0];
  const [image, state, cid, network, started] = (await $`docker inspect ${id} --format ${"{{.Image}} {{.State.Status}} {{.Id}} {{.HostConfig.NetworkMode}} {{.State.StartedAt}}"}`.text()).trim().split(" ");
  return { image, state, cid, network, started };
};
const holds = async () => (await $`docker ps -a --filter label=dozy.hold=1 --format ${"{{.Names}}"}`.text()).trim().split("\n").filter((n) => n.includes("dozye2e") || n.includes("dozyhook"));
const url = (path: string) => `http://127.0.0.1:${PORT}${path}`;
const read = async (path: string) => (await fetch(url(path))).json();
const csrf = async () => (await read("/api/settings")).shell?.csrf ?? "";
const trigger = (name: string, token: string) => fetch(url(`/api/webhooks/trigger/${name}`), {
  method: "POST",
  headers: { "x-dozy-token": token },
});
const post = (path: string, token?: string, body?: unknown) =>
  fetch(url(path), {
    method: "POST",
    headers: {
      ...(token ? { "x-dozy-csrf": token } : {}),
      ...(body !== undefined ? { "content-type": "application/json" } : {}),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });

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
  // A version written in the compose file: 1.0.0 runs, 1.1.0 exists as a different image.
  const oldPinned = await build("pinned", "1.0.0", sleeper, "1.0.0", "1.0.0");
  const nextPinned = await build("pinned", "1.1.0", sleeper, "1.1.0", "1.1.0");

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
verification_window = "1m"
digest_at = "00:00"
default_lane = "auto"
# the test images have no release notes
unknown_risk = "never"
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

[services."dozye2e/broken"]
auto_rollback = true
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
  check("good: verification verdict is healthy", latest("dozye2e/good")?.verify_verdict === "healthy", latest("dozye2e/good"));
  check("broken stateless, opted in: previous image back", (await running("dozye2e", "broken")).image === old.broken && latest("dozye2e/broken")?.status === "rolled_back" && latest("dozye2e/broken")?.verify_verdict === "failed", latest("dozye2e/broken"));
  check("broken with data, no opt-in: left alone, rollback recommended", (await running("dozye2e", "brokendata")).image === next.brokendata && latest("dozye2e/brokendata")?.status === "failed" && latest("dozye2e/brokendata")?.verify_recommend_rollback === 1, latest("dozye2e/brokendata"));
  const homeCard = (await read("/api/home")).attention.find((item: any) => item.key === "dozye2e/brokendata");
  check("home card offers rollback directly with the restored version", homeCard?.can_rollback === true && homeCard?.restore_version === "1.0.0" && homeCard?.verification?.recommend_rollback === true, homeCard);
  check("rollback from home with a reason", (await post(`/api/update/${homeCard.id}/rollback`, await csrf(), { reason: "e2e home rollback" })).status === 204);
  await Bun.sleep(6000);
  check("home rollback restored the previous image", (await running("dozye2e", "brokendata")).image === old.brokendata && latest("dozye2e/brokendata")?.status === "rolled_back", latest("dozye2e/brokendata"));
  check("stale backup: not applied", (await running("dozye2e", "stale")).image === old.stale && latest("dozye2e/stale")?.reason === "no fresh backup", latest("dozye2e/stale"));
  check("major version: waits", (await running("dozye2e", "major")).image === old.major && latest("dozye2e/major")?.status === "pending", latest("dozye2e/major"));
  check("never lane: untouched", (await running("dozye2e", "frozen")).image === old.frozen && !latest("dozye2e/frozen"));
  check("a missed webhook is caught up by the daily run", (await running("dozyhook", "web")).image === next.hooked, await running("dozyhook", "web"));
  const [owner, client] = [await running("dozye2e", "owner"), await running("dozye2e", "client")];
  check("network dependent follows its owner", owner.image === next.owner && client.state === "running" && client.network === `container:${owner.cid}`, [owner, client]);
  check("tag of a waiting image still points at what runs", (await $`docker image inspect ${ref("major")} --format ${"{{.Id}}"}`.text()).trim() === old.major);
  check("holds released after a healthy verdict", !(await holds()).some((n) => n.endsWith("_good")), await holds());
  check("a young image waits", (await running("dozye2e", "grace")).image === old.grace && latest("dozye2e/grace")?.reason === "maturing", latest("dozye2e/grace"));
  const servicesWithNewer = (await read("/api/services")).services;
  check("newer version of a written tag is reported", servicesWithNewer.some((s: any) => s.newer?.includes("1.1.0")), servicesWithNewer);

  const again = await dozy("update");
  check("a rolled back image is not proposed again", !again.includes("dozye2e/broken ") && (await running("dozye2e", "broken")).image === old.broken, again);
  check("the image is applied once it has aged", (await running("dozye2e", "grace")).image === next.grace, latest("dozye2e/grace"));
  check("the same waiting image is not recorded twice", rows().filter((r) => r.key === "dozye2e/major").length === 1);

  // --- the page's buttons ---
  const token_ = await csrf();
  check("form without the right token is refused", (await post("/api/check", "wrong")).status === 403);
  await publish("ondemand");
  check("check now is accepted", (await post("/api/check", token_)).status === 204);
  await Bun.sleep(8000);
  check("check now records without applying", (await running("dozye2e", "ondemand")).image === old.ondemand && latest("dozye2e/ondemand")?.status === "pending", latest("dozye2e/ondemand"));

  // --- a pinned service stays where it is, whatever is asked ---
  const tomorrow = Math.floor(Date.now() / 1000) + 86_400;
  const held = latest("dozye2e/ondemand");
  check("a service is pinned", (await post("/api/service/dozye2e/ondemand/pin", token_, { until: tomorrow, reason: "freeze" })).status === 204);
  const offered = (await read(`/api/update/${held.id}`)).actions;
  check("the page offers no apply for a pinned service", !offered.includes("apply") && offered.includes("skip"), offered);
  await post(`/api/update/${held.id}/apply`, token_);
  await Bun.sleep(3000);
  check("approving does not update a pinned service", (await running("dozye2e", "ondemand")).image === old.ondemand && latest("dozye2e/ondemand")?.status === "pending", latest("dozye2e/ondemand"));
  const forced = await post(`/api/update/${held.id}/force`, token_, { guards: [] });
  check("nor does forcing it", forced.status === 422, forced.status);
  await post("/api/service/dozye2e/pinned/pin", token_, { until: tomorrow });
  check("a tag bump is refused while pinned", (await post("/api/service/dozye2e/pinned/bump", token_, { tag: "1.1.0" })).status === 422);
  await post("/api/service/dozye2e/pinned/unpin", token_);
  await post("/api/service/dozye2e/ondemand/unpin", token_);
  const pins = ((await read("/api/decisions?limit=500&action=pin")).decisions as any[]).map((d) => d.reason);
  check("the pin's date and words are both on the record", pins.some((r) => /^pin until \d{4}-\d{2}-\d{2} — freeze$/.test(r)), pins);

  // --- manually bumping a written tag ---
  const pinnedService = await read("/api/service/dozye2e/pinned");
  check("service page proposes the newer pinned tag", pinnedService.newer?.current === "1.0.0" && pinnedService.newer?.latest === "1.1.0", pinnedService.newer);
  check("bump needs the CSRF token", (await post("/api/service/dozye2e/pinned/bump", "wrong", { tag: "1.1.0" })).status === 403);
  const beforeCompose = await Bun.file(main).text();
  const bumpResponse = await post("/api/service/dozye2e/pinned/bump", token_, { tag: "1.1.0" });
  const bumpBody: any = await bumpResponse.json();
  check("manual bump accepted", bumpResponse.status === 200 && Number(bumpBody.id) > 0, { status: bumpResponse.status, body: bumpBody });
  await Bun.sleep(5000);
  const pinnedNow = await running("dozye2e", "pinned");
  const afterCompose = await Bun.file(main).text();
  check(
    "manual bump edits only the compose tag",
    afterCompose.includes(ref("pinned", "1.1.0")) &&
      !afterCompose.includes(ref("pinned", "1.0.0")) &&
      afterCompose.replace(ref("pinned", "1.1.0"), ref("pinned", "1.0.0")) === beforeCompose,
    { beforeCompose, afterCompose },
  );
  check("manual bump recreates the service on the new image", pinnedNow.image === nextPinned && pinnedNow.state === "running", pinnedNow);
  check("manual bump is recorded for watching", latest("dozye2e/pinned")?.status === "watching", latest("dozye2e/pinned"));
  check("manual bump clears the newer tag notice", (await read("/api/service/dozye2e/pinned")).newer === null);
  await dozy("rollback", String(bumpBody.id));
  const rolledNow = await running("dozye2e", "pinned");
  const rolledCompose = await Bun.file(main).text();
  check("manual bump rollback restores the compose tag", rolledCompose === beforeCompose, rolledCompose);
  check("manual bump rollback restores the old image", rolledNow.image === oldPinned && rolledNow.state === "running", rolledNow);
  check("manual bump rollback is recorded", latest("dozye2e/pinned")?.status === "rolled_back", latest("dozye2e/pinned"));

  const stale = latest("dozye2e/stale");
  await post(`/api/update/${stale.id}/apply`, token_);
  const refused = await read(`/api/update/${stale.id}`);
  check("a refused apply says why on the page", (refused.last_error ?? "").includes("no recent backup"), refused.last_error);
  check("the page offers to back up first", (refused.actions ?? []).includes("backup"), refused.actions);
  check("nothing shown as applied before it is", refused.applied_at === null && refused.checkpoints === null, refused);
  await post(`/api/update/${stale.id}/backup`, token_);
  await Bun.sleep(5000);
  const failedBackup = await read(`/api/update/${stale.id}`);
  check("a backup that leaves no dump refuses the update", (await running("dozye2e", "stale")).image === old.stale && (failedBackup.last_error ?? "").includes("the backup failed"), failedBackup.last_error);
  writeFileSync(join(root, "dump-works"), "");
  await post(`/api/update/${stale.id}/backup`, token_);
  const busyBackup = await read(`/api/update/${stale.id}`);
  check("the page says the backup is running", busyBackup.busy === true, busyBackup);
  await Bun.sleep(9000);
  check("backed up, then applied", (await running("dozye2e", "stale")).image === next.stale && latest("dozye2e/stale")?.status === "watching", latest("dozye2e/stale"));
  check("the failure reported by the backup job is announced", messages.some((m) => m.title === "Dozy: incomplete backup"), messages.map((m) => m.title));

  const major = latest("dozye2e/major");
  const shown = (await read(`/api/update/${major.id}`)).guards;
  check("the page names the guards before the click", shown.includes("major version"), shown);
  check("a force that did not show them is refused", (await post(`/api/update/${major.id}/force`, token_, { guards: [] })).status === 409);
  check("an unknown update cannot be forced", (await post("/api/update/999999/force", token_, { guards: [] })).status === 404);
  check("approve from the page", (await post(`/api/update/${major.id}/force`, token_, { reason: "release notes read", guards: shown })).status === 204);
  await Bun.sleep(5000);
  check("approved version runs and is watched", (await running("dozye2e", "major")).image === next.major && latest("dozye2e/major")?.status === "watching", latest("dozye2e/major"));
  await $`docker image prune -a -f --filter label=dozy.e2e=1`.quiet();
  await dozy("rollback", String(major.id));
  check("previous image survived the prune, rollback works", (await running("dozye2e", "major")).image === old.major && latest("dozye2e/major")?.status === "rolled_back", latest("dozye2e/major"));

  const service = await read("/api/service/dozye2e/good");
  check("service page shows its journal and buttons", typeof service.logs === "string" && service.settings?.lane != null, service.settings);
  const before = (await running("dozye2e", "good")).started;
  check("restart request accepted", (await post("/api/service/dozye2e/good/restart", token_)).status === 204);
  check("restart from the page", (await running("dozye2e", "good")).started !== before);
  const matching = (await read("/api/services")).services.filter((s: any) => s.key.includes("grac"));
  check("search keeps only what matches", matching.length === 1 && matching[0].key === "dozye2e/grace", matching);
  check("unknown service is refused", (await fetch(url("/api/service/dozye2e/nope"))).status === 404);
  check("health answers", (await fetch(url("/healthz"))).status === 200);

  // --- webhooks ---
  check("unknown webhook name", (await trigger("missing", token)).status === 404);
  check("webhook accepted", (await trigger("hook", token)).status === 202);
  await trigger("badhook", badToken);
  for (let attempt = 0; attempt < 7; attempt++) await trigger("missing", token);
  check("webhook requests are rate limited by source", (await trigger("missing", token)).status === 429);
  await Bun.sleep(20_000);
  check("webhook deployed the new image", (await running("dozyhook", "web")).image === next.hooked);
  const { deploys } = await read("/api/updates");
  check("a finished one-shot job is noted as done, never as a failure", rows().filter((r) => r.key === "dozyhook/job").map((r) => r.status).join() === "done", rows().filter((r) => r.key.startsWith("dozyhook")));
  check("no alert for it", !messages.some((m) => m.message.startsWith("dozyhook/job")), messages.map((m) => m.message));
  check("deploys, failed ones included, are on the page", deploys.some((d: any) => d.name === "badhook") && deploys.some((d: any) => d.outcome === "failed") && deploys.some((d: any) => d.outcome === "ok"), deploys);
  check("deploy announced", messages.some((m) => m.title === "Dozy: deployment succeeded"), messages.map((m) => m.title));
  check("rollback announced", messages.some((m) => m.message.includes("The previous image is back")), messages.map((m) => m.message));

  // --- stopped in the middle of a change ---
  const slow = latest("dozye2e/slow");
  await post(`/api/update/${slow.id}/apply`, token_);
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
  await post(`/api/update/${killed.id}/apply`, await csrf());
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
  check("a bad setting is refused", (await post("/api/settings/updates", saving, { update_at: "25:99", digest_at: "07:00", default_lane: "auto", min_age: "0s", auto_rollback: "yes" })).status === 422);
  check("a bad verification window is refused", (await post("/api/settings/updates", saving, { update_at: "", digest_at: "00:00", default_lane: "ask", min_age: "0s", auto_rollback: "yes", verification_window: "30s" })).status === 422);
  check("a setting is saved", (await post("/api/settings/updates", saving, { update_at: "", digest_at: "00:00", default_lane: "ask", min_age: "3d", auto_rollback: "yes", verification_window: "5m", verification_log_errors: "5", verification_logs: "yes" })).status === 200);
  check("verification settings read back", (await read("/api/settings")).updates.verification_window === "5m");
  check("the new setting is in force at once", (await read("/api/settings")).updates.min_age === "3d");
  await Bun.sleep(2000);
  check("without Dozy restarting", server!.exitCode === null);
  check("the registry was asked, not pulled around", !(await allLogs()).includes("asking the registry failed"));

  // --- the decisions trail ---
  const trail = (await read("/api/decisions?limit=500")).decisions as any[];
  const written = (action: string, service: string, more: (d: any) => boolean = () => true) =>
    trail.some((d) => d.action === action && d.service === service && more(d));
  check("the auto lane signs what it applies", written("apply", "dozye2e/good", (d) => d.actor === "auto" && d.guards.length === 0), trail);
  check("a force is signed with its reason and the guards it crossed", written("force", "dozye2e/major", (d) => d.actor === "human" && d.reason === "release notes read" && d.guards.includes("major version")), trail.filter((d) => d.service === "dozye2e/major"));
  const majorId = latest("dozye2e/major").id;
  check("forcing what no longer waits is refused", (await post(`/api/update/${majorId}/force`, await csrf(), { guards: [] })).status === 409);
  check("the backup guard is never listed as overridden", trail.every((d) => !d.guards.includes("no fresh backup")), trail.filter((d) => d.guards.length));
  check("a refused apply and a failed backup are on the record", written("apply_failed", "dozye2e/stale", (d) => d.reason.includes("no recent backup") || d.reason === "no fresh backup") && written("apply_failed", "dozye2e/stale", (d) => d.reason === "backup failed"), trail.filter((d) => d.service === "dozye2e/stale"));
  check("rollbacks and restarts are on the record", written("rollback", "dozye2e/major", (d) => d.actor === "cli") && written("restart", "dozye2e/good"), trail);
  check("the home rollback reason and the verification verdict are journaled", written("rollback", "dozye2e/brokendata", (d) => d.actor === "human" && d.reason === "e2e home rollback") && written("verification", "dozye2e/brokendata", (d) => d.reason.startsWith("verification failed")), trail.filter((d) => d.service === "dozye2e/brokendata"));
  const changes = trail.filter((d) => d.action === "settings_change").map((d) => d.reason);
  // Notes nobody has: unknown, and the owner's setting decides whether that waits.
  const unnoted = (await read(`/api/update/${latest("dozye2e/major").id}`)).risk_assessment;
  check("an image without notes reads as unknown, never low", unnoted.level === "unknown" && unnoted.score === null, unnoted);
  check("a settings change names what changed, and only that", changes.length === 1 && changes[0].includes("default_lane") && changes[0].includes("min_age") && !changes[0].includes("language"), changes);

  const delay = async () => (await read("/api/service/dozye2e/good")).settings.min_age;
  const form = { lane: "auto", probe: "", notes: "", ignore: "no", backup: "" };
  await post("/api/service/dozye2e/good/settings", saving, { ...form, min_age: "5d" });
  const delayed = await delay();
  await post("/api/service/dozye2e/good/settings", saving, { ...form, min_age: "" });
  check("a service's own delay can be cleared", delayed === "5d" && !(await delay()), { delayed, after: await delay() });

  // A save while a deploy runs must not blind it to what it is deploying.
  const hooked = async () => ((await read("/api/updates")).deploys as any[]).filter((d) => d.name === "hook");
  const deploysBefore = (await hooked()).length;
  check("a deploy is accepted", (await trigger("hook", token)).status === 202);
  await Bun.sleep(1000);
  await post("/api/settings/general", saving, { stacks_dir: join(root, "elsewhere") });
  await Bun.sleep(12_000);
  const runs = await hooked();
  check("it succeeds although the stacks directory moved meanwhile", runs.length === deploysBefore + 1 && runs.every((d) => d.outcome === "ok" || d.outcome === "unchanged"), runs);
  await post("/api/settings/general", saving, { stacks_dir: stacks });
  const named = ((await read("/api/decisions?limit=500&action=settings_change")).decisions as any[]).map((d) => d.reason);
  check("a service setting is named with its service", named.includes("services.dozye2e/good.min_age"), named);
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
