import { describe, expect, it } from "vitest";
import api from "@/lib/api.ts?raw";
import lib from "../../../src-tauri/src/lib.rs?raw";

// The window and the backend are only joined by names in text. These read both
// sides and check that they agree, which nothing else does short of running the app.
const rust = Object.values(import.meta.glob<string>("../../../src-tauri/src/commands/*.rs", { query: "?raw", import: "default", eager: true })).join("\n");

const camel = (name: string) => name.replace(/_(\w)/g, (_, c: string) => c.toUpperCase());

/** Split at commas that are not inside brackets. */
function parts(text: string): string[] {
  const out = [""];
  let depth = 0;
  for (const c of text) {
    if ("<([{".includes(c)) depth++;
    if (">)]}".includes(c)) depth--;
    if (c === "," && depth === 0) out.push("");
    else out[out.length - 1] += c;
  }
  return out.map((p) => p.trim()).filter(Boolean);
}

/** Each command's arguments as the window must name them, and whether it may leave one out. */
const commands = new Map(
  [...rust.matchAll(/#\[tauri::command\]\s*(?:#\[[^\]]*\]\s*)*pub (?:async )?fn (\w+)\s*\(([\s\S]*?)\)\s*(?:->|\{)/g)].map(([, name, params]) => [
    name,
    parts(params.replace(/\/\/.*$/gm, ""))
      .map((p) => [p.slice(0, p.indexOf(":")).trim().replace(/^mut /, ""), p.slice(p.indexOf(":") + 1).trim()])
      .filter(([, type]) => !/^(State<|(tauri::)?(AppHandle|Window|WebviewWindow)\b)/.test(type))
      .map(([arg, type]) => ({ name: camel(arg), optional: type.startsWith("Option<") })),
  ]),
);

const calls = [...api.matchAll(/\binvoke(?:<(?:[^()]|\([^()]*\))*?>)?\(\s*"(\w+)"(?:\s*,\s*\{([^{}]*)\})?/g)].map(([, name, args]) => ({
  name,
  args: parts(args ?? "").map((a) => a.split(":")[0].trim()),
}));

const registered = [...lib.split("generate_handler![")[1].split("]")[0].matchAll(/::(\w+),/g)].map((m) => m[1]);

describe("the commands the window calls", () => {
  it("were all found by this test", () => {
    expect(calls.length).toBe(api.match(/\binvoke\s*[<(]/g)!.length);
    expect([...commands.keys()].sort()).toEqual([...registered].sort());
  });

  it("all exist, and take what they are sent", () => {
    for (const { name, args } of calls) {
      const takes = commands.get(name);
      expect(takes, `${name} is not a registered command`).toBeDefined();
      const known = takes!.map((t) => t.name);
      expect(args.filter((a) => !known.includes(a)), `${name} is sent arguments it does not take`).toEqual([]);
      const needed = takes!.filter((t) => !t.optional).map((t) => t.name);
      expect(needed.filter((n) => !args.includes(n)), `${name} is not sent arguments it needs`).toEqual([]);
    }
  });
});
