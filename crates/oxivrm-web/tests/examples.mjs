// Opens every page of examples/ in a real Chrome and uses it. `node tests/examples.mjs [--pictures folder]`.
// Needs a build with every feature, and the sample avatars. CHROME is the path of the browser.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { SAMPLE } from "../examples/sample.js";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const avatars = join(root, "../../avatars");
const at = process.argv.indexOf("--pictures");
const pictures = at < 0 ? undefined : process.argv[at + 1];
if (pictures) mkdirSync(pictures, { recursive: true });

/** Half a second of a buzz, as a .wav file. */
function buzz() {
  const wav = Buffer.alloc(44 + 16000);
  wav.write("RIFF", 0);
  wav.writeUInt32LE(36 + 16000, 4);
  wav.write("WAVEfmt ", 8);
  wav.writeUInt32LE(16, 16);
  wav.writeUInt16LE(1, 20);
  wav.writeUInt16LE(1, 22);
  wav.writeUInt32LE(16000, 24);
  wav.writeUInt32LE(32000, 28);
  wav.writeUInt16LE(2, 32);
  wav.writeUInt16LE(16, 34);
  wav.write("data", 36);
  wav.writeUInt32LE(16000, 40);
  for (let i = 0; i < 8000; i++) wav.writeInt16LE(((i % 130) / 130 - 0.5) * 20000, 44 + i * 2);
  return wav;
}

const args = ["--enable-unsafe-webgpu", "--use-webgpu-adapter=swiftshader", "--enable-features=Vulkan"];
args.push("--use-angle=swiftshader", "--use-vulkan=swiftshader", "--autoplay-policy=no-user-gesture-required");
args.push("--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream");
const browser = await chromium.launch({ executablePath: process.env.CHROME ?? "/usr/bin/google-chrome", args });
const types = { css: "text/css", html: "text/html", js: "text/javascript", wasm: "application/wasm" };

/** Opens an example, waits until its avatar is there, and hands it to `use`. */
async function example(name, use) {
  const page = await browser.newPage({ viewport: { width: 480, height: 360 } });
  const problems = [];
  page.on("console", (m) => m.type() === "error" && problems.push(m.text()));
  page.on("pageerror", (e) => problems.push(e.message));
  await page.route("**", (route) => {
    const url = route.request().url();
    if (url === SAMPLE) {
      const headers = { "access-control-allow-origin": "*" };
      return route.fulfill({ headers, body: readFileSync(join(avatars, "sample-a.vrm")) });
    }
    const { pathname, hostname } = new URL(url);
    if (hostname === "cdn.jsdelivr.net") {
      const [, name, file] = /^\/npm\/([a-z]+)@[\d.]+\/(.+)$/.exec(pathname);
      const headers = { "access-control-allow-origin": "*" };
      return route.fulfill({ headers, contentType: types.js, body: readFileSync(join(root, "node_modules", name, file)) });
    }
    if (pathname === "/favicon.ico") return route.fulfill({ status: 204 });
    route.fulfill({ contentType: types[pathname.split(".").pop()], body: readFileSync(join(root, pathname)) });
  });
  await page.goto(`https://localhost/examples/${name}.html`);
  await page.waitForFunction(() => /VRM Public License/.test(document.body.textContent), null, { timeout: 120_000 });
  await use(page);
  if (pictures) await page.screenshot({ path: join(pictures, `${name}.png`) });
  assert.deepEqual(problems, [], name);
  await page.close();
  console.log(`ok  examples/${name}.html`);
}

const message = (page) => page.textContent("#message");

await example("index", async (page) => {
  const links = await page.$$eval("li a", (all) => all.map((a) => a.getAttribute("href")));
  for (const link of links) readFileSync(join(root, "examples", link));
});

await example("element", async (page) => {
  await page.waitForFunction(() => document.querySelector("vrm-avatar").avatar, null, { timeout: 60_000 });
  await page.waitForTimeout(500);
});

await example("basic", async (page) => {
  /** Drops a file on the page, as from a folder. */
  const drop = async (file, name) => {
    const bytes = readFileSync(join(avatars, file)).toString("base64");
    await page.evaluate(async ([bytes, name]) => {
      const content = await (await fetch(`data:;base64,${bytes}`)).blob();
      const dataTransfer = new DataTransfer();
      dataTransfer.items.add(new File([content], name));
      document.dispatchEvent(new DragEvent("drop", { dataTransfer, cancelable: true }));
    }, [bytes, name]);
  };
  await drop("sample.vrma", "not an avatar.vrm");
  await page.waitForFunction(() => !/Loading|License/.test(document.querySelector("#message").textContent));
  await drop("sample-b.vrm", "another.vrm");
  await page.waitForFunction(() => /Constraint/.test(document.querySelector("#message").textContent), null, { timeout: 60_000 });
  await drop("sample.vrma", "dance.vrma");
  await page.waitForTimeout(1500);
  assert.match(await message(page), /Constraint/);
});

await example("talking", async (page) => {
  await page.setInputFiles("#file", { name: "voice.wav", mimeType: "audio/wav", buffer: buzz() });
  await page.waitForTimeout(1500);
  await page.click("#microphone");
  await page.waitForTimeout(1000);
  assert.match(await message(page), /License/);
});

await example("animation", async (page) => {
  const saving = page.waitForEvent("download");
  await page.click("#save");
  const saved = readFileSync(await (await saving).path());
  assert.equal(saved.toString("latin1", 0, 4), "glTF");
  await page.waitForTimeout(500);
});

await example("shaders", async (page) => {
  for (const look of ["dissolve", "gold", "comic", "usual", "hologram"]) {
    await page.click(`[data-look=${look}]`);
    await page.waitForFunction(() => /License/.test(document.querySelector("#message").textContent), null, { timeout: 60_000 });
    await page.waitForTimeout(1500);
    if (pictures) await page.screenshot({ path: join(pictures, `shaders-${look}.png`) });
  }
});

await example("three", async (page) => {
  await page.waitForTimeout(1500);
  assert.match(await message(page), /License/);
});

// tests/three.mjs draws for a headset. Here none is there, and the page has to work anyway.
await example("vr", async (page) => {
  await page.setInputFiles("#file", join(avatars, "sample-b.vrm"));
  await page.waitForFunction(() => /Constraint/.test(document.querySelector("#message").textContent), null, { timeout: 60_000 });
  await page.waitForTimeout(500);
  assert.ok(await page.locator("#VRButton").isVisible());
});

await browser.close();
