// Builds dist/: the package, and demo.html, which holds everything in one file.
// Needs Rust with the target wasm32-unknown-unknown, wasm-bindgen-cli in the version of
// Cargo.lock, and `npm install`. `--features=props,limbs` builds only those features of Cargo.toml,
// and `--features=` none of them.
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, gzipSync } from "node:zlib";
import { build, transformSync } from "esbuild";
import { notices } from "./notices.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "../..");
const dist = join(here, "dist");
const target = process.env.CARGO_TARGET_DIR ?? join(root, "target");
const run = (program, args, env) =>
  execFileSync(program, args, { cwd: root, stdio: "inherit", env: { ...process.env, ...env } });

const chosen = process.argv.find((option) => option.startsWith("--features="));
const manifest = readFileSync(join(here, "Cargo.toml"), "utf8");
const byDefault = [.../^default = \[(.*)\]/m.exec(manifest)[1].matchAll(/"(\w+)"/g)].map(([, name]) => name);
// WebGPU is always there, and WebGL gets a file of its own.
const everything = [...byDefault.filter((name) => name !== "webgpu"), "webgl"];
const included = chosen ? chosen.split("=")[1].split(",").filter(Boolean) : everything;
const parts = included.filter((name) => name !== "webgl");
const only = (names) => ["--no-default-features", `--features=${names.join(",")}`];
const allowed = ["bulk-memory", "multivalue", "mutable-globals", "nontrapping-float-to-int"];
allowed.push("reference-types", "sign-ext", "simd");
const optimizer = join(dirname(createRequire(import.meta.url).resolve("binaryen/package.json")), "bin/wasm-opt");
const strip = ["--strip-debug", "--strip-producers", "--strip-target-features"];

/** Writes the core with these features to a folder. */
const compile = (folder, features) => {
  const cargo = ["build", "--profile", "web", "-p", "oxivrm-web", "--target", "wasm32-unknown-unknown"];
  // Every browser with WebGPU has these instructions, and those of the last years without it.
  run("cargo", [...cargo, ...only(features)], { RUSTFLAGS: "-Ctarget-feature=+simd128" });
  mkdirSync(folder, { recursive: true });
  const built = join(target, "wasm32-unknown-unknown/web/oxivrm_web.wasm");
  run("wasm-bindgen", ["--target", "web", "--out-dir", folder, "--out-name", "oxivrm_core", built]);
  const wasm = join(folder, "oxivrm_core_bg.wasm");
  run(process.execPath, [optimizer, "-Os", ...allowed.map((f) => `--enable-${f}`), ...strip, wasm, "-o", wasm]);
};
rmSync(dist, { recursive: true, force: true });
compile(dist, [...parts, "webgpu"]);
const folders = [dist];
if (included.includes("webgl")) {
  folders.push(join(dist, "webgl"));
  // A page cannot draw layers of its own there.
  compile(folders[1], [...parts.filter((name) => name !== "layers"), "webgl"]);
}

/** Leaves out what stands between `// #if feature` and `// #endif`, or `// #else`, without it. */
const choose = (text) => {
  /** For each `#if` around a line, whether to keep it. */
  const keep = [];
  return text
    .split("\n")
    .filter((line) => {
      const [, word, feature] = /^\s*\/\/ #(if|else|endif) ?(\w*)$/.exec(line) ?? [];
      if (word === "if" && !everything.includes(feature)) throw new Error(`there is no feature ${feature}`);
      if (word === "if") keep.push(included.includes(feature));
      if (word === "else") keep.push(!keep.pop());
      if (word === "endif") keep.pop();
      return !word && !keep.includes(false);
    })
    .join("\n");
};
for (const file of ["index.js", "index.d.ts"]) {
  writeFileSync(join(dist, file), choose(readFileSync(join(here, "js", file), "utf8")));
}
for (const folder of folders) writeFileSync(join(folder, "image.js"), readFileSync(join(here, "js/image.js")));
const legal = notices(root, only([...included, "webgpu"]));
writeFileSync(join(dist, "THIRD-PARTY-NOTICES.md"), legal);

const bundle = async (contents, settings, resolveDir = dist) => {
  const stdin = { contents, resolveDir };
  const result = await build({ stdin, bundle: true, minify: true, write: false, legalComments: "none", ...settings });
  // The demo would end at such text.
  return result.outputFiles[0].text.replaceAll("</script", "<\\/script");
};
// Pages opened from the disk cannot start workers that are modules, so this is a plain script.
// It gets the core from the page and never looks for it itself.
const define = { "import.meta.url": '""' };
for (const folder of folders) {
  const worker = await bundle(readFileSync(join(here, "js/worker.js"), "utf8"), { format: "iife", define }, folder);
  writeFileSync(join(folder, "worker.js"), worker);
}
const content = (folder, file, form) => (folder ? readFileSync(join(folder, file), form) : "");
const inserted = {
  WASM: content(dist, "oxivrm_core_bg.wasm", "base64"),
  WORKER: content(dist, "worker.js", "utf8"),
  WEBGL_WASM: content(folders[1], "oxivrm_core_bg.wasm", "base64"),
  WEBGL_WORKER: content(folders[1], "worker.js", "utf8"),
  NOTICES: legal.replaceAll("</script", "<\\/script"),
  PAGE: await bundle('import "../demo/demo.js";', { format: "esm" }),
};
const page = readFileSync(join(here, "demo/demo.html"), "utf8");
writeFileSync(join(dist, "demo.html"), page.replace(/<!--([A-Z_]+)-->/g, (_, name) => inserted[name]));

// The comments are in the .d.ts files too.
const own = ["oxivrm_core.js", "image.js"];
for (const file of ["index.js", ...own, ...(folders[1] ? own.map((file) => `webgl/${file}`) : [])]) {
  const { code } = transformSync(readFileSync(join(dist, file), "utf8"), { minify: true, format: "esm" });
  writeFileSync(join(dist, file), code);
}

const files = ["oxivrm_core_bg.wasm", ...own, "worker.js"];
for (const file of ["index.js", ...files, ...(folders[1] ? files.map((file) => `webgl/${file}`) : [])]) {
  const bytes = readFileSync(join(dist, file));
  const kb = (size) => `${(size / 1000).toFixed(0)} KB`;
  console.log(`${file}: ${kb(bytes.length)}, gzip ${kb(gzipSync(bytes).length)}, brotli ${kb(brotliCompressSync(bytes).length)}`);
}
