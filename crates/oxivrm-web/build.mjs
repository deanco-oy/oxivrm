// Builds dist/: the package, and demo.html, which holds everything in one file.
// Needs Rust with the target wasm32-unknown-unknown, wasm-bindgen-cli in the version of
// Cargo.lock, and `npm install`. `--features=props,limbs` builds only those features of Cargo.toml,
// and `--features=` none of them. `--compact` makes the .wasm files smaller by building Rust's standard
// library for size too. That needs `rustup component add rust-src` and settings of the compiler that may
// still change, and bugs in Rust then say "unreachable" in the console instead of what went wrong.
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { brotliCompressSync, gzipSync } from "node:zlib";
import { build, transformSync } from "esbuild";
import { choose } from "./choose.mjs";
import { notices } from "./notices.mjs";
import { check, hide } from "./paths.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, "../..");
const dist = join(here, "dist");
const target = process.env.CARGO_TARGET_DIR ?? join(root, "target");
const run = (program, args, env) =>
  execFileSync(program, args, { cwd: root, stdio: "inherit", env: { ...process.env, ...env } });

const chosen = process.argv.find((option) => option.startsWith("--features="));
const manifest = readFileSync(join(here, "Cargo.toml"), "utf8");
const byDefault = [.../^default = \[([^\]]*)\]/m.exec(manifest)[1].matchAll(/"(\w+)"/g)].map(([, name]) => name);
// WebGPU is always there, and WebGL gets a file of its own.
const everything = [...byDefault.filter((name) => name !== "webgpu"), "webgl"];
const included = chosen ? chosen.split("=")[1].split(",").filter(Boolean) : everything;
const parts = included.filter((name) => name !== "webgl");
const compact = ["-Zbuild-std=std,panic_abort", "-Zbuild-std-features=optimize_for_size", "-Zpanic-immediate-abort"];
compact.push("--config", 'profile.web.panic="immediate-abort"');
const isCompact = process.argv.includes("--compact");
const only = (names) => ["--no-default-features", `--features=${names.join(",")}`];
const allowed = ["bulk-memory", "multivalue", "mutable-globals", "nontrapping-float-to-int"];
allowed.push("reference-types", "sign-ext", "simd");
const optimizer = join(dirname(createRequire(import.meta.url).resolve("binaryen/package.json")), "bin/wasm-opt");
const hidden = hide({
  home: homedir(),
  oxivrm: root,
  build: resolve(root, target),
  cargo: resolve(root, process.env.CARGO_HOME ?? join(homedir(), ".cargo")),
  rust: execFileSync("rustc", ["--print", "sysroot"], { cwd: root, encoding: "utf8" }).trim(),
});
const strip = ["--strip-debug", "--strip-producers", "--strip-target-features"];

