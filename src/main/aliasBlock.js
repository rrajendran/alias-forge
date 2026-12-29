/**
 * Builds the alias lines written inside AliasForge's managed block.
 * Disabled aliases get a removal line, so "disabled" really turns the alias
 * off in new shells even when it is also defined outside the block (the
 * user's own line above it, or a shell default).
 */
const VALID_NAME = /^[A-Za-z_][A-Za-z0-9_.-]*$/;

const oneLine = (s) => String(s).replace(/[\r\n]+/g, " ");

function renderAliasLines(aliases, platform, shellName) {
  const isPs = platform === "win32" && shellName === "powershell";
  const isCmd = platform === "win32" && !isPs;
  const comment = isCmd ? "REM" : "#";
  let out = "";

  for (const a of aliases.filter((x) => x.enabled)) {
    if (!VALID_NAME.test(a.name) || !String(a.command || "").trim()) continue;
    if (a.description) out += `${comment} ${oneLine(a.description)}\n`;
    const cmd = oneLine(a.command);
    if (isPs) out += `function ${a.name} { ${cmd} }\n`;
    else if (isCmd) out += `doskey ${a.name}=${cmd}\n`;
    else out += `alias ${a.name}='${cmd.replace(/'/g, "'\\''")}'\n`;
  }

  const done = new Set();
  for (const a of aliases.filter((x) => !x.enabled)) {
    const stillEnabled = aliases.some((o) => o.enabled && o.name === a.name);
    if (!VALID_NAME.test(a.name) || stillEnabled || done.has(a.name)) continue;
    if (done.size === 0) out += `\n${comment} Disabled aliases\n`;
    done.add(a.name);
    if (isPs) out += `Remove-Item Function:\\${a.name} -ErrorAction SilentlyContinue\n`;
    else if (isCmd) out += `doskey ${a.name}=\n`;
    else if (shellName === "fish") out += `functions -e ${a.name} 2>/dev/null\n`;
    else out += `unalias ${a.name} 2>/dev/null\n`;
  }
  return out;
}

module.exports = { renderAliasLines };
