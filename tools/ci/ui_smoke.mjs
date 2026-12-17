// Walks the UI in a real browser, against the page built with its mock backend: a song, its score
// page in every notation, zoom, scrolling a long score, printing, the second voice, tuplets and
// the drum staff, then the language offer and the new-version notice. Any uncaught exception or
// console.error fails it. Screenshots go to OUT for a look at how the platform draws it.
//
//   (cd app && NODE_ENV=development pnpm exec vite build --mode development --outDir dist-smoke)
//   node tools/ci/ui_smoke.mjs app/dist-smoke [OUT]
//
// The browser is Edge on Windows (the app's WebView2 is Edge), Chrome elsewhere; $CHROME
// overrides. Exits 1 if any check fails.
import { createServer } from "node:http";
import { mkdirSync, readFileSync, writeFileSync, existsSync, statSync } from "node:fs";
import { extname, join, resolve } from "node:path";
import { launch, sleep } from "./cdp.mjs";

const [dist = "app/dist-smoke", out = "ui-smoke"] = process.argv.slice(2);
const root = resolve(dist);
if (!existsSync(join(root, "index.html"))) {
  console.error(`no ${join(root, "index.html")}: build the page with its mock first`);
  process.exit(2);
}
mkdirSync(out, { recursive: true });

// ---- the page, served as the app's dev build would be
const TYPES = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".svg": "image/svg+xml", ".png": "image/png", ".woff2": "font/woff2", ".json": "application/json", ".wasm": "application/wasm" };
const server = createServer((req, res) => {
  const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
  let file = join(root, path);
  if (!file.startsWith(root) || !existsSync(file) || statSync(file).isDirectory()) file = join(root, "index.html");
  res.writeHead(200, { "Content-Type": TYPES[extname(file)] ?? "application/octet-stream" });
  res.end(readFileSync(file));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const origin = `http://127.0.0.1:${server.address().port}`;

// ---- a score with what the page has to draw: 64 bars of four kinds, a bass and drums
const note = (string, fret, more = {}) => ({ string, fret, ...more });
const beat = (value, notes, dur = {}) => ({ dur: { value, ...dur }, notes });
const T = { tuplet: [3, 2] };
function guitarBar(m) {
  switch (m % 4) {
    case 0: // a scale up and down in eighths: slanted beams
      return { beats: [0, 2, 4, 5].map((f) => beat(8, [note(3, f)])).concat([5, 3, 1, 0].map((f) => beat(8, [note(2, f)]))) };
    case 1: // triplet eighths (beamed: a number) and triplet quarters (a bracket)
      return { beats: [beat(8, [note(2, 1)], T), beat(8, [note(2, 3)], T), beat(8, [note(1, 0)], T), beat(4, [note(3, 2)], T), beat(4, [note(1, 1)], T), beat(4, [note(3, 4)], T), beat(4, [note(2, 1)])] };
    case 2: // a melody over a bass in the second voice; fret 17 is only ever in the second voice
      return {
        beats: [1, 3, 5, 3].map((f) => beat(8, [note(1, f)])).concat([beat(2, [note(2, 1)])]),
        voice2: [beat(2, [note(6, 17)]), beat(4, []), beat(4, [note(5, 2)])],
      };
    default: // chords with accidentals, a tie, a dead note
      return { beats: [beat(4, [note(1, 2), note(2, 3), note(3, 2)]), beat(4, [note(1, 2, { tie: true }), note(2, 3, { tie: true })]), beat(4, [note(1, 1), note(4, 1)]), beat(4, [note(4, 0, { dead: true })])] };
  }
}
const N = 64;
const score = {
  title: "UI check",
  artist: "Prisjam",
  tempo: 100,
  bars: Array.from({ length: N }, (_, m) => ({ num: 4, den: 4, ...(m % 16 === 0 ? { section: ["Intro", "Verse", "Chorus", "Outro"][m / 16] } : {}) })),
  tracks: [
    { name: "Guitar", instrument: "guitar", strings: [64, 59, 55, 50, 45, 40], frets: 22, program: 29, bars: Array.from({ length: N }, (_, m) => guitarBar(m)) },
    { name: "Bass", instrument: "bass", strings: [43, 38, 33, 28], frets: 22, program: 33, bars: Array.from({ length: N }, () => ({ beats: [0, 2, 3, 5].map((f) => beat(4, [note(3, f)])) })) },
  ],
  drums: [
    {
      name: "Drums",
      instrument: "drums",
      strings: [],
      frets: 0,
      program: 0,
      // hands up (hi-hat and snare), feet down (the kick)
      bars: Array.from({ length: N }, () => ({
        beats: Array.from({ length: 8 }, (_, i) => beat(8, i % 4 === 2 ? [note(1, 42), note(1, 38)] : [note(1, 42)])),
        voice2: [beat(4, [note(1, 36)]), beat(4, []), beat(4, [note(1, 36)]), beat(4, [])],
      })),
    },
  ],
};

// ---- the checks
const results = [];
async function check(name, fn) {
  try {
    await fn();
    results.push([name, null]);
    console.log(`ok    ${name}`);
  } catch (e) {
    results.push([name, e.message]);
    console.log(`FAIL  ${name}: ${e.message}`);
  }
}
const expect = (cond, what) => {
  if (!cond) throw new Error(what);
};

const browser = await launch({ width: 1440, height: 900, args: ["--accept-lang=en-US,zh-CN", "--lang=en-US"] });
const page = browser.page;
console.log(`browser: ${browser.exe}`);
const shot = async (name) => writeFileSync(join(out, `${name}.png`), await page.screenshot());

// GitHub's latest release, answered here: no network, no rate limit
let latestTag = "v99.0.0";
await page.send("Fetch.enable", { patterns: [{ urlPattern: "https://api.github.com/*" }] });
page.on("Fetch.requestPaused", (p) => {
  const body = Buffer.from(JSON.stringify({ tag_name: latestTag, draft: false, prerelease: false })).toString("base64");
  page.send("Fetch.fulfillRequest", {
    requestId: p.requestId,
    responseCode: 200,
    responseHeaders: [
      { name: "Content-Type", value: "application/json" },
      { name: "Access-Control-Allow-Origin", value: "*" },
    ],
    body,
  });
});

/** Loads the page afresh with this localStorage (and the score). */
async function fresh(state = {}) {
  await page.navigate(`${origin}/index.html`);
  const items = { "prisjam.mockScore": JSON.stringify(score), "prisjam.langOffered": "1", "prisjam.lang": "en", "prisjam.fretboardHidden": "1", ...state };
  await page.eval(`localStorage.clear(); ${Object.entries(items)
    .filter(([, v]) => v !== null)
    .map(([k, v]) => `localStorage.setItem(${JSON.stringify(k)}, ${JSON.stringify(v)});`)
    .join(" ")} 1`);
  await page.navigate(`${origin}/index.html`);
  await page.waitFor(`[...document.querySelectorAll("button")].some((b) => b.textContent.startsWith("Midnight Rehearsal"))`, "the song list");
}
async function openScore() {
  await page.eval(`[...document.querySelectorAll("button")].find((b) => b.textContent.startsWith("Midnight Rehearsal")).click(); 1`);
  await page.waitFor(`!!document.querySelector(".open-score:not(:disabled)")`, "the score button");
  await page.eval(`document.querySelector(".open-score").click(); 1`);
  await page.waitFor(`document.querySelectorAll(".score-system").length > 0`, "the score page");
  await sleep(300);
}
const count = (sel) => page.eval(`document.querySelectorAll(${JSON.stringify(sel)}).length`);
const tabTexts = () => page.eval(`[...document.querySelectorAll(".sp-fret")].map((t) => t.textContent)`);
/** Lines in the view, and how many of them are drawn. */
const inView = () =>
  page.eval(`(() => {
    const el = document.querySelector(".score-page-body").getBoundingClientRect();
    const vis = [...document.querySelectorAll(".score-system")].filter((s) => { const r = s.getBoundingClientRect(); return r.bottom > el.top && r.top < el.bottom; });
    return { shown: vis.length, drawn: vis.filter((s) => s.childElementCount > 0).length };
  })()`);
const notation = (i) => page.eval(`document.querySelectorAll(".score-toolbar .seg-ctl:not(.panels) button")[${i}].click(); 1`);

await check("the app starts and opens a song's score", async () => {
  await fresh({ "prisjam.notation": "both", "prisjam.scoreZoom": "1" });
  await openScore();
  expect((await count(".score-system")) >= 10, "a long score has many lines");
});

await check("staff and tab together: noteheads, clefs, fret numbers", async () => {
  expect((await count(".sp-std")) > 0, "no staff drawn");
  expect((await count(".sp-nh")) > 20, "too few noteheads");
  expect((await count(".sp-clefg")) > 0, "no clef");
  expect((await count(".sp-fret")) > 20, "too few fret numbers");
  await shot("score-staff-and-tab");
});

await check("tuplets: a bracket for unbeamed triplet quarters", async () => {
  expect((await count(".sp-tuplet")) > 0, "no tuplet bracket");
});

await check("the second voice: its frets in the tab, its stems down on the staff", async () => {
  expect((await tabTexts()).includes("17"), "the second voice's fret 17 isn't in the tab");
  // in a bar with two voices, some stems end below their noteheads
  const down = await page.eval(`[...document.querySelectorAll(".sp-std .sp-stem")].filter((l) => +l.getAttribute("y2") > +l.getAttribute("y1") + 10).length`);
  expect(down > 0, "no stem pointing down");
});

await check("only the lines near the view are drawn", async () => {
  const lines = await count(".score-system");
  const empty = await page.eval(`[...document.querySelectorAll(".score-system")].filter((s) => s.childElementCount === 0).length`);
  expect(empty > 0 && empty < lines, `${empty} of ${lines} lines empty`);
  const v = await inView();
  expect(v.shown > 0 && v.drawn === v.shown, `${v.drawn} of ${v.shown} lines in view drawn`);
});

await check("scrolling far down draws the lines there", async () => {
  await page.eval(`(() => { const el = document.querySelector(".score-page-body"); el.scrollTop = el.scrollHeight * 0.7; return 1; })()`);
  await sleep(400);
  const v = await inView();
  expect(v.shown > 0 && v.drawn === v.shown, `${v.drawn} of ${v.shown} lines in view drawn`);
  await shot("score-scrolled");
  await page.eval(`document.querySelector(".score-page-body").scrollTop = 0; 1`);
  await sleep(300);
});

await check("staff alone, then tab alone", async () => {
  await notation(1);
  await sleep(300);
  expect((await count(".sp-fret")) === 0, "fret numbers with the staff alone");
  expect((await count(".sp-nh")) > 0, "no noteheads with the staff alone");
  await notation(2);
  await sleep(300);
  expect((await count(".sp-std")) === 0, "a staff with the tab alone");
  expect((await count(".sp-fret")) > 0, "no fret numbers with the tab alone");
  await notation(0);
  await sleep(300);
});

await check("zoom in and back", async () => {
  const before = await page.eval(`document.querySelector(".score-system").getAttribute("height")`);
  await page.eval(`document.querySelectorAll(".zoom-ctl button")[2].click(); 1`);
  await page.waitFor(`document.querySelector(".zoom-ctl .zoom-val").textContent.trim() === "110%"`, "110%");
  const after = await page.eval(`document.querySelector(".score-system").getAttribute("height")`);
  expect(+after > +before, `the first line didn't grow (${before} -> ${after})`);
  expect((await page.eval(`localStorage.getItem("prisjam.scoreZoom")`)) === "1.1", "the zoom isn't kept");
  await page.eval(`document.querySelector(".zoom-ctl .zoom-val").click(); 1`);
  await page.waitFor(`document.querySelector(".zoom-ctl .zoom-val").textContent.trim() === "100%"`, "back to 100%");
});

await check("printing draws every line, and afterwards only those near the view", async () => {
  await page.eval(`document.querySelector('.score-toolbar button[title^="Print"]').click(); 1`);
  await sleep(200);
  const empty = await page.eval(`[...document.querySelectorAll(".score-system")].filter((s) => s.childElementCount === 0).length`);
  expect(empty === 0, `${empty} lines empty while printing`);
  await page.eval(`window.dispatchEvent(new Event("afterprint")); 1`);
  await sleep(300);
  const after = await page.eval(`[...document.querySelectorAll(".score-system")].filter((s) => s.childElementCount === 0).length`);
  expect(after > 0, "every line still drawn after printing");
});

await check("the drum staff, feet with stems down", async () => {
  await page.eval(`[...document.querySelectorAll(".score-part")].pop().click(); 1`);
  await page.waitFor(`!!document.querySelector(".sp-perc")`, "the percussion clef");
  const down = await page.eval(`[...document.querySelectorAll(".sp-stem")].filter((l) => +l.getAttribute("y2") > +l.getAttribute("y1") + 10).length`);
  expect(down > 0, "no drum stem pointing down");
  await shot("score-drums");
});

await check("dark appearance draws the score too", async () => {
  await page.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
  await fresh({ "prisjam.notation": "both" });
  await openScore();
  expect((await count(".sp-nh")) > 20, "too few noteheads in the dark");
  await shot("score-dark");
  await page.send("Emulation.setEmulatedMedia", { features: [] });
});

await check("the computer's other language is offered once, in that language", async () => {
  await fresh({ "prisjam.langOffered": null, "prisjam.lang": null });
  const text = await page.waitFor(`document.querySelector(".notice")?.textContent`, "the language offer");
  expect(/中文/.test(text), `the offer isn't in Chinese: ${text}`);
  await shot("notice-language");
  await page.eval(`document.querySelector(".notice .primary").click(); 1`);
  await page.waitFor(`document.documentElement.lang === "zh-Hans"`, "the page in Chinese");
  expect((await page.eval(`localStorage.getItem("prisjam.lang")`)) === "zh", "the choice isn't kept");
  // asked once only
  await page.navigate(`${origin}/index.html`);
  await sleep(1500);
  expect(!(await page.eval(`!!document.querySelector(".notice")`)), "offered again");
});

await check("a newer version is told about, and can be skipped", async () => {
  await fresh({ "prisjam.mockVersion": "0.1.0" });
  const text = await page.waitFor(`document.querySelector(".notice")?.textContent`, "the new-version notice", 12000);
  expect(text.includes("99.0.0") && text.includes("0.1.0"), `the notice says: ${text}`);
  await shot("notice-update");
  await page.eval(`[...document.querySelectorAll(".notice button")].find((b) => b.textContent.includes("Skip")).click(); 1`);
  expect((await page.eval(`localStorage.getItem("prisjam.updateSkipped")`)) === "99.0.0", "the skip isn't kept");
  await page.navigate(`${origin}/index.html`);
  await sleep(6000);
  expect(!(await page.eval(`!!document.querySelector(".notice")`)), "told again after skipping");
});

await check("no notice when this is the newest", async () => {
  latestTag = "v0.1.0";
  await fresh({ "prisjam.mockVersion": "0.1.0" });
  await sleep(6000);
  expect(!(await page.eval(`!!document.querySelector(".notice")`)), "a notice for the same version");
});

await check("no uncaught exception or console error on the way", async () => {
  expect(page.problems.length === 0, page.problems.join("\n"));
});

await browser.close();
server.close();
const failed = results.filter(([, e]) => e);
console.log(`\n${results.length - failed.length} of ${results.length} checks passed`);
process.exit(failed.length ? 1 : 0);
