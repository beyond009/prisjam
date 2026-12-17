// Looks inside the installed app on Windows, through WebView2's DevTools port (the app started
// with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=PORT): the page loads without
// an error, the backend answers (version, languages, library), a Guitar Pro file goes into the
// tab library and its score page draws, and Settings opens. Screenshots go to OUT.
//
//   node tools/ci/app_probe.mjs PORT VERSION FILE.gp5 [OUT]
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { connect, pageTarget, sleep } from "./cdp.mjs";

const [port = "9222", version, gpFile, out = "app-probe"] = process.argv.slice(2);
if (!version || !gpFile) {
  console.error("usage: node tools/ci/app_probe.mjs PORT VERSION FILE.gp5 [OUT]");
  process.exit(2);
}
mkdirSync(out, { recursive: true });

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

const target = await pageTarget(+port, 60000);
console.log(`page: ${target.url}`);
const page = await connect(target.webSocketDebuggerUrl);
const shot = async (name) => writeFileSync(join(out, `${name}.png`), await page.screenshot());
const invoke = (cmd, args = {}) => page.eval(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args)})`);
const clickText = (sel, text) =>
  page.eval(`(() => { const b = [...document.querySelectorAll(${JSON.stringify(sel)})].find((x) => x.textContent.trim().startsWith(${JSON.stringify(text)})); if (!b) return false; b.click(); return true; })()`);

await check("the page loads again without an error", async () => {
  // reloaded with the console watched from the start
  const loaded = new Promise((r) => page.on("Page.loadEventFired", r));
  await page.send("Page.reload", { ignoreCache: true });
  await loaded;
  await page.waitFor(`document.querySelector("#root")?.childElementCount > 0`, "the app drawn", 20000);
  await sleep(3000);
  await shot("start");
});

await check(`the backend answers: version ${version}, languages, library`, async () => {
  const v = await invoke("plugin:app|version");
  expect(v === version, `version ${v}`);
  const locales = await invoke("system_locales");
  expect(Array.isArray(locales) && locales.length > 0, `system_locales: ${JSON.stringify(locales)}`);
  expect(Array.isArray(await invoke("library_list")), "library_list isn't a list");
});

let tabTitle = "";
await check("a Guitar Pro file goes into the tab library", async () => {
  const r = await invoke("tablib_add_files", { paths: [resolve(gpFile)] });
  expect(r.failed.length === 0 && r.added.length === 1, `added ${r.added.length}, failed ${JSON.stringify(r.failed)}`);
  tabTitle = r.added[0].title;
  const s = await invoke("tablib_score", { id: r.added[0].id });
  expect(s.tracks.length > 0 && s.bars.length > 0, "its score is empty");
});

await check("its score page draws in WebView2", async () => {
  expect(await clickText(".rail button, nav button, button", "Tabs"), "no Tabs button");
  await page.waitFor(`!!document.querySelector(".tablib-tabs")`, "the tab library");
  await page.eval(`[...document.querySelectorAll(".tablib-tabs button")].pop().click(); 1`);
  await page.waitFor(`!!document.querySelector(".tablib-row:not(.skel)")`, "the tab in My tabs");
  await page.eval(`(() => { const r = [...document.querySelectorAll(".tablib-row:not(.skel)")].find((x) => x.textContent.includes(${JSON.stringify(tabTitle)})) ?? document.querySelector(".tablib-row:not(.skel)"); r.dispatchEvent(new MouseEvent("dblclick", { bubbles: true })); return 1; })()`);
  await page.waitFor(`document.querySelectorAll(".score-system").length > 0`, "the score page", 20000);
  await sleep(800);
  const frets = await page.eval(`document.querySelectorAll(".sp-fret").length`);
  const heads = await page.eval(`document.querySelectorAll(".sp-nh").length`);
  expect(frets > 0 && heads > 0, `${frets} fret numbers, ${heads} noteheads`);
  await shot("score");
});

await check("staff alone and tab alone", async () => {
  await page.eval(`document.querySelectorAll(".score-toolbar .seg-ctl:not(.panels) button")[1].click(); 1`);
  await sleep(500);
  expect((await page.eval(`document.querySelectorAll(".sp-fret").length`)) === 0, "frets with the staff alone");
  await page.eval(`document.querySelectorAll(".score-toolbar .seg-ctl:not(.panels) button")[2].click(); 1`);
  await sleep(500);
  expect((await page.eval(`document.querySelectorAll(".sp-std").length`)) === 0, "a staff with the tab alone");
  await page.eval(`document.querySelectorAll(".score-toolbar .seg-ctl:not(.panels) button")[0].click(); 1`);
  await sleep(300);
});

await check("Settings opens, with the new-version switch", async () => {
  expect(await clickText("button", "Settings"), "no Settings button");
  await sleep(800);
  expect(await clickText("button, [role=tab]", "Appearance"), "no Appearance tab");
  await page.waitFor(`document.body.textContent.includes("Tell me about new versions")`, "the new-version switch");
  await shot("settings");
  await page.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
});

await check("no uncaught exception or console error", async () => {
  expect(page.problems.length === 0, page.problems.join("\n"));
});

page.close();
const failed = results.filter(([, e]) => e);
console.log(`\n${results.length - failed.length} of ${results.length} checks passed`);
process.exit(failed.length ? 1 : 0);
