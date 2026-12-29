// Browser smoke test without Docker: a temporary config and seeded SQLite database,
// then every view, query tabs and one live SSE refresh in headless Chromium.
// Usage: cargo build && bun tests/ui.ts
// Set DOZY_CHROME to a Chromium/Chrome binary if Playwright's cache is not present.
import { Database } from "bun:sqlite";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, rmSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";

const binary = join(import.meta.dir, "../target/debug/dozy");
if (!existsSync(binary)) {
  console.error(`missing ${binary}; run cargo build first`);
  process.exit(1);
}

function findChrome(): string {
  const explicit = process.env.DOZY_CHROME ?? process.env.CHROME;
  if (explicit) return explicit;
  const cache = join(homedir(), ".cache/ms-playwright");
  const candidates: string[] = [];
  if (existsSync(cache)) {
    const entries = readdirSync(cache);
    for (const dir of entries.filter((n) => n.startsWith("chromium_headless_shell-")).sort().reverse()) {
      candidates.push(join(cache, dir, "chrome-headless-shell-linux64/chrome-headless-shell"));
    }
    for (const dir of entries.filter((n) => /^chromium-\d+$/.test(n)).sort().reverse()) {
      candidates.push(join(cache, dir, "chrome-linux64/chrome"));
    }
  }
  candidates.push(
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/usr/bin/google-chrome",
    "/usr/bin/google-chrome-stable",
  );
  const found = candidates.find((path) => existsSync(path));
  if (!found) throw new Error("no Chromium/Chrome found; set DOZY_CHROME to its binary");
  return found;
}

function freePort(): number {
  const probe = Bun.serve({ hostname: "127.0.0.1", port: 0, fetch: () => new Response() });
  const port = probe.port;
  probe.stop(true);
  return port;
}

const sleep = (ms: number) => Bun.sleep(ms);
const root = mkdtempSync(join(tmpdir(), "dozy-ui-"));
const stacks = join(root, "stacks");
const dataDir = join(root, "data");
mkdirSync(stacks, { recursive: true });
const port = freePort();
const base = `http://127.0.0.1:${port}`;
const toml = join(root, "dozy.toml");
await Bun.write(
  toml,
  `stacks_dir = "${stacks}"
data_dir = "${dataDir}"
listen = "127.0.0.1:${port}"
interval = "1h"
checkpoints = ["6s", "10s", "20s", "40s"]
digest_at = "07:30"
language = "fr"

[services."demo/nginx"]
probe = "http://127.0.0.1:9/health"
notes = "github:nginx/nginx"
`,
);

const serverLog = join(root, "dozy.log");
let server: ReturnType<typeof Bun.spawn> | undefined;
let chrome: ReturnType<typeof Bun.spawn> | undefined;
let ws: WebSocket | undefined;
let failures = 0;
const errors: string[] = [];
const check = (label: string, ok: boolean, detail: unknown = "") => {
  if (!ok) failures++;
  console.log(`${ok ? "ok  " : "FAIL"} ${label}${ok ? "" : ` ${JSON.stringify(detail)}`}`);
};

