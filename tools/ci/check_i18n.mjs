// Checks that every English string passed to t("…") or tn("…") in app/src has a Chinese entry
// in the ZH table of app/src/i18n.ts, and lists ZH entries that no literal uses (as a hint only:
// labels from lists such as STEMS are translated through t(variable) and can't be seen here).
//
//   node tools/ci/check_i18n.mjs          exits 1 if a literal has no translation
//
// No dependencies: string literals are read with a small scanner, not a TypeScript parser.
import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

const SRC = new URL("../../app/src/", import.meta.url).pathname;

// A JS string literal starting at s[i] ('"', "'" or "`" without ${}); returns [value, end] or null.
function literal(s, i) {
  const q = s[i];
  if (q !== '"' && q !== "'" && q !== "`") return null;
  let out = "";
  for (let j = i + 1; j < s.length; j++) {
    const c = s[j];
    if (c === q) return [out, j + 1];
    if (q === "`" && c === "$" && s[j + 1] === "{") return null;
    if (c === "\\") {
      const n = s[++j];
      out += { n: "\n", t: "\t", r: "\r" }[n] ?? (n === "u" ? String.fromCharCode(parseInt(s.slice(j + 1, (j += 4) + 1), 16)) : n);
    } else out += c;
  }
  return null;
}

// Literal, possibly a "a" + "b" concatenation across lines.
function joined(s, i) {
  let r = literal(s, i);
  if (!r) return null;
  let [v, end] = r;
  for (;;) {
    const m = /^\s*\+\s*/.exec(s.slice(end));
    if (!m) return [v, end];
    const next = literal(s, end + m[0].length);
    if (!next) return [v, end];
    v += next[0];
    end = next[1];
  }
}

// The ZH table: keys are bare identifiers or string literals, values string literals.
const i18n = readFileSync(join(SRC, "i18n.ts"), "utf8");
const start = i18n.indexOf("const ZH: Record<string, string> = {");
if (start < 0) throw new Error("ZH table not found in i18n.ts");
const zh = new Map();
{
  let i = i18n.indexOf("{", start) + 1;
  const ws = /\s|,/;
  while (i < i18n.length) {
    const c = i18n[i];
    if (ws.test(c)) i++;
    else if (i18n.startsWith("//", i)) i = i18n.indexOf("\n", i);
    else if (c === "}") break;
    else {
      let key, r;
      if ((r = literal(i18n, i))) [key, i] = r;
      else {
        const m = /^[\w$]+/.exec(i18n.slice(i));
        if (!m) throw new Error(`can't read ZH key at offset ${i}: ${i18n.slice(i, i + 40)}`);
        key = m[0];
        i += key.length;
      }
      const colon = /^\s*:\s*/.exec(i18n.slice(i));
      if (!colon) throw new Error(`no ":" after ZH key ${JSON.stringify(key)}`);
      i += colon[0].length;
      const v = joined(i18n, i);
      if (!v) throw new Error(`ZH value for ${JSON.stringify(key)} is not a plain string`);
      if (zh.has(key)) console.log(`duplicate ZH key: ${JSON.stringify(key)}`);
      zh.set(key, v[0]);
      i = v[1];
    }
  }
}

// Placeholders must match: "{n} stems" -> "{n} 个分轨".
const holes = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join(",");

const missing = [];
const used = new Set();
for (const f of readdirSync(SRC).filter((f) => /\.tsx?$/.test(f))) {
  const s = readFileSync(join(SRC, f), "utf8");
  for (const m of s.matchAll(/\btn?\(\s*/g)) {
    // a call, not the end of another identifier (format(, at(): \b plus no preceding . or word char
    if (m.index > 0 && /[\w.$]/.test(s[m.index - 1])) continue;
    // examples in comments
    const before = s.slice(s.lastIndexOf("\n", m.index) + 1, m.index);
    if (/\/\/|\/\*|^\s*\*/.test(before)) continue;
    const r = joined(s, m.index + m[0].length);
    if (!r) continue; // t(variable): checked where the list is defined, not here
    const en = r[0];
    used.add(en);
    const line = s.slice(0, m.index).split("\n").length;
    if (!zh.has(en)) missing.push(`${f}:${line}  ${JSON.stringify(en)}`);
    else if (holes(en) !== holes(zh.get(en)))
      missing.push(`${f}:${line}  placeholders differ: ${JSON.stringify(en)} -> ${JSON.stringify(zh.get(en))}`);
  }
}

const unused = [...zh.keys()].filter((k) => !used.has(k));
console.log(`${zh.size} translations, ${used.size} literal keys in t()/tn(), ${unused.length} keys reached only through variables or unused`);
if (missing.length) {
  console.log(`\n${missing.length} string(s) without a Chinese translation:`);
  for (const m of missing) console.log("  " + m);
  process.exit(1);
}
console.log("every t()/tn() literal has a Chinese translation");
