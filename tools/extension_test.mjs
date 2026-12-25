// Tries the extension in a real browser, with an invented YouTube and a profile that is thrown away.
//
//   node tools/extension_test.mjs [chromium]
//
// Nothing reaches the internet: every address leads to a small server on this computer.
import { spawn, execFileSync } from "node:child_process";
import { createServer } from "node:https";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";

const EXTENSION = resolve(dirname(fileURLToPath(import.meta.url)), "../extension");
const { forHomeTube } = createRequire(import.meta.url)(join(EXTENSION, "links.js"));
const ID = "dQw4w9WgXcQ";
const WATCH = `https://www.youtube.com/watch?v=${ID}`;
const LINK = `hometube://www.youtube.com/watch?v=${ID}`;

function links() {
  const link = (address, at) => forHomeTube(address, at)?.link ?? null;
  const cases = {
    [`${WATCH}&t=1h2m3s&pp=track&si=me`]: `${LINK}&t=3723`,
    [`https://youtu.be/${ID}?si=me&t=42`]: `${LINK}&t=42`,
    [`https://m.youtube.com/shorts/${ID}`]: LINK,
    [`https://music.youtube.com/watch?v=${ID}&list=RD1`]: LINK,
    "https://www.youtube.com/playlist?list=PLabc_-1&si=me": "hometube://www.youtube.com/playlist?list=PLabc_-1",
    "https://www.youtube.com/@name/videos": "hometube://www.youtube.com/@name",
    "https://www.youtube.com/results?search_query=a+b%26c": "hometube://www.youtube.com/results?search_query=a%20b%26c",
    [`https://consent.youtube.com/m?continue=${encodeURIComponent(WATCH + "&t=9")}&gl=DE`]: `${LINK}&t=9`,
    [`https://consent.youtube.com/m?continue=${encodeURIComponent("https://consent.youtube.com/m")}`]: null,
    "https://www.youtube.com/": null,
    "https://www.youtube.com/watch?v=no": null,
    [`https://evilyoutube.com/watch?v=${ID}`]: null,
    [`https://youtube.com.evil.example/watch?v=${ID}`]: null,
    "chrome://settings": null,
    "": null,
  };
  for (const [from, to] of Object.entries(cases)) assert.equal(link(from), to, from);
  assert.equal(link(WATCH + "&t=5", 61.9), LINK + "&t=61");
}

const PAGE = `<!doctype html><title>Invented YouTube</title>
<div class="html5-video-player"><video class="html5-main-video" muted></video></div>
<p><a id="video" href="/watch?v=aaaaaaaaaaa&pp=x"><span>Another video</span><button id="later">Later</button></a>
<p><a id="channel" href="/@name">A channel</a>
<script>
  document.addEventListener("click", (e) => { e.preventDefault(); (window.seen ??= []).push(e.target.id); });
  const n = 8000 * 90, b = new DataView(new ArrayBuffer(44 + n));
  [..."RIFF----WAVEfmt "].forEach((c, i) => b.setUint8(i, c.charCodeAt()));
  b.setUint32(4, 36 + n, true); b.setUint32(16, 16, true); b.setUint16(20, 1, true); b.setUint16(22, 1, true);
  b.setUint32(24, 8000, true); b.setUint32(28, 8000, true); b.setUint16(32, 1, true); b.setUint16(34, 8, true);
  [..."data"].forEach((c, i) => b.setUint8(36 + i, c.charCodeAt())); b.setUint32(40, n, true);
  new Uint8Array(b.buffer).fill(128, 44);
  const v = document.querySelector("video");
  v.src = URL.createObjectURL(new Blob([b], { type: "audio/wav" })); v.currentTime = 61; v.play();
</script>`;

