// Checks the playground's tokenizer (`src/lib/saule-mode.ts`) against the
// language. Run with `npm run check-mode`.
//
// The pages' code blocks are highlighted with the TextMate grammar, which
// the lexer's tests pin. The playground's editor cannot use that grammar and
// has a tokenizer written by hand, and nothing else reads it: a keyword it
// does not know, or a number it reads in two halves, shows up only in the
// editor. This runs it over `grammar/conformance/tokens.sau`, which holds
// every kind of token, and compares with what the real lexer recorded for
// that file in `tokens.txt`, and then asks about the cases a list of kinds
// cannot show.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import ts from "typescript";
import { StringStream } from "@codemirror/language";

const www = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const root = path.resolve(www, "..", "grammar", "conformance");

// The tokenizer is TypeScript. It imports nothing of the site's, so taking
// its types off is all it needs to load; the copy is written beside
// `node_modules`, where its one import resolves, and taken away after.
const scratch = fs.mkdtempSync(path.join(www, ".check-mode-"));
let saule;
try {
  const source = fs.readFileSync(path.join(www, "src", "lib", "saule-mode.ts"), "utf8");
  const { outputText } = ts.transpileModule(source, {
    compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
  });
  const outfile = path.join(scratch, "saule-mode.mjs");
  fs.writeFileSync(outfile, outputText);
  ({ saule } = await import(pathToFileURL(outfile).href));
} finally {
  fs.rmSync(scratch, { recursive: true, force: true });
}

const parser = saule().language.streamParser;
function lex(source) {
  const state = parser.startState(2);
  const out = [];
  for (const line of source.split("\n")) {
    const stream = new StringStream(line, 2, 2);
    while (!stream.eol()) {
      stream.start = stream.pos;
      const style = parser.token(stream, state);
      if (stream.pos === stream.start) throw new Error("no progress at " + line);
      const text = stream.current();
      if (text.trim()) out.push([style, text]);
    }
  }
  return out;
}
const styleOf = (src, word) => lex(src).find(([, t]) => t === word)?.[0];
const cases = [
  ["local m = String.match(s, p)", "match", "variableName.function"],
  ["return range.end", "end", "variableName"],
  ["local k = node?.type", "type", "variableName"],
  ["Shape.Circle(1.0)", "Circle", "typeName"],
  ["self.super(name)", "super", "self"],
  ["x. end", "end", "keyword"],
  ["local a = match shape", "match", "keyword"],
  ["local s = a ..not b", "not", "operatorKeyword"],
  ["local ok = a < b and c > (d)", "a", "variableName"],
  ["local xs = filter<integer>(nums)", "filter", "variableName.function"],
  ["local n = 1e9", "1e9", "number"],
  ["local n = 1.5e-3", "1.5e-3", "number"],
  ["local n = 6E+23", "6E+23", "number"],
  ["local n = 2f", "2f", "number"],
  ["local n = 1..2", "1", "number"],
  // A `${…}` is code; the `}` of a table in it does not end it.
  ['local s = "a ${ {1}[1]! } b"', ' b"', "string"],
  ['local s = "${x:.2f}"', ":.2f", "string.special"],
  ['local s = "${f(a: x)}"', "x", "variableName"],
  ['local s = "\\${end}"', "\"\\${end}\"", "string"],
  ['local s = "$5 ${end}"', "end", "keyword"],
];
let failed = 0;
for (const [src, word, want] of cases) {
  const got = styleOf(src, word);
  if (got !== want) { failed++; console.log(`FAIL ${src}: ${word} is ${got}, want ${want}`); }
}
// And against the lexer's own recording of the conformance program.
const kinds = { "brace.special": "interp", "string.special": "format", comment: "comment", string: "string", number: "number", keyword: "keyword", definitionKeyword: "keyword", operatorKeyword: "keyword", self: "keyword", atom: "constant", typeName: "name", variableName: "name", "variableName.function": "name", "variableName.definition.function": "name", operator: "op", bracket: "op", punctuation: "op" };
const source = fs.readFileSync(root + "/tokens.sau", "utf8");
const want = fs.readFileSync(root + "/tokens.txt", "utf8").split("\n").filter(Boolean).map((l) => { const i = l.indexOf("\t"); return [l.slice(0, i), l.slice(i + 1).replace(/\\(.)/g, (_, c) => ({ n: "\n", t: "\t", r: "\r" })[c] ?? c)]; });
const norm = (k) => (k === "integer" || k === "float" ? "number" : k);
// Join what the tokenizer splits (a comment or string comes in pieces; `>>` closing two lists is two `>`).
const flat = (toks) => toks.map(([k, t]) => [k, t.replace(/\s+/g, "")]).filter(([, t]) => t).reduce((acc, [k, t]) => { const last = acc[acc.length - 1]; if (last && last[0] === k && (k === "comment" || k === "string")) last[1] += t; else acc.push([k, t]); return acc; }, []);
const split = (toks) => toks.flatMap(([k, t]) => (k === "op" && t.length > 1 && /^>+$/.test(t) ? [...t].map((c) => [k, c]) : [[k, t]]));
const got = split(flat(lex(source).map(([s, t]) => [kinds[s] ?? "?" + s, t])));
const exp = split(flat(want.map(([k, t]) => [norm(k), t])));
let shown = 0;
for (let i = 0; i < Math.max(got.length, exp.length); i++) {
  if (JSON.stringify(got[i]) !== JSON.stringify(exp[i])) { failed++; if (shown++ < 8) console.log("DIFF", i, "mode", got[i], "lexer", exp[i]); else break; }
}
console.log(got.length, "tokens;", failed, "failure(s)");
process.exit(failed ? 1 : 0);
