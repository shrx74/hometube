"use strict";

const rights = { origins: ["*://*.youtube.com/*", "*://youtu.be/*"] };
const box = document.getElementById("redirect");

async function show() {
  const { redirect = true } = await chrome.storage.local.get("redirect");
  const allowed = await chrome.permissions.contains(rights);
  box.checked = redirect && allowed;
  document.getElementById("ask").hidden = allowed;
}

box.addEventListener("change", async () => {
  const redirect = box.checked;
  // The browser only asks right after the click, so nothing may come before this.
  if (redirect) await chrome.permissions.request(rights);
  await chrome.storage.local.set({ redirect });
  await show();
});
chrome.permissions.onAdded.addListener(show);
chrome.permissions.onRemoved.addListener(show);
show();
