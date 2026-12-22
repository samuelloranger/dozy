// Phase 0, on throwaway resources only:
//  1. does a stopped "hold" container keep the old image through `image prune -a`?
//  2. can we roll back with retag + `up --pull never`?
//  3. can a root-owned, live, WAL SQLite database be dumped by a utility container?
// The prune is restricted to images labelled by this spike.
import { $ } from "bun";
import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const L = "dozy.spike=1";
const REPO = "dozyspike/app";
const BASE = "docker:cli"; // already present locally
const dir = mkdtempSync(join(tmpdir(), "dozy-rb-"));
const say = (k: string, v: unknown) => console.log(k.padEnd(48), v);

async function build(tag: string, cmd: string) {
  const ctx = join(dir, tag);
  mkdirSync(ctx);
  await Bun.write(join(ctx, "Dockerfile"), `FROM ${BASE}\nLABEL ${L}\nENV V=${tag}\nENTRYPOINT ["sh","-c",${JSON.stringify(cmd)}]\n`);
  await $`docker build -q --provenance=false -t ${REPO}:${tag} ${ctx}`.quiet();
  return (await $`docker image inspect ${REPO}:${tag} --format ${"{{.Id}}"}`.text()).trim();
}
const exists = async (id: string) => (await $`docker image inspect ${id}`.quiet().nothrow()).exitCode === 0;
const state = async () =>
  (await $`docker inspect dozyspike-app --format ${"{{.State.Status}} exit={{.State.ExitCode}} image={{.Image}}"}`.text()).trim();

try {
  const unused = await build("unused", "true");
  const v1 = await build("v1", "trap 'exit 0' TERM; while :; do sleep 1; done");
  const v2 = await build("v2", "echo boom; exit 1");
  await Bun.write(join(dir, "compose.yml"),
    `name: dozyspike\nservices:\n  app:\n    image: ${REPO}:stable\n    container_name: dozyspike-app\n    restart: "no"\n`);
  const up = () => $`docker compose -f ${join(dir, "compose.yml")} up -d --no-deps --pull never app`.quiet();

  await $`docker tag ${v1} ${REPO}:stable`;
  await $`docker rmi ${REPO}:v1 ${REPO}:unused`.quiet().nothrow();
  await up();
  say("v1 running", await state());
  await $`docker create --name dozyspike-hold --label ${L} ${v1}`.quiet();

  await $`docker tag ${v2} ${REPO}:stable`;
  await up();
  await Bun.sleep(3000);
  say("after update to v2", await state());

  const pruned = await $`docker image prune -a -f --filter label=${L}`.text();
  say("prune reclaimed", pruned.trim().split("\n").at(-1));
  say("unused control image still there (expect false)", await exists(unused));
  say("held v1 image still there (expect true)", await exists(v1));

  await $`docker tag ${v1} ${REPO}:stable`;
  await up();
  await Bun.sleep(2000);
  const after = await state();
  say("after rollback", after);
  say("rollback runs exactly v1", after.includes(v1) && after.startsWith("running"));

  // --- SQLite ---
  await $`docker volume create --label ${L} dozyspike-db`.quiet();
  const writer = `apk add -q sqlite && sqlite3 /data/app.db "pragma journal_mode=wal; create table t(n integer)" && chmod 600 /data/app.db && touch /data/ready && while :; do sqlite3 /data/app.db "insert into t values (1)"; sleep 0.1; done`;
  await $`docker run -d --name dozyspike-writer --label ${L} -v dozyspike-db:/data ${BASE} sh -c ${writer}`.quiet();
  for (let i = 0; i < 60; i++) {
    if ((await $`docker exec dozyspike-writer test -f /data/ready`.quiet().nothrow()).exitCode === 0) break;
    await Bun.sleep(500);
  }
  await Bun.sleep(1500);
  const dump = `apk add -q sqlite && sqlite3 /data/app.db ".timeout 5000" ".backup /tmp/copy.db" && sqlite3 /tmp/copy.db "pragma integrity_check; select count(*) from t"`;
  const asRoot = await $`docker run --rm --label ${L} -v dozyspike-db:/data ${BASE} sh -c ${dump}`.quiet().nothrow();
  say("dump as root: exit", asRoot.exitCode);
  say("dump as root: integrity + rows", asRoot.stdout.toString().trim().split("\n").join(" / "));
  const read = await $`docker run --rm --label ${L} --user 1000:1000 -v dozyspike-db:/data ${BASE} sh -c ${"head -c 16 /data/app.db"}`.quiet().nothrow();
  say("uid 1000 reading a 600 root database: exit", `${read.exitCode} ${read.stderr.toString().trim()}`);
} finally {
  await $`docker rm -f -v dozyspike-app dozyspike-hold dozyspike-writer`.quiet().nothrow();
  await $`docker volume rm dozyspike-db`.quiet().nothrow();
  await $`docker network rm dozyspike_default`.quiet().nothrow();
  await $`docker rmi ${REPO}:stable ${REPO}:v1 ${REPO}:v2 ${REPO}:unused`.quiet().nothrow();
  await $`docker image prune -a -f --filter label=${L}`.quiet().nothrow();
  rmSync(dir, { recursive: true, force: true });
  say("leftovers", (await $`docker ps -a --filter name=dozyspike --format ${"{{.Names}}"}`.text()).trim() || "none");
}
