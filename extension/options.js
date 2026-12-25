"use strict";

const rights = { origins: ["*://*.youtube.com/*", "*://youtu.be/*"] };
const box = document.getElementById("always");

const show = async () => (box.checked = await chrome.permissions.contains(rights));

box.addEventListener("change", async () => {
  // The browser only asks right after the click, so nothing may come before this.
  await (box.checked ? chrome.permissions.request(rights) : chrome.permissions.remove(rights));
  await show();
});
show();
