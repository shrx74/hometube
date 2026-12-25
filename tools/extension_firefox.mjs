// Tries the extension in Firefox or LibreWolf, with an invented YouTube, a stand-in for HomeTube and a
// profile that is thrown away.
//
//   node tools/extension_firefox.mjs librewolf
//
// Nothing reaches the internet: YouTube's names lead to a small server on this computer. The browser
// has an empty home, so the HomeTube that is installed is never opened.
import { spawn, execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import { createServer } from "node:https";
import { connect, createServer as freePort } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";

const EXTENSION = resolve(dirname(fileURLToPath(import.meta.url)), "../extension");
const ID = "hometube@shrx74.github.io";
const YOUTUBE = "https://www.youtube.com";
const video = (id) => `hometube://www.youtube.com/watch?v=${id}`;
const PAGE = `<!doctype html><title>Invented YouTube</title><video></video>
<p><a id="video" href="/watch?v=aaaaaaaaaaa&pp=x"><span>A video</span></a>
<p><a id="tab" target="_blank" href="${YOUTUBE}/watch?v=ccccccccccc">A new tab</a>
<p><a id="channel" href="/@name">A channel</a>
<script>window.played = true;</script>`;

/** Without a screen no window ever loses the focus, so this says it did. */
const COME_BACK = "window.dispatchEvent(new Event('blur')); window.dispatchEvent(new Event('focus'))";

const wait = (ms) => new Promise((ok) => setTimeout(ok, ms));
async function until(what, done, seconds = 10) {
  for (const end = Date.now() + seconds * 1000; Date.now() < end; await wait(100)) {
    if (await Promise.resolve(done()).catch(() => false)) return;
  }
  throw new Error(`waited in vain until ${what}`);
}

/** The browser's own remote control. */
class Browser {
  constructor(socket) {
    this.socket = socket;
    this.waiting = new Map();
    this.next = 0;
    let rest = Buffer.alloc(0);
    socket.on("data", (d) => {
      rest = Buffer.concat([rest, d]);
      for (let at; (at = rest.indexOf(":")) > 0; ) {
        const end = at + 1 + Number(rest.subarray(0, at));
        if (rest.length < end) return;
        const said = JSON.parse(rest.subarray(at + 1, end));
        rest = rest.subarray(end);
        if (!Array.isArray(said)) continue; // Its greeting.
        const [, id, error, result] = said;
        this.waiting.get(id)?.(error, result);
      }
    });
  }

  send(command, params = {}) {
    const id = ++this.next;
    const text = JSON.stringify([0, id, command, params]);
    this.socket.write(`${Buffer.byteLength(text)}:${text}`);
    return new Promise((ok, no) => {
      const late = setTimeout(() => no(new Error(`${command}: no answer`)), 20000);
      this.waiting.set(id, (error, result) => {
        clearTimeout(late);
        if (error) no(new Error(`${command}: ${error.error} ${error.message}`));
        else ok(result && "value" in result ? result.value : result);
      });
    });
  }

  run(script, ...args) {
    return this.send("WebDriver:ExecuteScript", { script, args });
  }

  /** Runs in the browser itself instead of in a page. */
  async inside(script, ...args) {
    await this.send("Marionette:SetContext", { value: "chrome" });
    try {
      return await this.send("WebDriver:ExecuteAsyncScript", {
        script: `const args = [...arguments], done = args.pop();
          (async () => { ${script} })().then((v) => done({ v }), (e) => done({ e: String(e) }));`,
        args,
      }).then(({ v, e }) => {
        if (e) throw new Error(e);
        return v;
      });
    } finally {
      await this.send("Marionette:SetContext", { value: "content" });
    }
  }

  go(url) {
    return this.send("WebDriver:Navigate", { url });
  }

  async click(what) {
    const found = await this.send("WebDriver:FindElement", { using: "css selector", value: what });
    await this.send("WebDriver:ElementClick", { id: Object.values(found)[0] });
  }

  tabs() {
    return this.inside("return gBrowser.tabs.map((t) => t.linkedBrowser.currentURI.spec);");
  }

  /** What the browser is asking on top of the page in front, if anything. */
  question() {
    return this.inside(`const d = gBrowser.getTabDialogBox(gBrowser.selectedBrowser).getTabDialogManager()._dialogs[0];
      return d?._frame?.contentDocument?.documentURI ?? null;`);
  }

  /** Answers the question whether HomeTube may open with "always". */
  allow() {
    return this.inside(`const d = gBrowser.getTabDialogBox(gBrowser.selectedBrowser).getTabDialogManager()._dialogs[0];
      const doc = d._frame.contentDocument;
      const box = doc.querySelector("#remember, checkbox");
      if (box && !box.checked) box.click();
      const text = doc.documentElement.textContent.replace(/\\s+/g, " ").trim();
      const yes = doc.querySelector("dialog").getButton("accept");
      await new Promise((ok) => { const t = setInterval(() => { if (!yes.disabled) { clearInterval(t); ok(); } }, 50); });
      yes.click();
      return text;`);
  }

  rights(what) {
    return this.inside(
      `const { ExtensionPermissions } = ChromeUtils.importESModule("resource://gre/modules/ExtensionPermissions.sys.mjs");
       const sites = { origins: ["*://*.youtube.com/*", "*://youtu.be/*"], permissions: [] };
       if (args[1]) await ExtensionPermissions[args[1]](args[0], sites, WebExtensionPolicy.getByID(args[0]).extension);
       return (await ExtensionPermissions.get(args[0])).origins;`,
      ID,
      what,
    );
  }
}

async function start(program, dir, web) {
  const port = await new Promise((ok) => {
    const s = freePort().listen(0, "127.0.0.1", () => {
      const { port } = s.address();
      s.close(() => ok(port));
    });
  });
  const apps = join(dir, "share/applications");
  for (const d of ["profile", "config", "cache", "run"]) mkdirSync(join(dir, d), { mode: 0o700 });
  mkdirSync(apps, { recursive: true });
  const standIn = join(dir, "stand-in");
  writeFileSync(standIn, `#!/bin/sh\necho "$1" >> "${dir}/opened"\n`);
  chmodSync(standIn, 0o755);
  writeFileSync(join(apps, "stand-in.desktop"),
    `[Desktop Entry]\nType=Application\nName=Stand-in\nExec=${standIn} %u\nMimeType=x-scheme-handler/hometube;\n`);
  writeFileSync(join(apps, "mimeinfo.cache"), "[MIME Cache]\nx-scheme-handler/hometube=stand-in.desktop;\n");
  writeFileSync(join(dir, "config/mimeapps.list"), "[Default Applications]\nx-scheme-handler/hometube=stand-in.desktop\n");
  const prefs = {
    "marionette.port": port,
    "network.dns.localDomains": "www.youtube.com,youtu.be,other.example",
    "network.socket.forcePort": `443=${web}`,
    "network.trr.mode": 5,
    "network.proxy.type": 0,
    "browser.shell.checkDefaultBrowser": false,
    "browser.aboutwelcome.enabled": false,
    "datareporting.policy.dataSubmissionEnabled": false,
    "app.update.enabled": false,
    "extensions.update.enabled": false,
  };
  writeFileSync(join(dir, "profile/user.js"),
    Object.entries(prefs).map(([k, v]) => `user_pref(${JSON.stringify(k)}, ${JSON.stringify(v)});\n`).join(""));
  const env = {
    PATH: "/usr/bin:/bin", HOME: dir, LANG: "en_US.UTF-8", MOZ_HEADLESS: "1", MOZ_REMOTE_ALLOW_SYSTEM_ACCESS: "1",
    XDG_CONFIG_HOME: join(dir, "config"), XDG_CACHE_HOME: join(dir, "cache"), XDG_RUNTIME_DIR: join(dir, "run"),
    XDG_DATA_HOME: join(dir, "share"), XDG_DATA_DIRS: "/usr/share",
  };
  const flags = ["--headless", "--no-remote", "--marionette", "--remote-allow-system-access", "--profile", join(dir, "profile")];
  const child = spawn(program, flags, { env, stdio: "ignore", detached: true });
  let socket;
  await until("the browser is there", () => new Promise((ok, no) => {
    socket = connect(port, "127.0.0.1", () => ok(true)).once("error", no);
  }), 60);
  const browser = new Browser(socket);
  await wait(200);
  await browser.send("WebDriver:NewSession", { acceptInsecureCerts: true, pageLoadStrategy: "none" });
  return { browser, child };
}

async function trials(browser, opened) {
  await browser.send("Addon:Install", { path: EXTENSION, temporary: true });
  await until("the extension may see YouTube", async () => (await browser.rights()).length === 2);
  await wait(500);

  // From another site to a video: nothing of it plays, and HomeTube gets it.
  await browser.go("https://other.example/");
  await until("the other site is there", () => browser.run("return document.querySelector('#video') !== null"));
  assert.equal(await browser.question(), null);
  await browser.go(`${YOUTUBE}/watch?v=bbbbbbbbbbb&t=42&pp=track`);
  await until("the browser asks", async () => (await browser.question()) !== null);
  console.log("    it asks:", await browser.allow());
  await until("HomeTube has it", () => opened().length === 1);
  assert.deepEqual(opened(), [video("bbbbbbbbbbb") + "&t=42"]);
  assert.equal(await browser.run("return document.querySelector('video')"), null, "the video isn't here");
  console.log("ok  a link to a video");

  // Coming back to the browser leads to the page from before.
  await browser.run(COME_BACK);
  await until("the page from before is back", () => browser.run("return location.host === 'other.example'"));
  console.log("ok  the page from before comes back");

  // Without another question from now on, and in one's own tab, which goes again.
  await browser.go(YOUTUBE);
  await until("YouTube is there", () => browser.run("return window.wrappedJSObject?.played ?? window.played"));
  await browser.click("#video span");
  await until("HomeTube has the second", () => opened().length === 2);
  assert.equal(opened()[1], video("aaaaaaaaaaa"));
  assert.equal(await browser.run("return location.pathname"), "/", "the page stays");
  console.log("ok  a video that is clicked on YouTube");

  // A tab that was only opened for a video goes again.
  await browser.go("https://other.example/");
  await until("the other site is there", () => browser.run("return location.host === 'other.example' && !!document.querySelector('#tab')"));
  const [first] = await browser.send("WebDriver:GetWindowHandles");
  await browser.click("#tab");
  await until("HomeTube has the third", () => opened().length === 3);
  assert.equal(opened()[2], video("ccccccccccc"));
  const second = (await browser.send("WebDriver:GetWindowHandles")).find((h) => h !== first);
  await browser.send("WebDriver:SwitchToWindow", { handle: second });
  await browser.run(COME_BACK);
  await until("the tab is gone", async () => (await browser.tabs()).length === 1);
  await browser.send("WebDriver:SwitchToWindow", { handle: first });
  console.log("ok  a video in a new tab");

  // YouTube changes the address without loading the page.
  await browser.go(YOUTUBE);
  await until("YouTube is there", () => browser.run("return document.querySelector('video') !== null"));
  const count = opened().length;
  await browser.run(`history.pushState(null, "", "/watch?v=ddddddddddd");
    document.dispatchEvent(new CustomEvent("yt-navigate-finish", { bubbles: true }))`);
  await until("HomeTube has the next", () => opened().length === count + 1);
  assert.equal(opened().at(-1), video("ddddddddddd"));
  assert.equal(await browser.run("return document.querySelector('video')"), null);
  console.log("ok  a video YouTube goes to by itself");

  // Loading it again neither opens it twice nor plays it here.
  await browser.run("location.reload()");
  await wait(1500);
  assert.equal(opened().length, count + 1);
  assert.equal(await browser.run("return document.querySelector('video')"), null);
  console.log("ok  the same page again");

  // The switch.
  const host = await browser.inside("return WebExtensionPolicy.getByID(args[0]).mozExtensionHostname;", ID);
  const flip = async () => {
    await browser.go(`moz-extension://${host}/options.html`);
    await until("the settings are there", () => browser.run("return document.querySelector('#redirect') !== null"));
    await wait(300);
    await browser.click("#redirect");
    await wait(500);
    return browser.run("return document.querySelector('#redirect').checked");
  };
  assert.equal(await flip(), false);
  await browser.go(`${YOUTUBE}/watch?v=eeeeeeeeeee`);
  await until("the video is here", () => browser.run("return document.querySelector('video') !== null"));
  assert.equal(opened().length, count + 1);
  assert.equal(await flip(), true);
  await browser.go(`${YOUTUBE}/watch?v=eeeeeeeeeee`);
  await until("HomeTube has it again", () => opened().length === count + 2);
  console.log("ok  the switch");

  // Replacing an older version gives no new rights, so the person has to be asked.
  await browser.go("https://other.example/");
  await browser.rights("remove");
  await browser.send("Addon:Install", { path: EXTENSION, temporary: true });
  await until("its settings open", async () => (await browser.tabs()).some((t) => t.endsWith("/options.html")));
  console.log("ok  without the rights it asks for them");
}

const program = process.argv[2];
assert.ok(program, "name a browser: node tools/extension_firefox.mjs librewolf");
const dir = mkdtempSync(join(tmpdir(), "hometube-firefox-"));
const [key, cert] = [join(dir, "key.pem"), join(dir, "cert.pem")];
execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=www.youtube.com",
  "-keyout", key, "-out", cert], { stdio: "ignore" });
const server = createServer({ key: readFileSync(key), cert: readFileSync(cert) }, (_, answer) => {
  answer.setHeader("content-type", "text/html").end(PAGE);
});
await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
const opened = () => (existsSync(join(dir, "opened")) ? readFileSync(join(dir, "opened"), "utf8").trim().split("\n") : []);
let child;
try {
  const started = await start(program, dir, server.address().port);
  child = started.child;
  await trials(started.browser, opened);
} catch (e) {
  console.error("opened:", opened());
  throw e;
} finally {
  if (child) {
    const gone = new Promise((ok) => child.on("exit", ok));
    // Everything it started is in a group of its own, so nothing else can be hit.
    process.kill(-child.pid, "SIGKILL");
    await gone;
  }
  server.closeAllConnections();
  server.close();
  await rm(dir, { recursive: true, force: true, maxRetries: 20, retryDelay: 200 });
}
process.exit();
