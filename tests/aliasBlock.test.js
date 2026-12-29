const { renderAliasLines } = require("../src/main/aliasBlock");
const al = (name, command, enabled = true, description = "") => ({ name, command, enabled, description });

describe("renderAliasLines", () => {
  it("writes enabled aliases per shell", () => {
    const l = [al("ll", "ls -l", true, "list")];
    expect(renderAliasLines(l, "darwin", "zsh")).toBe("# list\nalias ll='ls -l'\n");
    expect(renderAliasLines(l, "win32", "powershell")).toContain("function ll { ls -l }");
    expect(renderAliasLines(l, "win32", "cmd")).toContain("doskey ll=ls -l");
  });

  it("escapes single quotes and strips newlines", () => {
    const out = renderAliasLines([al("q", "echo 'a'\nrm x", true, "d\ne")], "linux", "bash");
    expect(out).toBe("# d e\nalias q='echo '\\''a'\\'' rm x'\n");
  });

  it("unaliases disabled aliases, per shell", () => {
    const l = [al("off", "x", false)];
    expect(renderAliasLines(l, "darwin", "zsh")).toContain("unalias off 2>/dev/null\n");
    expect(renderAliasLines(l, "linux", "bash")).toContain("unalias off 2>/dev/null\n");
    expect(renderAliasLines(l, "linux", "fish")).toContain("functions -e off 2>/dev/null\n");
    expect(renderAliasLines(l, "win32", "powershell")).toContain("Remove-Item Function:\\off");
    expect(renderAliasLines(l, "win32", "cmd")).toContain("doskey off=\n");
    expect(renderAliasLines(l, "darwin", "zsh")).not.toContain("\nalias off=");
  });

  it("does not unalias a name that is still enabled, and lists each name once", () => {
    const l = [al("k", "kubectl", true), al("k", "old", false), al("d", "x", false), al("d", "y", false)];
    const out = renderAliasLines(l, "darwin", "zsh");
    expect(out).not.toContain("unalias k");
    expect(out.match(/unalias d /g)).toHaveLength(1);
  });

  it("never writes unsafe names", () => {
    const out = renderAliasLines([al("a;rm -rf ~", "x", false), al("b b", "x", true)], "darwin", "zsh");
    expect(out).toBe("");
  });
});
