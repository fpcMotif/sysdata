// Child processes with a deadline. A cleanup tool must never be hostage to
// a child that waits on a lock or a prompt nobody will answer: stdin is
// /dev/null, and past the deadline the child is killed and whatever it
// printed so far is returned.
import { sdRun } from "./ffi.ts";
import { env, home, mode, readFile } from "./sys.ts";

export const probeTimeoutMs = 20_000;
export const cleanTimeoutMs = 600_000;

export interface Output {
  /** Exit status, or the signal number negated when a signal ended it. */
  status: number;
  text: string;
  timedOut: boolean;
}

export function ok(out: Output): boolean {
  return out.status === 0 && !out.timedOut;
}

let cachedEnv: string | null = null;

/** The login-shell PATH this app resolves, Homebrew's auto-update off. */
function childEnv(): string {
  if (cachedEnv !== null) return cachedEnv;
  const vars: string[] = [];
  const h = env("HOME");
  if (h !== null) vars.push(`HOME=${h}`);
  vars.push(`PATH=${searchPath(home()).join(":")}`);
  vars.push("HOMEBREW_NO_AUTO_UPDATE=1");
  vars.push("LC_CTYPE=UTF-8");
  for (const name of ["TZ", "ANDROID_HOME", "USER", "TMPDIR"]) {
    const v = env(name);
    if (v !== null) vars.push(`${name}=${v}`);
  }
  cachedEnv = vars.join("\0");
  return cachedEnv;
}

/** Runs `program` (an absolute path) with `args`. */
export function run(program: string, args: string[], mergeStderr: boolean, timeoutMs: number): Output {
  const out: Output = { status: 127, text: "", timedOut: false };
  sdRun([program, ...args].join("\0"), childEnv(), mergeStderr, timeoutMs, (status: number, timedOut: boolean, t: string) => {
    out.status = status;
    out.timedOut = timedOut;
    out.text = t;
  });
  return out;
}

/** A probe command's stdout, only when it succeeded. */
export function probe(program: string, args: string[]): string | null {
  const out = run(program, args, false, probeTimeoutMs);
  return ok(out) ? out.text : null;
}

/** Runs `script` as root through the standard administrator prompt. */
export function runPrivileged(script: string): Output {
  let escaped = "";
  for (const c of script) escaped += c === "\\" || c === '"' ? "\\" + c : c;
  const source = `do shell script "${escaped}" with administrator privileges`;
  return run("/usr/bin/osascript", ["-e", source], true, cleanTimeoutMs);
}

/** Dismissing the prompt makes osascript fail with `(-128)`. */
export function wasCancelled(text: string): boolean {
  return text.includes("(-128)");
}

/** The failure in a sentence, without osascript's "12:345: execution error: ". */
export function describeFailure(command: string, out: Output): string {
  const trimmed = out.text.trim();
  let body = trimmed;
  const marker = ": execution error: ";
  const at = trimmed.indexOf(marker);
  if (at >= 0 && /^[0-9:]*$/.test(trimmed.slice(0, at))) body = trimmed.slice(at + marker.length);
  if (out.timedOut) {
    return `${command} was still running after ${cleanTimeoutMs / 60_000} minutes, so it was stopped. Another program may hold its lock.`;
  }
  if (body.length === 0) return `${command} failed (exit ${out.status})`;
  return body;
}

/** `'…'` quoting for a POSIX shell. */
export function quote(path: string): string {
  return "'" + path.split("'").join("'\\''") + "'";
}

/**
 * Finds a tool the way a login shell would. A GUI app inherits almost no
 * PATH, and "not looked for" must not read as "not installed".
 */
export function which(name: string, path: string[]): string | null {
  for (const dir of path) {
    const candidate = `${dir}/${name}`;
    const m = mode(candidate);
    if (m === null) continue;
    if ((m & 0o170000) !== 0o100000) continue;
    if ((m & 0o111) !== 0) return candidate;
  }
  return null;
}

/** The directories a login shell would search, home entries first. */
export function searchPath(homeDir: string): string[] {
  const out = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"];
  for (const sub of [
    ".cargo/bin", ".local/bin", "Library/pnpm", ".volta/bin", ".asdf/shims", ".local/share/mise/shims",
    "Library/Application Support/fnm/aliases/default/bin", ".bun/bin", ".deno/bin",
  ]) {
    out.push(`${homeDir}/${sub}`);
  }
  // nvm's chosen version, from the alias file itself.
  const alias = readFile(`${homeDir}/.nvm/alias/default`, 64);
  if (alias !== null) {
    const version = alias.trim();
    if (version.length > 0) out.push(`${homeDir}/.nvm/versions/node/${version.startsWith("v") ? "" : "v"}${version}/bin`);
  }
  const inherited = env("PATH");
  if (inherited !== null) for (const dir of inherited.split(":")) if (dir.length > 0) out.push(dir);
  const seen = new Set<string>();
  const keep: string[] = [];
  for (const dir of out) {
    if (seen.has(dir)) continue;
    seen.add(dir);
    keep.push(dir);
  }
  return keep;
}
