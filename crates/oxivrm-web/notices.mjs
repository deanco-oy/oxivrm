// Collects the licenses of everything that ends up in the .wasm files.
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, readdirSync } from "node:fs";
import { dirname, join } from "node:path";

// Licenses that allow what MIT and Apache 2.0 allow.
const FREE = ["MIT", "Apache-2.0", "Zlib", "0BSD", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Unlicense", "CC0-1.0"];
FREE.push("BSL-1.0", "Unicode-3.0", "Apache-2.0 WITH LLVM-exception");

/** The license to use, or `undefined` if none fits. All of them where several apply at once. */
function choose(expression) {
  const parts = expression.replace(/[()]/g, "").split(" AND ");
  const chosen = parts.map((part) => {
    const options = part.split(/ OR |\//).map((option) => option.trim());
    return FREE.find((license) => options.includes(license));
  });
  return chosen.includes(undefined) ? undefined : chosen;
}

/** The files that say so. A crate with several licenses has one file for each. */
function texts(folder, chosen) {
  const files = readdirSync(folder).filter((file) => /^(licen[sc]e|copying|notice|unlicense|copyright)/i.test(file));
  const about = files.filter((file) => /notice|copyright/i.test(file));
  const word = { "Apache-2.0": /apache/i, "BSD-3-Clause": /bsd/i, "BSD-2-Clause": /bsd/i }[chosen[0]];
  const named = files.filter((file) => (word ?? new RegExp(chosen[0], "i")).test(file));
  const used = chosen.length === 1 && named.length > 0 ? [...new Set([...named, ...about])] : files;
  return used.map((file) => join(folder, file)).filter((file) => existsSync(file));
}

export function notices(root, features, crates) {
  const cargo = (args) => execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  const target = ["--target", "wasm32-unknown-unknown"];
  // Macros run while building and are not part of the result.
  const shape = ["-e", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}"];
  const tree = crates
    .map((crate) => cargo(["tree", "-p", crate, "--locked", ...target, ...shape, ...(crate === "oxivrm-web" ? features : [])]))
    .join("\n");
  const built = new Set(tree.split("\n").map((line) => line.split(" ").slice(0, 2).join(" ")));
  const { packages } = JSON.parse(cargo(["metadata", "--locked", "--format-version", "1", "--filter-platform", target[1]]));

  const byText = new Map();
  for (const { name, version, license, manifest_path, source, authors } of packages) {
    // Those of this repository have files of their own.
    if (!source || !built.has(`${name} v${version}`)) continue;
    const chosen = license && choose(license);
    if (!chosen) throw new Error(`${name} ${version} has the license ${license}, which nobody has checked yet`);
    let found = texts(dirname(manifest_path), chosen).map((file) => readFileSync(file, "utf8").trim());
    if (found.length === 0) {
      if (chosen[0] !== "MIT") throw new Error(`${name} ${version} comes without the text of its license`);
      const mit = readFileSync(join(root, "LICENSE-MIT"), "utf8").replace(/^Copyright.*$/m, "");
      found = [`Copyright (c) ${authors.join(", ") || `the authors of ${name}`}\n\n${mit.trim()}`];
    }
    const text = found.join("\n\n").replaceAll("\r\n", "\n");
    byText.set(text, [...(byText.get(text) ?? []), `${name} ${version} (${chosen.join(" and ")})`]);
  }

  const own = ["oxivrm", "oxivrm-wgpu", "oxivrm-convert", "oxivrm-lipsync", "oxivrm-web"];
  const isBuilt = (name) => [...built].some((line) => line.startsWith(`${name} `));
  const files = own.filter(isBuilt).map((name) => join(root, "crates", name, "THIRD-PARTY-NOTICES.md")).filter((f) => existsSync(f));
  const parts = files.map((file) => readFileSync(file, "utf8").trim());
  const intro =
    "# Libraries in this build\n\nThe .wasm files contain the libraries below, and `oxivrm_core.js` and the files named `unpack_` were written by wasm-bindgen.";
  parts.push(intro);
  for (const [text, names] of byText) parts.push(`## ${names.join(", ")}\n\n\`\`\`text\n${text}\n\`\`\``);
  const mine = readFileSync(join(root, "LICENSE-MIT"), "utf8").trim();
  parts.unshift(`# oxivrm\n\nUnder the license below or the Apache License 2.0, at your option.\n\n\`\`\`text\n${mine}\n\`\`\``);
  return `${parts.join("\n\n")}\n`;
}
