const fs = require("fs");
const os = require("os");
const path = require("path");
const m = require("../src/main/migration");

const rel = (tag, extra = {}) => ({
  tag_name: tag,
  html_url: "https://example.test/release",
  assets: [
    { name: "AliasForge_2.0.0_aarch64.dmg", browser_download_url: "https://dl/arm.dmg" },
    { name: "AliasForge_2.0.0_x64.dmg", browser_download_url: "https://dl/x64.dmg" },
    { name: "AliasForge_2.0.0_x64-setup.exe", browser_download_url: "https://dl/win.exe" },
    { name: "AliasForge_2.0.0_amd64.AppImage", browser_download_url: "https://dl/linux.AppImage" },
  ],
  ...extra,
});
const ok = (body) => async () => ({ ok: true, json: async () => body });
const tmpCache = () => path.join(fs.mkdtempSync(path.join(os.tmpdir(), "af-")), "migration-lock.json");

describe("isNewAppRelease", () => {
  test("major >= 2 only", () => {
    expect(m.isNewAppRelease(rel("v2.0.0"))).toBe(true);
    expect(m.isNewAppRelease(rel("3.1.0"))).toBe(true);
    expect(m.isNewAppRelease(rel("v1.0.2"))).toBe(false);
    expect(m.isNewAppRelease(rel("junk"))).toBe(false);
    expect(m.isNewAppRelease(null)).toBe(false);
  });
  test("drafts and prereleases never lock", () => {
    expect(m.isNewAppRelease(rel("v2.0.0", { draft: true }))).toBe(false);
    expect(m.isNewAppRelease(rel("v2.0.0", { prerelease: true }))).toBe(false);
  });
});

describe("pickDownloadUrl", () => {
  test("matches platform and arch", () => {
    expect(m.pickDownloadUrl(rel("v2.0.0"), "darwin", "arm64")).toBe("https://dl/arm.dmg");
    expect(m.pickDownloadUrl(rel("v2.0.0"), "darwin", "x64")).toBe("https://dl/x64.dmg");
    expect(m.pickDownloadUrl(rel("v2.0.0"), "win32", "x64")).toBe("https://dl/win.exe");
    expect(m.pickDownloadUrl(rel("v2.0.0"), "linux", "x64")).toBe("https://dl/linux.AppImage");
  });
  test("falls back to the release page", () => {
    expect(m.pickDownloadUrl(rel("v2.0.0", { assets: [] }), "darwin", "arm64")).toBe("https://example.test/release");
    expect(m.pickDownloadUrl(null, "linux", "x64")).toBe(m.FALLBACK_PAGE);
  });
});

describe("checkMigration", () => {
  const base = (over) => ({ cacheFile: tmpCache(), platform: "darwin", arch: "arm64", ...over });

  test("not locked while latest is still 1.x", async () => {
    const r = await m.checkMigration(base({ fetchImpl: ok(rel("v1.0.2")) }));
    expect(r.locked).toBe(false);
  });

  test("locked once the new app is published, with matching download", async () => {
    const r = await m.checkMigration(base({ fetchImpl: ok(rel("v2.0.0")) }));
    expect(r).toMatchObject({ locked: true, version: "2.0.0", url: "https://dl/arm.dmg", source: "network" });
  });

  test("network error fails open when nothing cached", async () => {
    const r = await m.checkMigration(base({ fetchImpl: async () => { throw new Error("offline"); } }));
    expect(r.locked).toBe(false);
    expect(r.source).toBe("error");
  });

  test("HTTP error (rate limit) fails open", async () => {
    const r = await m.checkMigration(base({ fetchImpl: async () => ({ ok: false, status: 403 }) }));
    expect(r.locked).toBe(false);
  });

  test("lock is remembered offline after it has been seen", async () => {
    const cacheFile = tmpCache();
    await m.checkMigration({ fetchImpl: ok(rel("v2.0.0")), cacheFile, platform: "win32", arch: "x64" });
    const r = await m.checkMigration({ fetchImpl: async () => { throw new Error("offline"); }, cacheFile, platform: "win32", arch: "x64" });
    expect(r).toMatchObject({ locked: true, source: "cache", url: "https://dl/win.exe" });
  });

  test("corrupt cache file is ignored", async () => {
    const cacheFile = tmpCache();
    fs.writeFileSync(cacheFile, "{nope");
    const r = await m.checkMigration({ fetchImpl: async () => { throw new Error("x"); }, cacheFile, platform: "linux", arch: "x64" });
    expect(r.locked).toBe(false);
  });
});