function seed() {
  const db = new Database(join(dataDir, "dozy.db"));
  db.exec("PRAGMA busy_timeout=5000");
  const now = Math.floor(Date.now() / 1000);
  const service = db.prepare(
    "INSERT OR REPLACE INTO services (key,name,image_id,image_ref,version,revision,source,health,state,seen_at) VALUES (?,?,?,?,?,?,?,?,?,?)",
  );
  service.run("demo/nginx", "demo/nginx", "sha256:aaaa", "nginx:latest", "1.0.0", "rev1", "github:nginx/nginx", "healthy", "running", now);
  service.run("demo/db", "demo/db", "sha256:bbbb", "postgres:16", "16.0", null, null, "", "running", now);
  service.run("demo/worker", "demo/worker", "sha256:dddd", "worker:latest", "3.0.0", "rev3", "github:demo/worker", "healthy", "running", now);

  const update = db.prepare(
    `INSERT OR REPLACE INTO updates
     (id,key,image_ref,from_image,to_image,from_version,to_version,applied_at,detected_at,status,reason,decided_at,
      notes_url,notes_kind,summary,risk,breaking,origin,enriched,last_error,log_excerpt,attempts,brain_error)
     VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)`,
  );
  update.run(1, "demo/nginx", "nginx:latest", "sha256:111111111111", "sha256:222222222222", "1.0.0", "2.0.0",
    now - 600, now, "pending", "major version", null, "https://example.test/notes", "releases",
    "Nouvelle version avec migration.", "low", "[]", "observed", 1, null, null, 1, null);
  update.run(2, "demo/db", "postgres:16", "sha256:bbbb", "sha256:cccc", "16.0", "16.1",
    now - 3600, now - 3600, "ok", null, now - 1800, "https://example.test/db", "releases",
    "Corrige un bug.", "low", "[]", "dozy", 1, null, null, 1, null);
  update.run(3, "demo/worker", "worker:latest", "sha256:dddd", "sha256:eeee", "3.0.0", "3.1.0",
    now - 7200, now - 7200, "failed", "restart loop", now - 300, null, "none",
    "Plante au démarrage.", "low", "[]", "dozy", 1, null, "Error: boom\nline 2", 1, null);
  db.run("INSERT OR REPLACE INTO checkpoints (update_id,position,at,result,restarts,health) VALUES (?,?,?,?,?,?)",
    [2, 0, now - 3500, "passed", 0, "healthy"]);
  db.run("INSERT OR REPLACE INTO deploys (name,at,finished_at,outcome,detail) VALUES (?,?,?,?,?)",
    ["demo", now - 4000, now - 3900, "ok", ""]);
  db.run("INSERT OR REPLACE INTO new_tags (key,current,latest,seen_at) VALUES (?,?,?,?)",
    ["demo/nginx", "1.0.0", "2.0.0", now]);
  db.close();
}

async function waitHttp(url: string, timeout = 10_000) {
  const started = Date.now();
  while (Date.now() - started < timeout) {
    try {
      const response = await fetch(url);
      if (response.ok) return;
    } catch {}
    await sleep(100);
  }
  throw new Error(`server did not answer ${url}`);
}

const mainText = `(document.querySelector('main')?.innerText ?? '').replace(/\\s+/g, ' ').trim()`;
let nextId = 0;
const pending = new Map<number, (message: any) => void>();

async function send(method: string, params: Record<string, unknown> = {}) {
  const id = ++nextId;
  return new Promise<any>((resolve, reject) => {
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error(`CDP timeout: ${method}`));
    }, 10_000);
    pending.set(id, (message) => {
      clearTimeout(timer);
      resolve(message);
    });
    ws!.send(JSON.stringify({ id, method, params }));
  });
}

async function evaluate(expression: string) {
  const message = await send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
  if (message.result?.exceptionDetails) {
    throw new Error(message.result.exceptionDetails.exception?.description ?? JSON.stringify(message.result.exceptionDetails));
  }
  return message.result?.result?.value;
}

async function waitFor(label: string, expression: string, timeout = 5000) {
  const started = Date.now();
  let last: unknown;
  while (Date.now() - started < timeout) {
    try {
      last = await evaluate(expression);
      if (last) return last;
    } catch (error) {
      last = String(error);
    }
    await sleep(100);
  }
  throw new Error(`timed out waiting for ${label} (last: ${JSON.stringify(last)})`);
}

async function open(path: string) {
  errors.length = 0;
  await send("Page.navigate", { url: `${base}${path}` });
  await waitFor(`${path} loaded`, "document.readyState === 'complete'");
}

async function waitText(text: string, timeout = 5000) {
  await waitFor(`main text ${JSON.stringify(text)}`, `${mainText}.includes(${JSON.stringify(text)})`, timeout);
}

