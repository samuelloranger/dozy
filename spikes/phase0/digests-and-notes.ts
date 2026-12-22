// Phase 0, read-only:
//  1. does a registry HEAD give a digest comparable to the local RepoDigests?
//     does it cost Docker Hub rate limit?
//  2. for how many running images can we find the RIGHT release notes from labels alone?
import { $ } from "bun";

const names = (await $`docker ps --format ${"{{.Names}}"}`.text()).trim().split("\n");
const seen = new Map<string, any>();
for (const n of names) {
  const c = JSON.parse(await $`docker inspect ${n} --format ${"{{json .}}"}`.text());
  const ref: string = c.Config.Image;
  if (!seen.has(ref)) seen.set(ref, { ref, image: c.Image, labels: c.Config.Labels ?? {} });
}

function parse(ref: string) {
  let [name, tag = "latest"] = ref.split("@")[0].split(/:(?=[^/]*$)/);
  const first = name.split("/")[0];
  let host = /[.:]/.test(first) ? name.slice(0, first.length) : "docker.io";
  let repo = host === "docker.io" && !name.startsWith("docker.io/") ? name : name.slice(first.length + 1);
  if (host === "docker.io" && !repo.includes("/")) repo = `library/${repo}`;
  return { host: host === "docker.io" ? "registry-1.docker.io" : host, repo, tag };
}

const ACCEPT = ["application/vnd.oci.image.index.v1+json", "application/vnd.docker.distribution.manifest.list.v2+json",
  "application/vnd.oci.image.manifest.v1+json", "application/vnd.docker.distribution.manifest.v2+json"].join(", ");

async function head(ref: string) {
  const { host, repo, tag } = parse(ref);
  const url = `https://${host}/v2/${repo}/manifests/${tag}`;
  let res = await fetch(url, { method: "HEAD", headers: { accept: ACCEPT } });
  if (res.status === 401) {
    const h = res.headers.get("www-authenticate") ?? "";
    const p = Object.fromEntries([...h.matchAll(/(\w+)="([^"]*)"/g)].map((m) => [m[1], m[2]]));
    const t: any = await (await fetch(`${p.realm}?service=${encodeURIComponent(p.service)}&scope=repository:${repo}:pull`)).json();
    res = await fetch(url, { method: "HEAD", headers: { accept: ACCEPT, authorization: `Bearer ${t.token ?? t.access_token}` } });
  }
  return { status: res.status, digest: res.headers.get("docker-content-digest"), remaining: res.headers.get("ratelimit-remaining") };
}

const tally: Record<string, string[]> = {};
const add = (k: string, v: string) => (tally[k] ??= []).push(v);
const limits: string[] = [];
for (const { ref, image } of seen.values()) {
  const local = JSON.parse(await $`docker image inspect ${image} --format ${"{{json .RepoDigests}}"}`.nothrow().text() || "[]") as string[];
  if (!local.length) { add("no local digest (built here)", ref); continue; }
  try {
    const r = await head(ref);
    if (r.remaining) limits.push(r.remaining.split(";")[0]);
    if (r.status !== 200) add(`registry ${r.status}`, ref);
    else add(local.some((d) => d.endsWith(r.digest!)) ? "up to date" : "differs from registry", ref);
  } catch (e) { add("error", `${ref} ${e}`); }
}
console.log("== digests");
for (const [k, v] of Object.entries(tally)) console.log(k, v.length, k === "up to date" ? "" : v.join(" "));
console.log("docker hub ratelimit-remaining, first → last:", limits[0], "→", limits.at(-1), `over ${limits.length} HEADs`);

// --- release notes from labels alone ---
const notes: Record<string, string[]> = {};
const put = (k: string, v: string) => (notes[k] ??= []).push(v);
for (const { ref, labels } of seen.values()) {
  const source: string | undefined = labels["org.opencontainers.image.source"];
  const version: string | undefined = labels["org.opencontainers.image.version"];
  const short = ref.split("/").at(-1)!;
  const repo = source?.match(/github\.com[/:]([^/]+\/[^/#.]+(?:\.[^/#]+?)??)(?:\.git)?(?:[/#]|$)/)?.[1];
  if (!repo) { put("no usable source label", short); continue; }
  if (!version) { put("no version label", short); continue; }
  let found = false;
  for (const tag of [version, `v${version.replace(/^v/, "")}`, version.replace(/^v/, "")]) {
    if ((await $`gh api repos/${repo}/releases/tags/${tag} --silent`.quiet().nothrow()).exitCode === 0) { found = true; break; }
  }
  // A release in a repo named unlike the image may belong to another project: flag it.
  const nameMatches = short.split(":")[0].replace(/[-_]/g, "").includes(repo.split("/")[1].replace(/[-_]/g, "").toLowerCase().slice(0, 5));
  put(found ? (nameMatches ? "release found" : "release found, repo name differs (check)") : "no release for that version", `${short} [${repo}@${version}]`);
}
console.log("== notes");
for (const [k, v] of Object.entries(notes)) console.log(k, v.length, "\n  " + v.join("\n  "));
