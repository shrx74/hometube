// The button, the right-click menu, and the switch for opening videos by themselves.
"use strict";

if (typeof importScripts === "function") importScripts("links.js");

const SITES = ["*://*.youtube.com/*", "*://youtu.be/*"];
const CATCH = "catch";

/** Runs in the page: pauses its video and says where it was. */
function pause() {
  const video = document.querySelector("video.html5-main-video") || document.querySelector("video");
  if (!video) return 0;
  video.pause();
  const player = video.closest(".html5-video-player");
  // The time of an advertisement or a live stream is no place in the video.
  const other = player && (player.classList.contains("ad-showing") || player.querySelector(".ytp-live"));
  return other || !Number.isFinite(video.duration) ? 0 : video.currentTime;
}

/** Runs in the page. The browser asks whether HomeTube may open, and the page stays. */
function follow(link) {
  location.href = link;
}

async function run(tab, func, ...args) {
  const [done] = await chrome.scripting.executeScript({ target: { tabId: tab.id }, func, args });
  return done?.result;
}

/** Says on the button that HomeTube has nothing for this page. */
async function nothing(tab) {
  const tabId = tab.id;
  await chrome.action.setBadgeText({ tabId, text: "\u2013" });
  await chrome.action.setTitle({ tabId, title: "HomeTube can't open this page. Try a video, channel or playlist." });
  setTimeout(() => {
    // The tab may be closed by then.
    chrome.action.setBadgeText({ tabId, text: "" }).catch(() => {});
    chrome.action.setTitle({ tabId, title: "Open in HomeTube" }).catch(() => {});
  }, 3000);
}

async function openPage(tab) {
  const found = forHomeTube(tab.url || "");
  if (!found) return nothing(tab);
  const at = found.video ? await run(tab, pause) : 0;
  await run(tab, follow, forHomeTube(tab.url, at).link);
}

async function openLink(tab, address) {
  const found = forHomeTube(address);
  if (!found) return nothing(tab);
  await run(tab, follow, found.link);
}

chrome.action.onClicked.addListener(openPage);

chrome.contextMenus.onClicked.addListener((what, tab) =>
  what.linkUrl ? openLink(tab, what.linkUrl) : openPage(tab),
);

/** Videos open by themselves while the switch is on, which it is from the start, and the browser allows it. */
async function followSwitch() {
  const { redirect = true } = await chrome.storage.local.get("redirect");
  const on = redirect && (await chrome.permissions.contains({ origins: SITES }));
  const [there] = await chrome.scripting.getRegisteredContentScripts({ ids: [CATCH] });
  if (on && !there) {
    const js = ["links.js", "catch.js"];
    await chrome.scripting.registerContentScripts([{ id: CATCH, matches: SITES, js, runAt: "document_start" }]);
  } else if (!on && there) {
    await chrome.scripting.unregisterContentScripts({ ids: [CATCH] });
  }
}

// One after the other: two at once would both find nothing there, and the second would fail.
let last = Promise.resolve();
const keepUp = () => (last = last.then(followSwitch, followSwitch));

chrome.storage.onChanged.addListener(keepUp);
chrome.permissions.onAdded.addListener(keepUp);
chrome.permissions.onRemoved.addListener(keepUp);
chrome.runtime.onStartup.addListener(keepUp);
chrome.runtime.onInstalled.addListener(async () => {
  await chrome.contextMenus.removeAll();
  const add = (id, title, more) => chrome.contextMenus.create({ id, title, ...more });
  add("link", "Open in HomeTube", { contexts: ["link"], targetUrlPatterns: SITES });
  add("page", "Open this page in HomeTube", { contexts: ["page", "video"], documentUrlPatterns: SITES });
  await keepUp();
  // Firefox doesn't ask again when an older version is replaced, so the person has to allow it there.
  if (!(await chrome.permissions.contains({ origins: SITES }))) await chrome.runtime.openOptionsPage();
});

/** A tab that was only opened for a video isn't needed any more. */
chrome.runtime.onMessage.addListener((what, { tab }) => {
  if (what === "close" && tab) closeTab(tab);
});

async function closeTab(tab) {
  // Without its last tab the whole window would go.
  const all = await chrome.tabs.query({ windowId: tab.windowId });
  if (all.length > 1) await chrome.tabs.remove(tab.id);
}