async function view(label: string, path: string, required: string[], absent: string[] = []) {
  await open(path);
  await waitText(required[0]);
  await waitFor(`${label} has no skeleton`, "document.querySelectorAll('.sk').length === 0");
  const text: string = await evaluate(mainText);
  const missing = required.filter((part) => !text.includes(part));
  const found = absent.filter((part) => text.includes(part));
  check(`${label} renders`, missing.length === 0 && found.length === 0, { missing, found, text: text.slice(0, 400) });
  check(`${label} has no JS errors`, errors.length === 0, errors.slice());
}

try {
  server = Bun.spawn([binary, "--config", toml, "serve"], {
    stdout: Bun.file(serverLog),
    stderr: Bun.file(serverLog),
  });
  await waitHttp(`${base}/api/home`);
  seed();
  await waitHttp(`${base}/api/home`);

  // Background checks return at once instead of holding the request for the whole scan.
  const homeApi: any = await (await fetch(`${base}/api/home`)).json();
  const started = Date.now();
  const checkResponse = await fetch(`${base}/api/service/demo/nginx/check`, {
    method: "POST",
    headers: { "x-dozy-csrf": homeApi.shell.csrf },
  });
  const elapsed = Date.now() - started;
  check("service check answers immediately", checkResponse.status === 204 && elapsed < 1500, { status: checkResponse.status, elapsed });

  const chromeLog = join(root, "chrome.log");
  const cdpPort = freePort();
  chrome = Bun.spawn(
    [
      findChrome(),
      "--headless=new",
      "--no-sandbox",
      "--disable-gpu",
      "--disable-dev-shm-usage",
      `--remote-debugging-port=${cdpPort}`,
      `--user-data-dir=${join(root, "chrome-profile")}`,
      "--window-size=1280,1000",
      "--no-first-run",
      "--no-default-browser-check",
      "about:blank",
    ],
    { stdout: Bun.file(chromeLog), stderr: Bun.file(chromeLog) },
  );

  let target: any;
  for (let i = 0; i < 60 && !target; i++) {
    try {
      const list = await (await fetch(`http://127.0.0.1:${cdpPort}/json/list`)).json();
      target = (list as any[]).find((item) => item.type === "page");
    } catch {}
    if (!target) await sleep(150);
  }
  if (!target) throw new Error("Chromium did not expose a page target");

  ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise<void>((resolve, reject) => {
    ws!.onopen = () => resolve();
    ws!.onerror = () => reject(new Error("CDP websocket failed"));
  });
  ws.onmessage = (event) => {
    const message = JSON.parse(String(event.data));
    if (message.id && pending.has(message.id)) {
      const resolve = pending.get(message.id)!;
      pending.delete(message.id);
      resolve(message);
    } else if (message.method === "Runtime.exceptionThrown") {
      const details = message.params.exceptionDetails;
      errors.push(details?.exception?.description ?? details?.text ?? JSON.stringify(details));
    } else if (message.method === "Runtime.consoleAPICalled" && message.params.type === "error") {
      errors.push(message.params.args.map((arg: any) => arg.value ?? arg.description).join(" "));
    }
  };
  await send("Page.enable");
  await send("Runtime.enable");

  await view("home", "/", ["La relève de ce matin", "À regarder", "demo/nginx", "2 à regarder", "Angles morts", "demo/db"]);
  await view("updates", "/updates", ["Mises à jour", "3 résultats", "Tout", "demo/nginx", "demo/worker"]);
  await view("updates?tab=pending", "/updates?tab=pending", ["1 résultat", "demo/nginx"], ["demo/db", "demo/worker"]);
  check(
    "updates query selects its tab",
    (await evaluate("document.querySelector('.tabs button[aria-current=page]')?.textContent?.trim()")) === "En attente",
  );

  await open("/updates");
  await waitText("3 résultats");
  const clickedFailed = await evaluate(`(() => {
    const button = [...document.querySelectorAll('.tabs button')].find((b) => b.textContent.trim().startsWith('Échecs'));
    if (!button) return false;
    button.click();
    return true;
  })()`);
  check("updates failed tab is clickable", clickedFailed === true);
  await waitFor("failed tab filtered", `location.search === '?tab=failed' && ${mainText}.includes('demo/worker') && !${mainText}.includes('demo/nginx')`);
  check(
    "updates tab keeps the query string",
    (await evaluate("document.querySelector('.tabs button[aria-current=page]')?.textContent?.trim()")) === "Échecs",
  );

  await view("services", "/services", ["Services", "Tous (3)", "Angles morts (1)", "Nouvelles versions (1)", "demo/nginx", "demo/db", "demo/worker"]);
  await view("services?tab=blind", "/services?tab=blind", ["Angles morts (1)", "demo/db"], ["demo/nginx", "demo/worker"]);
  const clickedAll = await evaluate(`(() => {
    const button = [...document.querySelectorAll('.tabs button')].find((b) => b.textContent.trim().startsWith('Tous'));
    if (!button) return false;
    button.click();
    return true;
  })()`);
  check("services all tab is clickable", clickedAll === true);
  await waitFor("services all tab cleared query", `location.search === '' && ${mainText}.includes('demo/nginx') && ${mainText}.includes('demo/worker')`);

  await view("service detail", "/service/demo/nginx", ["Réglages de ce service", "Sonde HTTP", "Vérifier ce service", "Journal", "Nouvelle version", "Passer à 2.0.0"], ["Change le tag dans le fichier compose"]);
  const bumpOpened = await evaluate(`(() => {
    const button = [...document.querySelectorAll('button')].find((b) => b.textContent.trim().startsWith('Passer à 2.0.0'));
    if (!button) return false;
    button.click();
    return true;
  })()`);
  check("manual bump button opens its confirmation", bumpOpened === true);
  await waitFor("bump confirmation dialog", `document.querySelector('dialog')?.textContent?.includes('Passer demo/nginx à 2.0.0 ?')`);
  const bumpDialogText: string = await evaluate(`document.querySelector('dialog')?.textContent?.replace(/\\s+/g, ' ') ?? ''`);
  check(
    "bump confirmation names the compose edit and backup",
    bumpDialogText.includes('2.0.0') &&
      bumpDialogText.includes('fichier compose') &&
      bumpDialogText.includes('sauvegarde') &&
      bumpDialogText.includes('Version majeure'),
    bumpDialogText,
  );
  await evaluate(`document.querySelector('dialog button:last-of-type')?.click()`);
  await waitFor("bump dialog closed", `!document.querySelector('dialog')`);
  const homeCsrf: any = await (await fetch(`${base}/api/home`)).json();
  const noBumpCsrf = await fetch(`${base}/api/service/demo/nginx/bump`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ tag: "2.0.0" }),
  });
  check("manual bump requires the CSRF token", noBumpCsrf.status === 403, noBumpCsrf.status);
  const unknownBump = await fetch(`${base}/api/service/demo/nginx/bump`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-dozy-csrf": homeCsrf.shell.csrf },
    body: JSON.stringify({ tag: "2.0.0" }),
  });
  const unknownBumpBody: any = await unknownBump.json();
  check(
    "manual bump refuses a service Docker cannot find",
    unknownBump.status === 422 && String(unknownBumpBody.error).includes("introuvable"),
    { status: unknownBump.status, body: unknownBumpBody },
  );

  await view("restart confirm", "/service/demo/nginx/restart", ["Redémarrer demo/nginx ?", "Annuler"]);
  await waitFor("restart button ready", "document.querySelector('button.primary')?.disabled === false");
  await view("update detail", "/update/2", ["Ce qui change", "Corrige un bug.", "Points de contrôle", "Réussi", "demo/db"]);
  await view("pending detail", "/update/1", ["Ce qui change", "Nouvelle version avec migration.", "Appliquer cette version", "Reporter"]);
  await view("missing update", "/update/999", ["Impossible de charger cette page", "Mise à jour inconnue."]);
  await view("settings", "/settings", ["Réglages", "Mises à jour", "Résumeur", "Notifications"], ["Enregistrer", "redémarre"]);
  await view("advanced settings", "/settings#advanced", ["Avancé", "dozy.toml"]);

  // Picking a language previews it at once; a refused save must leave the server's language alone.
  await open("/settings");
  await waitFor("language select", "!!document.querySelector('#language')");
  await evaluate(`(() => { const select = document.querySelector('#language'); select.value = 'en'; select.dispatchEvent(new Event('change', { bubbles: true })); })()`);
  const settingsCsrf: any = await (await fetch(`${base}/api/home`)).json();
  // A live event reloads the page's data: the preview must outlast it.
  await fetch(`${base}/api/service/demo/nginx/check`, { method: "POST", headers: { "x-dozy-csrf": settingsCsrf.shell.csrf } });
  await sleep(1500);
  const previewed = await evaluate("document.querySelector('main h1')?.textContent");
  check("picking a language previews it, through a live refresh", previewed === "Settings", previewed);
  await evaluate(`document.querySelector('nav.side a[href="/"]').click()`);
  await sleep(300);
  const left = await evaluate("document.querySelector('nav.side a')?.textContent");
  check("leaving without saving drops the preview", String(left).includes("La relève"), left);
  const refusedSave = await fetch(`${base}/api/settings/updates`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-dozy-csrf": settingsCsrf.shell.csrf },
    body: JSON.stringify({ update_at: "", digest_at: "07:30", default_lane: "ask", min_age: "banana", auto_rollback: "no", language: "en" }),
  });
  const afterRefused: any = await (await fetch(`${base}/api/update/999`)).json();
  check(
    "a refused save keeps the server language",
    refusedSave.status === 422 && afterRefused.error === "Mise à jour inconnue.",
    { status: refusedSave.status, afterRefused },
  );

  // PWA: manifest, service worker, icons and the document that links them.
  const manifestResponse = await fetch(`${base}/manifest.webmanifest`);
  const manifest: any = await manifestResponse.json();
  check(
    "manifest is installable",
    manifestResponse.status === 200 &&
      (manifestResponse.headers.get("content-type") ?? "").includes("application/manifest+json") &&
      manifest.display === "standalone" &&
      manifest.start_url === "/" &&
      manifest.scope === "/" &&
      manifest.icons?.length === 4 &&
      manifest.icons.some((icon: any) => icon.purpose === "maskable") &&
      manifest.shortcuts?.length === 3,
    { status: manifestResponse.status, manifest },
  );
  const swResponse = await fetch(`${base}/sw.js`);
  const swText = await swResponse.text();
  check(
    "service worker carries push and offline handlers",
    swResponse.status === 200 &&
      (swResponse.headers.get("content-type") ?? "").includes("javascript") &&
      swText.includes("addEventListener('push'") &&
      swText.includes("addEventListener('notificationclick'") &&
      swText.includes("addEventListener('fetch'"),
    { status: swResponse.status, type: swResponse.headers.get("content-type") },
  );
  for (const [path, size] of [
    ["/apple-touch-icon.png", 180],
    ["/assets/icons/icon-192.png", 192],
    ["/assets/icons/icon-512.png", 512],
    ["/assets/icons/icon-maskable-512.png", 512],
  ] as const) {
    const image = await fetch(`${base}${path}`);
    const bytes = new Uint8Array(await image.arrayBuffer());
    const png = bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47;
    const width = png ? (bytes[16] << 24) | (bytes[17] << 16) | (bytes[18] << 8) | bytes[19] : 0;
    check(`PWA icon ${path} is a ${size}px PNG`, image.status === 200 && image.headers.get("content-type") === "image/png" && png && width === size, { status: image.status, width });
  }
  const documentResponse = await fetch(`${base}/`);
  const documentHtml = await documentResponse.text();
  check(
    "document links the manifest, icons and iOS standalone metadata",
    documentResponse.status === 200 &&
      documentHtml.includes('rel="manifest" href="/manifest.webmanifest"') &&
      documentHtml.includes('rel="apple-touch-icon"') &&
      documentHtml.includes('name="apple-mobile-web-app-capable" content="yes"') &&
      documentHtml.includes('viewport-fit=cover') &&
      (documentResponse.headers.get("content-security-policy") ?? "").includes("manifest-src 'self'"),
  );
  await open("/");
  await waitText("La relève de ce matin");
  const swActive = await evaluate(
    `(async () => { const reg = await navigator.serviceWorker.ready; return Boolean(reg.active) && reg.scope === location.origin + '/'; })()`,
  );
  check("the service worker registers and activates", swActive === true);
  check(
    "the page exposes its PWA metadata",
    (await evaluate("document.querySelector('link[rel=manifest]')?.getAttribute('href')")) === "/manifest.webmanifest" &&
      (await evaluate("document.querySelector('meta[name=theme-color]')?.content")) === "#14303a",
  );

  // Web Push API: VAPID key, validation, subscribe/unsubscribe and CSRF.
  const shellApi: any = await (await fetch(`${base}/api/home`)).json();
  const csrfToken = shellApi.shell.csrf as string;
  const pushResponse = await fetch(`${base}/api/push`);
  const pushStatus: any = await pushResponse.json();
  const keyRaw = atob(pushStatus.key.replace(/-/g, "+").replace(/_/g, "/") + "=".repeat((4 - (pushStatus.key.length % 4)) % 4));
  check(
    "push API exposes an uncompressed VAPID public key",
    pushResponse.status === 200 && pushStatus.subscriptions === 0 && keyRaw.length === 65 && keyRaw.charCodeAt(0) === 4,
    { status: pushResponse.status, subscriptions: pushStatus.subscriptions, keyBytes: keyRaw.length },
  );
  const fakeSubscription = {
    endpoint: "https://updates.push.services.mozilla.com/wpush/v2/test-endpoint",
    keys: {
      p256dh: "BGa4N1PI79lboMR_YrwCiCsgp35DRvedt7opHcf0yM3iOBTSoQYqQLwWxAfRKE6tsDnReWmhsImkhDF_DBdkNSU",
      auth: "EvcWjEgzr4rbvhfi3yds0A",
    },
  };
  const badSubscription = await fetch(`${base}/api/push/subscribe`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-dozy-csrf": csrfToken },
    body: JSON.stringify({ ...fakeSubscription, endpoint: "http://insecure.example/push" }),
  });
  check("an invalid push subscription is refused", badSubscription.status === 422, badSubscription.status);
  const noCsrf = await fetch(`${base}/api/push/subscribe`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(fakeSubscription),
  });
  check("push subscription requires the CSRF token", noCsrf.status === 403, noCsrf.status);
  const subscribed = await fetch(`${base}/api/push/subscribe`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-dozy-csrf": csrfToken },
    body: JSON.stringify(fakeSubscription),
  });
  const subscribedBody: any = await subscribed.json();
  const afterSubscribe: any = await (await fetch(`${base}/api/push`)).json();
  check(
    "push subscription is stored and counted",
    subscribed.status === 200 && subscribedBody.subscriptions === 1 && afterSubscribe.subscriptions === 1,
    { status: subscribed.status, body: subscribedBody },
  );
  const unsubscribed = await fetch(`${base}/api/push/unsubscribe`, {
    method: "POST",
    headers: { "content-type": "application/json", "x-dozy-csrf": csrfToken },
    body: JSON.stringify({ endpoint: fakeSubscription.endpoint }),
  });
  const unsubscribedBody: any = await unsubscribed.json();
  check(
    "push unsubscription removes the device",
    unsubscribed.status === 200 && unsubscribedBody.subscriptions === 0,
    { status: unsubscribed.status, body: unsubscribedBody },
  );
  const emptyTest = await fetch(`${base}/api/push/test`, {
    method: "POST",
    headers: { "x-dozy-csrf": csrfToken },
  });
  const emptyTestBody: any = await emptyTest.json();
  check(
    "push test with no device sends nothing",
    emptyTest.status === 200 &&
      emptyTestBody.sent === 0 &&
      emptyTestBody.removed === 0 &&
      emptyTestBody.failed === 0,
    { status: emptyTest.status, body: emptyTestBody },
  );

  // Settings push card, and iOS Safari (not installed) explaining Home Screen first.
  await open("/settings#notifications");
  await waitText("Réglages");
  const settingsPushText: string = await evaluate(mainText);
  check(
    "settings shows the Web Push card",
    settingsPushText.includes("Notifications") &&
      settingsPushText.includes("Les mêmes messages que ntfy") &&
      (settingsPushText.includes("Activer les notifications") ||
        settingsPushText.includes("Ce navigateur ne prend pas en charge") ||
        settingsPushText.includes("Autorise les notifications")),
    settingsPushText.slice(settingsPushText.indexOf("Notifications")),
  );
  const desktopUa = await evaluate("navigator.userAgent");
  await send("Emulation.setUserAgentOverride", {
    userAgent: "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
  });
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  // A hash-only navigation keeps the document: leave first so the new user agent applies.
  await open("/");
  await open("/settings#notifications");
  await waitText("Sur iPhone, installe d’abord Dozy.");
  const iosText: string = await evaluate(mainText);
  check(
    "iOS Safari asks for Home Screen before notifications",
    iosText.includes("Sur l’écran d’accueil") && !iosText.includes("Activer les notifications"),
    iosText.slice(iosText.indexOf("Notifications")),
  );
  await send("Emulation.setUserAgentOverride", { userAgent: desktopUa });
  await send("Emulation.clearDeviceMetricsOverride");
  await sleep(100);

  // Mobile live indicator needs to be visible where .top is hidden.
  await open("/");
  await waitText("La relève de ce matin");
  await waitFor("live stamp connected", "document.querySelector('.stamp.live')?.textContent?.includes('En direct')");
  check(
    "desktop live indicator is shown",
    (await evaluate("getComputedStyle(document.querySelector('.stamp.live')).display")) !== "none",
  );
  check(
    "mobile live indicator is hidden on desktop",
    (await evaluate("getComputedStyle(document.querySelector('.mobile-live')).display")) === "none",
  );
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  await sleep(200);
  check(
    "mobile live indicator shows connected",
    (await evaluate("getComputedStyle(document.querySelector('.mobile-live')).display")) !== "none" &&
      (await evaluate("document.querySelector('.mobile-live')?.textContent?.replace(/\\s+/g, ' ').trim()")) === "En direct",
  );
  await send("Emulation.clearDeviceMetricsOverride");
  await sleep(100);

  // Live refresh: hold the pending update through the API and watch the open page update itself.
  await open("/");
  await waitText("La relève de ce matin");
  await waitFor("SSE connected", "document.querySelector('.stamp.live')?.textContent?.includes('En direct')");
  await evaluate("window.__dozyNoReload = 'kept'");
  const before = await evaluate(mainText);
  check("pending update shown before hold", before.includes("demo/nginx") && before.includes("2 à regarder"), before.slice(0, 200));
  const homeData: any = await (await fetch(`${base}/api/home`)).json();
  const held = await fetch(`${base}/api/update/1/hold`, {
    method: "POST",
    headers: { "x-dozy-csrf": homeData.shell.csrf },
  });
  check("hold request accepted", held.status === 204, held.status);
  await waitFor(
    "SSE removed pending update",
    `!([...document.querySelectorAll('.need h3')].some((el) => el.textContent.includes('demo/nginx'))) &&
     document.querySelector('nav.side .count')?.textContent === '1'`,
    5000,
  );
  check("page did not reload", (await evaluate("window.__dozyNoReload")) === "kept");
  check("no JS errors during live update", errors.length === 0, errors.slice());

  // Saving stays on the page, and the save button exists only while there is something to save.
  const button = (label: string) => `[...document.querySelectorAll('main button')].find((b) => b.textContent.trim() === '${label}')`;
  const type = (selector: string, value: string) =>
    evaluate(`(() => { const input = document.querySelector('${selector}'); input.value = '${value}'; input.dispatchEvent(new Event('input', { bubbles: true })); })()`);
  await open("/settings#updates");
  await waitFor("mature field", "!!document.querySelector('#min_age')");
  await type("#min_age", "2d");
  await waitFor("save appears once edited", `!!(${button("Enregistrer")})`);
  await evaluate(`${button("Annuler")}.click()`);
  await waitFor("cancel restores and hides it", `document.querySelector('#min_age').value !== '2d' && !(${button("Enregistrer")})`);
  await type("#min_age", "2d");
  await waitFor("save is back", `!!(${button("Enregistrer")})`);
  await evaluate(`${button("Enregistrer")}.click()`);
  await waitFor("saved in place", `document.querySelector('.toast')?.textContent.includes('Enregistré') && document.querySelector('#min_age').value === '2d' && !(${button("Enregistrer")})`);

  // A number field must reach the server as text.
  await type("#risk_threshold", "75");
  await waitFor("save appears for the threshold", `!!(${button("Enregistrer")})`);
  await evaluate(`${button("Enregistrer")}.click()`);
  await waitFor("the threshold is saved", `document.querySelector('#risk_threshold').value === '75' && !(${button("Enregistrer")}) && !document.querySelector('.alert')`);

  await open("/settings#webhooks");
  await waitFor("webhooks tab", `!!(${button("Ajouter un webhook")})`);
  await evaluate(`${button("Ajouter un webhook")}.click()`);
  await waitFor("webhook form", "!!document.querySelector('#webhook_name')");
  await type("#webhook_name", "site");
  await type("#webhook_project", "demo");
  await type("#webhook_services", "nginx");
  await evaluate(`${button("Créer")}.click()`);
  await waitFor("the new address and token are shown", "document.querySelector('.reveal')?.textContent.includes('/api/webhooks/trigger/site')");
  const token: string = await evaluate("[...document.querySelectorAll('.reveal code')][1].textContent");
  const triggered = await fetch(`${base}/api/webhooks/trigger/site`, { method: "POST", headers: { "x-dozy-token": token } });
  check("the generated token works at once", triggered.status === 202, triggered.status);
  await waitFor("the webhook is listed", "document.querySelector('.rows')?.textContent.includes('demo — nginx')");
  await evaluate(`${button("Supprimer")}.click()`);
  await waitFor("delete asks first", "!!document.querySelector('dialog')");
  await evaluate("document.querySelector('dialog button.primary').click()");
  await waitFor("the webhook is gone", "!document.querySelector('.rows') && !document.querySelector('.reveal')");
  check("settings have no JS errors", errors.length === 0, errors.slice());

  // Offline state: kill the server and wait for the stream to report it.
  server.kill();
  await server.exited;
  await waitFor(
    "offline banner",
    `document.querySelector('.banner')?.textContent?.includes('Flux coupé, données peut-être périmées')`,
    5000,
  );
  check(
    "offline banner appears after the stream drops",
    (await evaluate("document.querySelector('.banner')?.textContent?.includes('reconnexion')")) === true,
  );
  await send("Emulation.setDeviceMetricsOverride", { width: 390, height: 844, deviceScaleFactor: 1, mobile: true });
  await sleep(200);
  check(
    "mobile live indicator shows offline",
    (await evaluate("document.querySelector('.mobile-live')?.textContent?.replace(/\\s+/g, ' ').trim()")) === "Hors ligne",
  );
  await send("Emulation.clearDeviceMetricsOverride");
} catch (error) {
  failures++;
  console.log(`FAIL the test stopped: ${String(error)}`);
  try {
    console.log("server log:\n" + (await Bun.file(serverLog).text()));
  } catch {}
} finally {
  try {
    ws?.close();
  } catch {}
  chrome?.kill();
  if (server && server.exitCode === null) server.kill();
  await Promise.allSettled([chrome?.exited, server?.exited].filter(Boolean));
  try {
    rmSync(root, { recursive: true, force: true });
  } catch {}
  console.log(failures ? `${failures} check(s) failed` : "all checks passed");
  process.exitCode = failures ? 1 : 0;
}
