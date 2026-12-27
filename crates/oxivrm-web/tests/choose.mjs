// Checks how build.mjs leaves out parts. `node --test tests/choose.mjs`. Needs no build.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { choose } from "../choose.mjs";

const everything = ["a", "b"];

test("parts without their feature are left out", () => {
  const text = "1\n// #if a\n2\n  // #if b\n3\n  // #else\n4\n  // #endif\n// #endif\n5\n";
  assert.equal(choose(text, ["a", "b"], everything), "1\n2\n3\n5\n");
  assert.equal(choose(text, ["a"], everything), "1\n2\n4\n5\n");
  assert.equal(choose(text, ["b"], everything), "1\n5\n");
});

test("the line ends of Windows make no difference", () => {
  const manifest = readFileSync(new URL("../Cargo.toml", import.meta.url), "utf8");
  const features = [...manifest.matchAll(/^(\w+) = \[/gm)].map(([, name]) => name);
  for (const file of ["index.js", "index.d.ts", "three.js", "three.d.ts"]) {
    const text = readFileSync(new URL(`../js/${file}`, import.meta.url), "utf8").replaceAll("\r\n", "\n");
    for (const included of [features, ["webgl"], []]) {
      const chosen = choose(text, included, features);
      assert.equal(choose(text.replaceAll("\n", "\r\n"), included, features), chosen);
      assert.ok(!chosen.includes("// #"), "a mark is left");
    }
    for (const included of [[], ["webgl"], ["webgl", "share"]]) assert.ok(!choose(text, included, features).includes("./webgl/"));
    // What is only for WebGL leaves the other out.
    const without = choose(text, features.filter((name) => name !== "webgpu" && name !== "layers"), features);
    assert.ok(!/navigator\.gpu|three\/webgpu|three-nodes|GPUDevice/.test(without), file);
  }
});

test("wrong marks stop the build", () => {
  for (const [text, message] of [
    ["1\n2", /there is no #if/],
    ["// #if c\n// #endif", /no feature c/],
    ["// #if a\n1", /no #endif/],
    ["// #endif\n// #if a", /without #if/],
    ["// #if a\n// #endfi", /means nothing/],
  ]) {
    assert.throws(() => choose(text, [], everything), message);
  }
});
