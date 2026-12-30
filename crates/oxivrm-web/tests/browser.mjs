// Opens avatars in dist/demo.html, in a real Chrome, and checks that they are drawn while the
// page keeps moving and nothing leaves it. `node tests/browser.mjs [files ...] [--motion file]
// [--pictures folder] [--phone] [--software] [--webgl]`. Without files it takes the sample avatars. With --phone, the
// graphics card reads ASTC textures and no BC7, as in phones. With --software there is none.
// With --webgl the browser does not know WebGPU.
// CHROME is the path of the browser. It draws with Chrome's software renderer, so times
// say nothing about a graphics card.
import assert from "node:assert/strict";
import { mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { basename, dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { chromium } from "playwright-core";

const here = dirname(fileURLToPath(import.meta.url));
const files = process.argv.slice(2);
const option = (name) => {
  const at = files.indexOf(name);
  return at < 0 ? undefined : files.splice(at, 2)[1];
};
const pictures = option("--pictures");
const motion = option("--motion");
const phone = files.includes("--phone");
if (phone) files.splice(files.indexOf("--phone"), 1);
const software = files.includes("--software");
if (software) files.splice(files.indexOf("--software"), 1);
const webgl = files.includes("--webgl");
if (webgl) files.splice(files.indexOf("--webgl"), 1);
if (pictures) mkdirSync(pictures, { recursive: true });
if (files.length === 0) {
  const samples = join(here, "../../../avatars");
  files.push(...readdirSync(samples).filter((f) => f.endsWith(".vrm")).map((f) => join(samples, f)));
}

const args = ["--use-angle=swiftshader"];
if (webgl) args.push("--disable-features=WebGPU", "--enable-unsafe-swiftshader");
else args.push("--enable-unsafe-webgpu", "--use-webgpu-adapter=swiftshader", "--enable-features=Vulkan", "--use-vulkan=swiftshader");
const browser = await chromium.launch({ executablePath: process.env.CHROME ?? "/usr/bin/google-chrome", args });
let failed = 0;

/** The canvas can only be read in the frame that drew it. */
const look = (page) =>
  page.evaluate(
    () =>
      new Promise((resolve) =>
        requestAnimationFrame(() =>
          requestAnimationFrame(() => {
            const canvas = document.getElementById("canvas");
            const small = new OffscreenCanvas(60, 80).getContext("2d");
            small.drawImage(canvas, 0, 0, 60, 80);
            const pixels = [...small.getImageData(0, 0, 60, 80).data];
            resolve({ url: canvas.toDataURL("image/jpeg", 0.9), pixels });
          }),
        ),
      ),
  );

const kindsOf = (file) => {
  const bytes = readFileSync(file);
  return JSON.parse(bytes.subarray(20, 20 + bytes.readUInt32LE(12))).images?.map(({ mimeType }) => mimeType) ?? [];
};

for (const file of files) {
  const page = await browser.newPage({ viewport: { width: 480, height: 640 } });
  const problems = [];
  const started = [];
  page.on("worker", (worker) => started.push(worker.url()));
  page.on("console", (m) => ["error", "warning"].includes(m.type()) && !/GPU stall due to ReadPixels/.test(m.text()) && problems.push(m.text()));
  page.on("pageerror", (e) => problems.push(e.message));
  page.on("request", (r) => /^(https?|wss?):/.test(r.url()) && problems.push(`asked for ${r.url()}`));
  await page.addInitScript(([phone, software, webgl]) => {
    [window.formats, window.bitmaps] = [{}, 0];
    if (webgl) return delete Navigator.prototype.gpu;
    const { values } = GPUSupportedFeatures.prototype;
    const hidden = "texture-compression-bc";
    if (phone) GPUSupportedFeatures.prototype.values = function () {
      return [...values.call(this)].filter((name) => name !== hidden).values();
    };
    // Software renderers get no compressed textures, so this one claims to be a graphics card.
    if (!software) Object.defineProperty(GPUAdapterInfo.prototype, "isFallbackAdapter", { get: () => false });
    const { createTexture } = GPUDevice.prototype;
    GPUDevice.prototype.createTexture = function (settings) {
      const kind = settings.format.split("-")[0];
      window.formats[kind] = (window.formats[kind] ?? 0) + 1;
      return createTexture.call(this, settings);
    };
    const { copyExternalImageToTexture } = GPUQueue.prototype;
    GPUQueue.prototype.copyExternalImageToTexture = function (...settings) {
      window.bitmaps++;
      return copyExternalImageToTexture.apply(this, settings);
    };
  }, [phone, software, webgl]);
  if (webgl) await page.addInitScript({ path: join(here, "slow-programs.js") });
  try {
    await page.goto(pathToFileURL(join(here, "../dist/demo.html")).href);
    await page.waitForFunction(() => "ready" in document.body.dataset, null, { timeout: 20000 });
    await page.waitForTimeout(500);
    const input = page.locator("[data-open]");
    await input.nth(0).setInputFiles({ name: "notes.txt", mimeType: "text/plain", buffer: Buffer.from("Hello") });
    assert.equal(await page.locator(".error").textContent(), "notes.txt is not a VRM avatar.");
    // The longest time that the page did not react.
    await page.evaluate(() => {
      window.longest = 0;
      let last = performance.now();
      setInterval(() => {
        const now = performance.now();
        [window.longest, last] = [Math.max(window.longest, now - last), now];
      }, 4);
    });
    const empty = (await look(page)).pixels;
    await page.evaluate(() => (window.longest = 0));
    const start = Date.now();
    await input.nth(0).setInputFiles(file);
    await page.waitForFunction(() => !document.getElementById("panel").hidden || document.querySelector(".error"), null, { timeout: 60000 });
    const time = Date.now() - start;
    const message = await page.locator("#message").textContent();
    assert.equal(message, "");
    const still = await page.evaluate(() => window.longest);
    if (motion) {
      await input.nth(1).setInputFiles(motion);
      await page.waitForFunction(() => !document.getElementById("stop").hidden, null, { timeout: 20000 });
    }
    await page.waitForTimeout(1200);
    const { url, pixels } = await look(page);
    await input.nth(1).setInputFiles({ name: "broken.vrma", mimeType: "", buffer: Buffer.from("Hello") });
    await page.waitForFunction(() => document.querySelector(".error"), null, { timeout: 20000 });
    assert.match(await page.locator(".error").textContent(), /broken.vrma cannot be opened/);
    const changed = pixels.filter((value, i) => i % 4 === 0 && Math.abs(value - empty[i]) > 8).length;
    const name = basename(file).replace(/\.\w+$/, "");
    if (pictures) {
      writeFileSync(join(pictures, `${name}.jpg`), Buffer.from(url.split(",")[1], "base64"));
      if (files.length < 4) await page.screenshot({ path: join(pictures, `${name}-page.png`) });
    }
    assert.ok(changed > 100, `only ${changed} of ${pixels.length / 4} pixels changed: the avatar is missing`);
    const kinds = kindsOf(file);
    if (kinds.length > 0) {
      const sent = await page.evaluate(() => window.bitmaps);
      if (phone || software || webgl || kinds.includes("image/ktx2")) assert.ok(started.length > 0, "no web worker prepared images");
      else assert.ok(sent > 0, "the graphics card prepared no images");
    }
    if (webgl) assert.ok(await page.evaluate(() => window.programs > 0), "no program was made in the background");
    assert.deepEqual(problems, []);
    const { bc7 = 0, astc = 0 } = await page.evaluate(() => window.formats);
    assert.equal(phone ? bc7 : astc, 0, "the wrong kind of texture");
    const mb = (statSync(file).size / 1e6).toFixed(1);
    console.log(`ok     ${name}: ${mb} MB open in ${time} ms, page still for at most ${still.toFixed(0)} ms, ${bc7} BC7 and ${astc} ASTC textures`);
  } catch (error) {
    failed++;
    console.log(`FAILED ${basename(file)}: ${error.message.split("\n")[0]} ${problems.slice(0, 3).join(" | ")}`);
  }
  await page.close();
}
await browser.close();
process.exitCode = failed ? 1 : 0;