/** The browser's own remote control, over two pipes. */
class Browser {
  constructor(program, dir, port) {
    const flags = [
      "--headless=new", "--no-first-run", "--no-default-browser-check", "--disable-sync", "--no-sandbox",
      "--remote-debugging-pipe", "--enable-unsafe-extension-debugging", "--ignore-certificate-errors",
      "--autoplay-policy=no-user-gesture-required", "--disable-component-update", "--disable-background-networking",
      `--host-resolver-rules=MAP * 127.0.0.1:${port}`, `--user-data-dir=${join(dir, "profile")}`, "about:blank",
    ];
    // An empty home, so that neither the person's settings nor their programs have a part in it.
    const env = { PATH: "/usr/bin:/bin", HOME: dir, XDG_CONFIG_HOME: dir, XDG_CACHE_HOME: dir };
    this.child = spawn(program, flags, { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"], env, detached: true });
    this.next = 0;
    this.waiting = new Map();
    this.events = [];
    let rest = "";
    this.child.stdio[4].on("data", (d) => {
      const parts = (rest + d).split("\0");
      rest = parts.pop();
      for (const m of parts.map((p) => JSON.parse(p))) {
        if (m.id) this.waiting.get(m.id)?.(m);
        else this.events.push(m);
      }
    });
  }

  send(method, params = {}, sessionId, seconds = 15) {
    const id = ++this.next;
    this.child.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + "\0");
    return new Promise((ok, no) => {
      const late = setTimeout(() => no(new Error(`${method}: no answer`)), seconds * 1000);
      this.waiting.set(id, (m) => {
        clearTimeout(late);
        if (m.error) no(new Error(`${method}: ${m.error.message}`));
        else ok(m.result);
      });
    });
  }

  /** All that it started is in a group of its own, so nothing else can be hit. */
  stopHelpers() {
    try {
      process.kill(-this.child.pid, "SIGKILL");
    } catch (e) {
      if (e.code !== "ESRCH") throw e; // None were left.
    }
  }

  async attach(targetId) {
    const { sessionId } = await this.send("Target.attachToTarget", { targetId, flatten: true });
    const say = (method, params) => this.send(method, params, sessionId);
    const run = async (expression) => {
      const how = { expression, awaitPromise: true, returnByValue: true, userGesture: true };
      const r = await say("Runtime.evaluate", how);
      if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? "it failed");
      return r.result.value;
    };
    return { sessionId, targetId, say, run };
  }

  async page(url) {
    const { targetId } = await this.send("Target.createTarget", { url: "about:blank" });
    const page = await this.attach(targetId);
    await page.say("Page.enable");
    const there = () => page.run("document.readyState === 'complete' && location.href !== 'about:blank'");
    // The empty page the tab begins with sometimes comes after this one and takes its place.
    for (let tries = 0; tries < 5 && !(await there().catch(() => false)); tries++) {
      await page.say("Page.navigate", { url });
      await until("the page is there", there, 20).catch(() => {});
    }
    assert.ok(await there(), `${url} doesn't open`);
    return page;
  }

  /** Presses the extension's button in the tab that shows this address. */
  async press(id, url) {
    const { targetInfos } = await this.send("Target.getTargets", { filter: [{ type: "tab" }] });
    const tab = targetInfos.find((t) => t.url === url);
    assert.ok(tab, `there is no tab with ${url}`);
    await this.send("Extensions.triggerAction", { id, targetId: tab.targetId });
  }

  /** The hometube:// links this page tried to open. */
  opened(page) {
    const urls = this.events
      .filter((e) => e.sessionId === page.sessionId && /^Page\.frame(RequestedNavigation|StartedNavigating)$/.test(e.method))
      .map((e) => e.params.url);
    return [...new Set(urls.filter((u) => u.startsWith("hometube:")))];
  }
}

const wait = (ms) => new Promise((ok) => setTimeout(ok, ms));

async function until(what, done, times = 100) {
  for (let i = 0; i < times; i++) {
    if (await Promise.resolve(done()).catch(() => false)) return;
    await wait(100);
  }
  throw new Error(`waited in vain until ${what}`);
}

/** Tries again for ten seconds: a program that is ending may put a file there meanwhile. */
async function remove(dir) {
  for (let left = 50; ; left--) {
    try {
      return rmSync(dir, { recursive: true, force: true });
    } catch (e) {
      if (!left) throw e;
      await new Promise((ok) => setTimeout(ok, 200));
    }
  }
}

