// Turns an address on YouTube into one that HomeTube opens. Only what says which page it is goes
// along; whatever else YouTube puts into its links stays behind.
"use strict";

const YOUTUBE = ["www.youtube.com", "youtube.com", "m.youtube.com", "music.youtube.com"];
const VIDEO = /^[\w-]{11}$/;
const NAME = /^[\w-]{2,64}$/;

/** The moment in "90", "90s" or "1h2m3s". */
function seconds(text) {
  const m = /^(?:(\d+)h)?(?:(\d+)m)?(?:(\d+)s?)?$/.exec(text || "");
  return m ? 3600 * (m[1] || 0) + 60 * (m[2] || 0) + 1 * (m[3] || 0) : 0;
}

/** `{ link, video }`, or null for a page that HomeTube has nothing for. */
function forHomeTube(address, at) {
  let url;
  try {
    url = new URL(address);
  } catch {
    return null;
  }
  if (url.protocol !== "https:" && url.protocol !== "http:") return null;
  // Some people are asked about cookies first. The page they wanted is in that address.
  if (url.hostname === "consent.youtube.com") {
    const wanted = url.searchParams.get("continue") || "";
    return wanted.includes("consent.youtube.com") ? null : forHomeTube(wanted, at);
  }
  const parts = url.pathname.split("/").filter(Boolean);
  const [first = "", second = ""] = parts;
  const short = url.hostname === "youtu.be";
  if (!short && !YOUTUBE.includes(url.hostname)) return null;
  const page = (path) => ({ link: "hometube://www.youtube.com/" + path, video: false });

  let id = null;
  if (short) id = first;
  else if (first === "watch") id = url.searchParams.get("v");
  else if (["shorts", "live", "embed", "v"].includes(first)) id = second;
  if (id !== null) {
    if (!VIDEO.test(id)) return null;
    const from = Math.floor(at || seconds(url.searchParams.get("t") || url.searchParams.get("start")));
    return { link: page("watch?v=" + id + (from > 0 ? "&t=" + from : "")).link, video: true };
  }

  const list = url.searchParams.get("list");
  const words = url.searchParams.get("search_query");
  if (first === "playlist" && NAME.test(list || "")) return page("playlist?list=" + list);
  if (first === "results" && words) return page("results?search_query=" + encodeURIComponent(words));
  if (first === "channel" && NAME.test(second)) return page("channel/" + second);
  if (["c", "user"].includes(first) && second) return page(first + "/" + second);
  if (first.startsWith("@") && first.length > 1) return page(first);
  return null;
}

if (typeof module !== "undefined") module.exports = { forHomeTube };
