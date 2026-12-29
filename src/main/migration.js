/**
 * Migration gate (bridge release).
 *
 * AliasForge is moving from Electron to a new native (Rust) app. Once a
 * release whose version is >= MIN_NEW_MAJOR is published on GitHub, this
 * Electron build refuses to start and sends the user to the new download.
 *
 * Rules:
 *  - Network trouble NEVER locks the app (fail open).
 *  - Once the new app has been seen, the lock is remembered offline too.
 *  - Nothing on disk is deleted or changed (aliases stay where they are).
 */
const fs = require("fs");
const path = require("path");

const REPO = "rrajendran/alias-forge";
const RELEASE_URL = `https://api.github.com/repos/${REPO}/releases/latest`;
const FALLBACK_PAGE = `https://github.com/${REPO}/releases/latest`;
const MIN_NEW_MAJOR = 2;
const TIMEOUT_MS = 8000;

function parseMajor(tag) {
  const m = /^v?(\d+)\./.exec(String(tag || "").trim());
  return m ? parseInt(m[1], 10) : null;
}

function isNewAppRelease(release) {
  if (!release || release.draft || release.prerelease) return false;
  const major = parseMajor(release.tag_name);
  return major !== null && major >= MIN_NEW_MAJOR;
}

/** Pick the download that matches this OS/CPU, else the release page. */
function pickDownloadUrl(release, platform, arch) {
  const assets = (release && release.assets) || [];
  const names = (a) => String(a.name || "").toLowerCase();
  const wantsArm = arch === "arm64";
  let candidates = [];
  if (platform === "darwin") {
    candidates = assets.filter((a) => names(a).endsWith(".dmg"));
    const archTag = wantsArm ? /(aarch64|arm64)/ : /(x64|x86_64|amd64)/;
    const exact = candidates.filter((a) => archTag.test(names(a)));
    if (exact.length) candidates = exact;
  } else if (platform === "win32") {
    candidates = assets.filter((a) => /(setup\.exe|\.msi)$/.test(names(a)));
  } else {
    candidates = assets.filter((a) => /\.(appimage|deb)$/.test(names(a)));
  }
  const hit = candidates[0];
  return (hit && hit.browser_download_url) || (release && release.html_url) || FALLBACK_PAGE;
}

function readCache(file) {
  try {
    const v = JSON.parse(fs.readFileSync(file, "utf8"));
    return v && v.locked ? v : null;
  } catch {
    return null;
  }
}

function writeCache(file, data) {
  try {
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, JSON.stringify(data, null, 2));
  } catch {
    /* cache is best effort */
  }
}

async function fetchLatestRelease(fetchImpl) {
  const ctrl = new AbortController();
  const timer = setTimeout(() => ctrl.abort(), TIMEOUT_MS);
  try {
    const res = await fetchImpl(RELEASE_URL, {
      headers: { "User-Agent": "AliasForge-app", Accept: "application/vnd.github+json" },
      signal: ctrl.signal,
    });
    if (!res.ok) throw new Error(`GitHub responded ${res.status}`);
    return await res.json();
  } finally {
    clearTimeout(timer);
  }
}

/**
 * @returns {{locked:boolean, url?:string, version?:string, source:string}}
 */
async function checkMigration({ fetchImpl, cacheFile, platform, arch }) {
  try {
    const release = await fetchLatestRelease(fetchImpl);
    if (isNewAppRelease(release)) {
      const state = {
        locked: true,
        version: String(release.tag_name).replace(/^v/, ""),
        url: pickDownloadUrl(release, platform, arch),
      };
      writeCache(cacheFile, state);
      return { ...state, source: "network" };
    }
    return { locked: false, source: "network" };
  } catch (err) {
    const cached = readCache(cacheFile);
    if (cached) return { ...cached, source: "cache" };
    return { locked: false, source: "error", error: err && err.message };
  }
}

module.exports = {
  checkMigration,
  isNewAppRelease,
  pickDownloadUrl,
  parseMajor,
  MIN_NEW_MAJOR,
  FALLBACK_PAGE,
};
