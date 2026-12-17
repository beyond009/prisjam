// A small Chrome DevTools Protocol client for the UI checks: starts a Chromium browser (Edge on
// Windows, the nearest to the app's WebView2; Chrome elsewhere) or attaches to one already
// listening, and drives a page. No dependencies: Node's own fetch and WebSocket.
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** The browser to start: $CHROME, else the usual places on each system. */
export function findBrowser() {
  if (process.env.CHROME) return process.env.CHROME;
  const win = ["C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe", "C:/Program Files/Microsoft/Edge/Application/msedge.exe", "C:/Program Files/Google/Chrome/Application/chrome.exe"];
  const mac = ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge", "/Applications/Chromium.app/Contents/MacOS/Chromium"];
  const list = process.platform === "win32" ? win : process.platform === "darwin" ? mac : [];
  for (const p of list) if (existsSync(p)) return p;
  for (const name of ["google-chrome", "google-chrome-stable", "chromium", "chromium-browser"]) {
    try {
      return execFileSync("which", [name], { encoding: "utf8" }).trim();
    } catch {
      // not this one
    }
  }
  throw new Error("no Chromium browser found: set CHROME to one");
}

/** The first page target of a browser listening on `port`, waiting up to `ms` for it. */
export async function pageTarget(port, ms = 20000) {
  const until = Date.now() + ms;
  for (;;) {
    // Chromium listens on 127.0.0.1; some builds on [::1] only
    for (const host of ["127.0.0.1", "[::1]"]) {
      try {
        const list = await (await fetch(`http://${host}:${port}/json`)).json();
        const p = list.find((x) => x.type === "page" && x.webSocketDebuggerUrl);
        if (p) return p;
      } catch {
        // not listening yet
      }
    }
    if (Date.now() > until) throw new Error(`nothing to debug on port ${port}`);
    await sleep(250);
  }
}

/** Starts a headless browser; `args` are added to its command line. */
export async function launch({ width = 1440, height = 900, args = [] } = {}) {
  const port = 9300 + Math.floor(Math.random() * 600);
  const profile = mkdtempSync(join(tmpdir(), "prisjam-ui-"));
  const exe = findBrowser();
  const proc = spawn(
    exe,
    [
      "--headless=new",
      `--remote-debugging-port=${port}`,
      `--user-data-dir=${profile}`,
      "--no-first-run",
      "--no-default-browser-check",
      "--disable-gpu",
      `--window-size=${width},${height}`,
      ...(process.platform === "linux" ? ["--no-sandbox"] : []),
      ...args,
      "about:blank",
    ],
    { stdio: "ignore" },
  );
  const target = await pageTarget(port);
  const page = await connect(target.webSocketDebuggerUrl);
  await page.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
  return {
    exe,
    page,
    async close() {
      page.close();
      proc.kill();
      await sleep(300);
      try {
        rmSync(profile, { recursive: true, force: true });
      } catch {
        // the browser may still hold it on Windows
      }
    },
  };
}

/** A page over its DevTools WebSocket: send(), eval(), events, and what went wrong on it. */
export async function connect(wsUrl) {
  const ws = new WebSocket(wsUrl);
  await new Promise((ok, fail) => {
    ws.onopen = ok;
    ws.onerror = () => fail(new Error(`can't connect to ${wsUrl}`));
  });
  let id = 0;
  const pending = new Map();
  const handlers = new Map();
  /** Uncaught exceptions and console.error calls, as text. */
  const problems = [];
  ws.onmessage = (m) => {
    const d = JSON.parse(typeof m.data === "string" ? m.data : m.data.toString());
    if (d.id && pending.has(d.id)) {
      const { ok, fail, method } = pending.get(d.id);
      pending.delete(d.id);
      if (d.error) fail(new Error(`${method}: ${d.error.message}`));
      else ok(d.result);
      return;
    }
    if (d.method === "Runtime.exceptionThrown") {
      const e = d.params.exceptionDetails;
      problems.push(`exception: ${e.exception?.description ?? e.text}`.slice(0, 600));
    } else if (d.method === "Runtime.consoleAPICalled" && d.params.type === "error") {
      problems.push(`console.error: ${d.params.args.map((a) => a.value ?? a.description).join(" ")}`.slice(0, 600));
    }
    for (const h of handlers.get(d.method) ?? []) h(d.params);
  };
  const send = (method, params = {}) =>
    new Promise((ok, fail) => {
      const i = ++id;
      pending.set(i, { ok, fail, method });
      ws.send(JSON.stringify({ id: i, method, params }));
    });
  await send("Runtime.enable");
  await send("Page.enable");
  return {
    send,
    problems,
    on(method, h) {
      handlers.set(method, [...(handlers.get(method) ?? []), h]);
    },
    /** Evaluates an expression in the page (awaiting a promise) and returns its value. */
    async eval(expr) {
      const r = await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true });
      if (r.exceptionDetails) throw new Error(`in the page: ${r.exceptionDetails.exception?.description ?? r.exceptionDetails.text}`);
      return r.result.value;
    },
    /** Waits until an expression is truthy in the page; returns its value (a DOM node comes back as
     * undefined: test it with `!!`). */
    async waitFor(expr, what, ms = 10000) {
      const until = Date.now() + ms;
      for (;;) {
        let v;
        try {
          v = await this.eval(expr);
        } catch {
          v = undefined;
        }
        if (v) return v;
        if (Date.now() > until) throw new Error(`timed out waiting for ${what}`);
        await sleep(100);
      }
    },
    async navigate(url) {
      const loaded = new Promise((r) => {
        const h = () => r();
        handlers.set("Page.loadEventFired", [h]);
      });
      await send("Page.navigate", { url });
      await loaded;
    },
    async screenshot() {
      const r = await send("Page.captureScreenshot", { format: "png" });
      return Buffer.from(r.data, "base64");
    },
    close() {
      ws.close();
    },
  };
}
