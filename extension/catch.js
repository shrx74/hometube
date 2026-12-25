// Only with the switch on: videos on YouTube open in HomeTube instead of here.
"use strict";

const HERE = "hometube-watch-here";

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

/** What stands in the tab instead of the video. */
function instead(link) {
  const make = (tag, text, style) => Object.assign(document.createElement(tag), { textContent: text, style });
  const page = make("html", "", "background:#0f0f0f;color:#f1f1f1;font:16px system-ui,sans-serif");
  page.lang = "en";
  const body = make("body", "", "display:grid;place-content:center;gap:16px;height:100vh;margin:0;text-align:center");
  const button = "font:inherit;padding:10px 20px;border:0;border-radius:20px;cursor:pointer;";
  const open = make("button", "Open in HomeTube", button + "background:#f1f1f1;color:#0f0f0f");
  open.onclick = () => (location.href = link);
  const here = make("button", "Watch here instead", button + "background:#272727;color:#f1f1f1");
  here.onclick = () => {
    sessionStorage.setItem(HERE, link);
    location.reload();
  };
  body.append(make("h1", "This video opens in HomeTube", "font-size:24px;margin:0"), open, here);
  page.append(make("head", "", ""), body);
  document.replaceChild(page, document.documentElement);
  document.title = "Opened in HomeTube";
}

const link = videoLink(location.href);
const [how] = performance.getEntriesByType("navigation");
// Going back or loading the page again is no wish to open the video once more.
if (link && how?.type === "navigate" && sessionStorage.getItem(HERE) !== link) {
  stop();
  instead(link);
  location.href = link;
}