async function inBrowser(program, trials) {
  const dir = mkdtempSync(join(tmpdir(), "hometube-extension-"));
  const [key, cert] = [join(dir, "key.pem"), join(dir, "cert.pem")];
  execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-subj", "/CN=www.youtube.com",
    "-keyout", key, "-out", cert], { stdio: "ignore" });
  const server = createServer({ key: readFileSync(key), cert: readFileSync(cert) }, (_, answer) => {
    answer.setHeader("content-type", "text/html").end(PAGE);
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const browser = new Browser(program, dir, server.address().port);
  try {
    // The first start on a new computer can take long, and says nothing about the extension.
    await browser.send("Browser.getVersion", {}, undefined, 90);
    const { id } = await browser.send("Extensions.loadUnpacked", { path: EXTENSION });
    await trials(browser, id);
  } finally {
    const gone = new Promise((ok) => browser.child.on("exit", ok));
    browser.child.kill();
    await gone;
    // Its helpers go a little later, and until then they still write to the profile.
    browser.stopHelpers();
    server.closeAllConnections();
    server.close();
    await remove(dir);
  }
}

/** Turns the switch in the extension's settings. */
async function flip(browser, id) {
  const page = await browser.page(`chrome-extension://${id}/options.html`);
  await until("the switch is on", () => page.run("document.querySelector('#redirect').checked"));
  await page.run("document.querySelector('#redirect').click()");
  // It is followed a moment later.
  await wait(1000);
}

async function theButton(browser, id) {
  await flip(browser, id);
  const page = await browser.page(WATCH + "&pp=track");
  await until("the video plays", () => page.run("document.querySelector('video').currentTime > 60"));
  assert.deepEqual(browser.opened(page), [], "nothing opens by itself");
  await browser.press(id, WATCH + "&pp=track");
  await until("the button opens HomeTube", () => browser.opened(page).length === 1);
  assert.match(browser.opened(page)[0], new RegExp(`^${LINK.replace(/[?.]/g, "\\$&")}&t=6\\d$`));
  assert.equal(await page.run("document.querySelector('video').paused"), true, "the video here stops");
  assert.equal(await page.run("location.href"), WATCH + "&pp=track", "the page stays");
  console.log("ok  the button");

  // The bookmark from the guide, for browsers without the extension.
  const guide = readFileSync(join(EXTENSION, "../docs/browser.md"), "utf8");
  const bookmark = /^javascript:(.*)$/m.exec(guide)[1];
  const other = await browser.page(WATCH);
  await until("the video plays", () => other.run("document.querySelector('video').currentTime > 60"));
  await other.run(bookmark);
  await until("the bookmark opens HomeTube", () => browser.opened(other).length === 1);
  assert.match(browser.opened(other)[0], /^hometube:\/\/www\.youtube\.com\/watch\?v=dQw4w9WgXcQ&t=6\d$/);
  console.log("ok  the bookmark");
}

async function everyVideo(browser) {
  // The switch is followed a moment after the extension is there.
  await wait(1000);
  const channel = await browser.page("https://www.youtube.com/@name");
  const click = async (what) => {
    const at = await channel.run(`(() => { const r = document.querySelector(${JSON.stringify(what)}).getBoundingClientRect();
      return { x: r.x + 5, y: r.y + 5 }; })()`);
    for (const type of ["mousePressed", "mouseReleased"]) {
      await channel.say("Input.dispatchMouseEvent", { type, ...at, button: "left", clickCount: 1 });
    }
    await wait(300);
  };
  await click("#channel");
  await click("#later");
  assert.deepEqual(browser.opened(channel), [], "only videos open");
  await click("#video span");
  assert.deepEqual(browser.opened(channel), ["hometube://www.youtube.com/watch?v=aaaaaaaaaaa"]);
  assert.deepEqual(await channel.run("window.seen"), ["channel", "later"], "YouTube doesn't hear of the video");
  console.log("ok  a video that is clicked");

  const page = await browser.page(WATCH + "&t=42");
  await until("the page opens HomeTube", () => browser.opened(page).length === 1);
  assert.deepEqual(browser.opened(page), [LINK + "&t=42"]);
  assert.equal(await page.run("document.querySelector('video')"), null, "the video doesn't play here too");
  await page.run("location.reload()").catch(() => {}); // The page goes away before it can answer.
  await wait(1500);
  assert.equal(await page.run("document.querySelector('video')"), null, "nor when it is loaded again");
  assert.equal(browser.opened(page).length, 1);
  console.log("ok  a page with a video");
}

links();
console.log("ok  links");
const program = process.argv[2];
if (program) {
  await inBrowser(program, theButton);
  await inBrowser(program, everyVideo);
} else {
  console.log("--  no browser named, so only the links were tried");
}