/** Writes a crate with these features to a folder. */
const compile = (folder, features, crate = "oxivrm-web", name = "oxivrm_core") => {
  const cargo = ["build", "--profile", "web", "-p", crate, "--target", "wasm32-unknown-unknown"];
  // Every browser with WebGPU has these instructions, and those of the last years without it.
  // Folders can have spaces, so these flags are not in RUSTFLAGS, which Cargo splits there.
  const flags = ["-Ctarget-feature=+simd128", ...hidden].join("\x1f");
  const env = { CARGO_ENCODED_RUSTFLAGS: flags, ...(isCompact && { RUSTC_BOOTSTRAP: "1" }) };
  run("cargo", [...cargo, ...(features ? only(features) : []), ...(isCompact ? compact : [])], env);
  mkdirSync(folder, { recursive: true });
  const built = join(target, `wasm32-unknown-unknown/web/${crate.replaceAll("-", "_")}.wasm`);
  run("wasm-bindgen", ["--target", "web", "--out-dir", folder, "--out-name", name, built]);
  const wasm = join(folder, `${name}_bg.wasm`);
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
// What unpacks avatars. Pages fetch it only for those that need it.
const unpackers = included.includes("unpack") ? ["unpack_images", "unpack_meshes"] : [];
for (const name of unpackers) {
  compile(dist, [name.replace("unpack_", "")], "oxivrm-unpack", name);
  for (const end of [".js", "_bg.wasm"]) {
    if (folders[1]) copyFileSync(join(dist, name + end), join(folders[1], name + end));
  }
}
/** What pages load only when they need it. */
const extras = ["convert", "lipsync", "unity"].filter((name) => included.includes(name));
for (const name of extras) {
  compile(dist, undefined, `oxivrm-web-${name}`, `oxivrm_${name}`);
  const files = [".js", ".d.ts", "_bg.wasm"].map((end) => `oxivrm_${name}${end}`);
  if (folders[1]) for (const file of files) copyFileSync(join(dist, file), join(folders[1], file));
}

// Pages load three.js and what follows only if they import it.
const scripts = ["index.js", ...(included.includes("share") ? ["three.js"] : []), "camera.js", "element.js"];
for (const folder of folders) {
  // The folder webgl is complete, for pages that only want WebGL.
  const own = folder === dist ? [...included, "webgpu"] : included.filter((name) => name !== "layers");
  for (const file of scripts.flatMap((name) => [name, name.replace(".js", ".d.ts")])) {
    const text = readFileSync(join(here, "js", file), "utf8");
    // The other files have no such parts.
    const hasParts = file.startsWith("index") || file.startsWith("three");
    writeFileSync(join(folder, file), hasParts ? choose(text, own, [...everything, "webgpu"]) : text);
  }
  copyFileSync(join(here, "js/image.js"), join(folder, "image.js"));
  if (unpackers.length) copyFileSync(join(here, "js/unpack.js"), join(folder, "unpack.js"));
  if (extras.includes("unity")) copyFileSync(join(here, "js/unity.js"), join(folder, "unity.js"));
}
const nodes = scripts.includes("three.js") ? ["three-nodes.js"] : [];
if (nodes.length) copyFileSync(join(here, "js/three-nodes.js"), join(dist, "three-nodes.js"));
const rooms = scripts.includes("three.js") ? ["three-room.js"] : [];
for (const folder of rooms.length ? folders : []) copyFileSync(join(here, "js/three-room.js"), join(folder, "three-room.js"));
const separate = [...extras.map((name) => `oxivrm-web-${name}`), ...(unpackers.length ? ["oxivrm-unpack"] : [])];
const legal = notices(root, only([...included, "webgpu"]), ["oxivrm-web", ...separate]);
writeFileSync(join(dist, "THIRD-PARTY-NOTICES.md"), legal);
for (const file of ["LICENSE-APACHE", "LICENSE-MIT"]) copyFileSync(join(root, file), join(dist, file));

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
  const text = choose(readFileSync(join(here, "js/worker.js"), "utf8"), included, everything);
  const worker = await bundle(text, { format: "iife", define }, folder);
  writeFileSync(join(folder, "worker.js"), worker);
}
const content = (folder, file, form) => (folder ? readFileSync(join(folder, file), form) : "");
const inserted = {
  WASM: content(dist, "oxivrm_core_bg.wasm", "base64"),
  WORKER: content(dist, "worker.js", "utf8"),
  UNPACK_IMAGES: content(unpackers.length && dist, "unpack_images_bg.wasm", "base64"),
  UNPACK_MESHES: content(unpackers.length && dist, "unpack_meshes_bg.wasm", "base64"),
  CONVERT_WASM: content(extras.includes("convert") && dist, "oxivrm_convert_bg.wasm", "base64"),
  LIPSYNC_WASM: content(extras.includes("lipsync") && dist, "oxivrm_lipsync_bg.wasm", "base64"),
  UNITY_WASM: content(extras.includes("unity") && dist, "oxivrm_unity_bg.wasm", "base64"),
  WEBGL_WASM: content(folders[1], "oxivrm_core_bg.wasm", "base64"),
  WEBGL_WORKER: content(folders[1], "worker.js", "utf8"),
  NOTICES: legal.replaceAll("</script", "<\\/script"),
  PAGE: await bundle('import "../demo/demo.js";', { format: "esm" }),
};
const page = readFileSync(join(here, "demo/demo.html"), "utf8");
writeFileSync(join(dist, "demo.html"), page.replace(/<!--([A-Z_]+)-->/g, (_, name) => inserted[name]));

// The comments are in the .d.ts files too.
const written = [...scripts, ...rooms, "oxivrm_core.js", "image.js", ...(unpackers.length ? ["unpack.js"] : [])];
written.push(...extras.map((name) => `oxivrm_${name}.js`), ...unpackers.map((name) => `${name}.js`));
if (extras.includes("unity")) written.push("unity.js");
const all = [...written, ...nodes, ...(folders[1] ? written.map((file) => `webgl/${file}`) : [])];
for (const file of all) {
  const { code } = transformSync(readFileSync(join(dist, file), "utf8"), { minify: true, format: "esm" });
  writeFileSync(join(dist, file), code);
}

const others = ["oxivrm_core_bg.wasm", "worker.js", ...extras.map((name) => `oxivrm_${name}_bg.wasm`)];
others.push(...unpackers.map((name) => `${name}_bg.wasm`));
for (const file of [...all, ...others, ...(folders[1] ? others.map((file) => `webgl/${file}`) : [])]) {
  const bytes = readFileSync(join(dist, file));
  const kb = (size) => `${(size / 1000).toFixed(0)} KB`;
  console.log(`${file}: ${kb(bytes.length)}, gzip ${kb(gzipSync(bytes).length)}, brotli ${kb(brotliCompressSync(bytes).length)}`);
}

check(dist, homedir());
