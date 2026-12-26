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
const features = chosen ? ["--no-default-features", chosen] : [];
const manifest = readFileSync(join(here, "Cargo.toml"), "utf8");
const everything = [.../^default = \[(.*)\]/m.exec(manifest)[1].matchAll(/"(\w+)"/g)].map(([, name]) => name);
const included = chosen ? chosen.split("=")[1].split(",") : everything;
const cargo = ["build", "--profile", "web", "-p", "oxivrm-web", "--target", "wasm32-unknown-unknown"];
// Every browser with WebGPU has these instructions.
run("cargo", [...cargo, ...features], { RUSTFLAGS: "-Ctarget-feature=+simd128" });
rmSync(dist, { recursive: true, force: true });
mkdirSync(dist);
const built = join(target, "wasm32-unknown-unknown/web/oxivrm_web.wasm");
run("wasm-bindgen", ["--target", "web", "--out-dir", dist, "--out-name", "oxivrm_core", built]);

const wasm = join(dist, "oxivrm_core_bg.wasm");
const allowed = ["bulk-memory", "multivalue", "mutable-globals", "nontrapping-float-to-int"];
allowed.push("reference-types", "sign-ext", "simd");
const optimizer = join(dirname(createRequire(import.meta.url).resolve("binaryen/package.json")), "bin/wasm-opt");
const strip = ["--strip-debug", "--strip-producers", "--strip-target-features"];
run(process.execPath, [optimizer, "-Os", ...allowed.map((f) => `--enable-${f}`), ...strip, wasm, "-o", wasm]);

/** Leaves out what stands between `// #if feature` and `// #endif`, or `// #else`, without it. */
const choose = (text) => {
  let keep = true;
  return text
    .split("\n")
    .filter((line) => {
      const [, word, feature] = /^\s*\/\/ #(if|else|endif) ?(\w*)$/.exec(line) ?? [];
      if (word === "if" && !everything.includes(feature)) throw new Error(`there is no feature ${feature}`);
      if (word) keep = word === "if" ? included.includes(feature) : word === "endif" || !keep;
      return keep && !word;
    })
    .join("\n");
};
for (const file of ["index.js", "image.js", "index.d.ts"]) {
  writeFileSync(join(dist, file), choose(readFileSync(join(here, "js", file), "utf8")));
}
const legal = notices(root, features);
writeFileSync(join(dist, "THIRD-PARTY-NOTICES.md"), legal);

const bundle = async (contents, settings) => {
  const stdin = { contents, resolveDir: dist };
  const result = await build({ stdin, bundle: true, minify: true, write: false, legalComments: "none", ...settings });
  // The demo would end at such text.
  return result.outputFiles[0].text.replaceAll("</script", "<\\/script");
};
// Pages opened from the disk cannot start workers that are modules, so this is a plain script.
// It gets the core from the page and never looks for it itself.
const define = { "import.meta.url": '""' };
const worker = await bundle(readFileSync(join(here, "js/worker.js"), "utf8"), { format: "iife", define });
writeFileSync(join(dist, "worker.js"), worker);
const parts = {
  WASM: readFileSync(wasm).toString("base64"),
  WORKER: worker,
  NOTICES: legal.replaceAll("</script", "<\\/script"),
  PAGE: await bundle('import "../demo/demo.js";', { format: "esm" }),
};
const page = readFileSync(join(here, "demo/demo.html"), "utf8");
writeFileSync(join(dist, "demo.html"), page.replace(/<!--(WASM|WORKER|NOTICES|PAGE)-->/g, (_, name) => parts[name]));

// The comments are in the .d.ts files too.
for (const file of ["oxivrm_core.js", "index.js", "image.js"]) {
  const { code } = transformSync(readFileSync(join(dist, file), "utf8"), { minify: true, format: "esm" });
  writeFileSync(join(dist, file), code);
}

for (const file of ["oxivrm_core_bg.wasm", "oxivrm_core.js", "index.js", "image.js", "worker.js"]) {
  const bytes = readFileSync(join(dist, file));
  const kb = (size) => `${(size / 1000).toFixed(0)} KB`;
  console.log(`${file}: ${kb(bytes.length)}, gzip ${kb(gzipSync(bytes).length)}, brotli ${kb(brotliCompressSync(bytes).length)}`);
}
