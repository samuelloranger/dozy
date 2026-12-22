// Icon candidates. Flat colours only; one idea each: dozing, but one eye stays open.
const NIGHT = "#14303a", SKY = "#5bb8cc", MOON = "#ffd98a", CREAM = "#fff6e3", INK = "#0d2027";
const tile = (body: string) => `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" role="img" aria-label="Dozy"><rect width="512" height="512" rx="116" fill="${NIGHT}"/>${body}</svg>\n`;
const z = (x: number, y: number, s: number, c: string) =>
  `<path d="M${x} ${y}h${s}l${-s} ${s}h${s}" fill="none" stroke="${c}" stroke-width="${s * 0.26}" stroke-linecap="round" stroke-linejoin="round"/>`;

const icons: Record<string, string> = {
  // A: an owl with one lid down and one eye open.
  owl: tile(`<g transform="translate(0 -24)">
    <path d="M88 134c0-18 20-28 34-16l66 54c21-9 44-14 68-14s47 5 68 14l66-54c14-12 34-2 34 16v164c0 90-75 144-168 144S88 388 88 298z" fill="${SKY}"/>
    <circle cx="180" cy="278" r="74" fill="#2f7f97"/><circle cx="332" cy="278" r="74" fill="${CREAM}"/>
    <path d="M136 282c18 30 70 30 88 0M146 300l-10 18M180 307v21M214 300l10 18" fill="none" stroke="${CREAM}" stroke-width="15" stroke-linecap="round" stroke-linejoin="round"/>
    <circle cx="332" cy="282" r="40" fill="${INK}"/><circle cx="348" cy="266" r="14" fill="${CREAM}"/>
    <path d="M228 346h56l-28 44z" fill="${MOON}" stroke="${MOON}" stroke-width="16" stroke-linejoin="round"/></g>`),
  // B: a sleepy crescent moon, peeking.
  moon: tile(`
    <path d="M300 72C186 78 96 168 96 278c0 92 74 166 166 166 76 0 142-50 164-120-24 16-52 24-82 22-88-4-152-76-148-164 2-48 44-90 104-110z" fill="${MOON}"/>
    <path d="M150 262c12 18 40 18 52 0" fill="none" stroke="${INK}" stroke-width="17" stroke-linecap="round"/>
    <circle cx="226" cy="340" r="27" fill="${INK}"/><circle cx="236" cy="330" r="9" fill="${CREAM}"/>
    ${z(318, 148, 58, SKY)}${z(398, 86, 36, SKY)}`),
  // C: a round sleeper with a nightcap.
  nightcap: tile(`
    <circle cx="256" cy="298" r="152" fill="${CREAM}"/>
    <path d="M112 250C118 150 178 92 262 92c70 0 118 34 140 92l22 66c-14 4-28 2-38-8l-26-44c-30 34-132 62-248 52z" fill="${SKY}"/>
    <circle cx="420" cy="262" r="32" fill="${MOON}"/>
    <path d="M166 316c14 22 48 22 62 0" fill="none" stroke="${INK}" stroke-width="19" stroke-linecap="round"/>
    <circle cx="315" cy="322" r="30" fill="${INK}"/><circle cx="326" cy="311" r="10" fill="${CREAM}"/>
    <path d="M236 386c12 12 30 12 42 0" fill="none" stroke="${INK}" stroke-width="15" stroke-linecap="round"/>`),
  // D: a half-closed lid that doubles as a sunrise.
  dawn: tile(`
    <path d="M76 300c40-96 108-148 180-148s140 52 180 148c-40 72-108 112-180 112S116 372 76 300z" fill="${CREAM}"/>
    <circle cx="256" cy="312" r="72" fill="${NIGHT}"/><circle cx="282" cy="296" r="20" fill="${CREAM}"/>
    <path d="M76 300c40-96 108-148 180-148s140 52 180 148c-56-30-116-44-180-44s-124 14-180 44z" fill="${MOON}"/>
    <path d="M256 70v36M140 100l20 30M372 100l-20 30" stroke="${MOON}" stroke-width="22" stroke-linecap="round"/>`),
};

for (const [k, v] of Object.entries(icons)) await Bun.write(`dozy-${k}.svg`, v);
const names: Record<string, string> = { owl: "Chouette", moon: "Lune", nightcap: "Bonnet de nuit", dawn: "Paupière à l’aube" };
await Bun.write("index.html", `<!doctype html><html lang="fr"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Dozy, icônes</title>
<style>body{margin:0;padding:24px 16px;background:#eef4f4;color:#131617;font:15px/1.45 system-ui,sans-serif}main{max-width:900px;margin:auto;display:grid;gap:16px;grid-template-columns:repeat(auto-fit,minmax(280px,1fr))}
h1{font-size:22px;max-width:900px;margin:0 auto 16px}section{background:#fff;border-radius:16px;padding:20px}h2{font-size:16px;margin:0 0 12px}.big svg{width:100%;max-width:240px;display:block;margin:auto}
.row{display:flex;gap:16px;align-items:center;justify-content:center;margin-top:16px}.s64 svg{width:64px}.s32 svg{width:32px}.s16 svg{width:16px}.row svg{display:block;height:auto}.lock{display:flex;gap:8px;align-items:center;font-weight:600}.lock svg{width:28px}</style>
<h1>Dozy : il somnole, mais garde un œil ouvert</h1><main>${Object.entries(icons).map(([k, v]) => `<section><h2>${names[k]}</h2><div class="big">${v}</div><div class="row"><span class="s64">${v}</span><span class="s32">${v}</span><span class="s16">${v}</span><span class="lock">${v}Dozy</span></div></section>`).join("")}</main></html>`);
