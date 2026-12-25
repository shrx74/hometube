// Only with the switch on: videos on YouTube open in HomeTube and never play here.
"use strict";

function videoLink(address) {
  const found = forHomeTube(address);
  return found?.video ? found.link : null;
}

// YouTube changes its pages without loading them, so its links are caught when they are pressed.
addEventListener(
  "click",
  (e) => {
    // With a key held it is meant for a new tab, which comes back here as a page of its own.
    if (e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey || !e.isTrusted) return;
    for (const part of e.composedPath()) {
      if (!(part instanceof Element)) continue;
      // Buttons on a picture, such as "Watch later", belong to YouTube.
      if (part.matches("button, [role=button]")) return;
      if (!part.matches("a[href]")) continue;
      const link = videoLink(part.href);
      if (link) {
        e.preventDefault();
        e.stopImmediatePropagation();
        location.href = link;
      }
      return;
    }
  },
  true,
);

// Whatever else leads to a video inside YouTube: loaded afresh, the page is caught below.
document.addEventListener("yt-navigate-finish", () => {
  if (videoLink(location.href)) location.replace(location.href);
});

/** Opens the video, and tidies this tab away when the person comes back to it. */
function open(link) {
  let away = false;
  addEventListener("blur", () => (away = true));
  addEventListener("focus", () => {
    if (away) setTimeout(leave, 300);
    away = false;
  });
  location.href = link;
}

function leave() {
  if (history.length > 1) history.back();
  else chrome.runtime.sendMessage("close");
}

/** What stands in the tab instead of the video. */
function instead(link) {
  const make = (tag, text, style) => Object.assign(document.createElement(tag), { textContent: text, style });
  const page = make("html", "", "background:#0f0f0f;color:#f1f1f1;font:16px system-ui,sans-serif");
  page.lang = "en";
  const body = make("body", "", "display:grid;place-content:center;height:100vh;margin:0");
  const look = "font:inherit;padding:10px 20px;border:0;border-radius:20px;cursor:pointer;background:#f1f1f1;color:#0f0f0f";
  const again = make("button", "Open in HomeTube", look);
  again.onclick = () => open(link);
  body.append(again);
  page.append(make("head", "", ""), body);
  document.replaceChild(page, document.documentElement);
  document.title = "HomeTube";
}

const link = videoLink(location.href);
if (link) {
  stop();
  instead(link);
  // Going back or loading the page again is no wish to open the video once more.
  const [how] = performance.getEntriesByType("navigation");
  if (how?.type === "navigate") open(link);
}
