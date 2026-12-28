// `node --test tests/paths.mjs`: folders of the computer that builds stay out of dist/.
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { check, hide, mentions } from "../paths.mjs";

test("paths are found however they are written", () => {
  const home = "C:\\Users\\Jane Doe";
  for (const path of ["C:\\Users\\Jane Doe\\.cargo", "C:\\\\Users\\\\Jane Doe\\\\x", "c:/users/jane doe/x"]) {
    assert.ok(mentions(`before${path}after`, home), path);
  }
  assert.ok(!mentions("C:\\Users\\Jane Doelle\\x /cargo/registry", home));
  assert.ok(mentions("/home/jane/.cargo", "/home/jane") && !mentions("/home/janet/", "/home/jane"));
  // Some containers have no real one.
  assert.ok(!mentions("/cargo/registry", "/"));
});

test("Rust gets a short name for each folder", () => {
  const flags = hide({ home: "/home/jane doe", cargo: "/home/jane doe/.cargo", rust: undefined, build: "/" });
  assert.deepEqual(flags, [
    "--remap-path-prefix=/home/jane doe=/home",
    "--remap-path-prefix=/home/jane doe/.cargo=/cargo",
  ]);
});

test("a file with such a path stops the build", () => {
  const folder = mkdtempSync(join(tmpdir(), "oxivrm-"));
  try {
    mkdirSync(join(folder, "webgl"));
    writeFileSync(join(folder, "a.js"), "/cargo/registry");
    check(folder, "/home/jane");
    const text = Buffer.from("/home/jane/.cargo/registry");
    writeFileSync(join(folder, "webgl/core.wasm"), Buffer.concat([Buffer.from([0, 255, 200]), text]));
    assert.throws(() => check(folder, "/home/jane"), /core\.wasm contains/);
  } finally {
    rmSync(folder, { recursive: true });
  }
});
