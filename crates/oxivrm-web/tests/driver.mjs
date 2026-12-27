// Opens a page in browsers that take WebDriver commands, such as Firefox and those built on WebKit, for
// tests/parts.mjs. DRIVER is the path of geckodriver or WebKitWebDriver, BROWSER the path of the browser.
// They need a screen for WebGL, such as the one of `xvfb-run`.
import { spawn } from "node:child_process";
import { createServer, request } from "node:http";

/** `answer(path)` gives the type and the content of a file, or nothing. */
export async function open(answer, problems) {
  const { DRIVER, BROWSER } = process.env;
  const site = createServer((asked, response) => {
    const [type, body] = answer(new URL(asked.url, "http://localhost").pathname) ?? [];
    response.writeHead(body ? 200 : 404, { "content-type": type ?? "text/plain", "content-length": body?.length ?? 0 }).end(body);
  });
  await new Promise((resolve) => site.listen(0, "127.0.0.1", resolve));

  const port = 20000 + (process.pid % 20000);
  const driver = spawn(DRIVER, [`--port=${port}`], { stdio: "ignore" });
  const command = async (method, path, body) => {
    // `fetch` gives up after five minutes, and without a graphics card a test can take longer.
    const { value } = await new Promise((resolve, reject) => {
      const sent = request(`http://127.0.0.1:${port}${path}`, { method, headers: { "content-type": "application/json" } });
      sent.on("error", reject).on("response", async (response) => {
        let text = "";
        for await (const part of response.setEncoding("utf8")) text += part;
        resolve(JSON.parse(text));
      });
      sent.end(body && JSON.stringify(body));
    });
    if (value?.error) throw new Error(`${value.error}: ${value.message}`);
    return value;
  };
  for (let tries = 0; ; tries++) {
    await new Promise((resolve) => setTimeout(resolve, 200));
    const ready = await command("GET", "/status").catch(() => undefined);
    if (ready) break;
    if (tries > 50) throw new Error(`${DRIVER} does not answer`);
  }
  const prefs = { "dom.webgpu.enabled": true, "gfx.webgpu.ignore-blocklist": true, "media.autoplay.default": 0, "webgl.force-enabled": true };
  const alwaysMatch = DRIVER.includes("gecko")
    ? { "moz:firefoxOptions": { binary: BROWSER, prefs } }
    : { "webkitgtk:browserOptions": { binary: BROWSER, args: ["--automation", "--autoplay-policy=allow"] } };
  const { sessionId, capabilities } = await command("POST", "/session", { capabilities: { alwaysMatch } });
  const session = `/session/${sessionId}`;
  await command("POST", `${session}/timeouts`, { script: 1800000 });

  const run = async (text, argument) => {
    // JSON has no `undefined`, but tests compare with it.
    const script = `
      const done = arguments[arguments.length - 1];
      const keep = (_, value) => value === undefined ? "\\0" : ArrayBuffer.isView(value) ? [...value] : value;
      // Firefox gives commands objects like \`Error\` of their own. This uses those of the page.
      const all = async () => window.eval(${JSON.stringify(`(${text})`)})(window.JSON.parse(arguments[0]));
      Promise.resolve().then(all).then(
        (value) => done({ value: JSON.stringify(value, keep), notes: window.notes?.splice(0) }),
        (error) => done({ error: String(error) + " " + error?.stack, notes: window.notes?.splice(0) }));`;
    const { value, error, notes } = await command("POST", `${session}/execute/async`, { script, args: [JSON.stringify(argument ?? null)] });
    problems.push(...(notes ?? []));
    if (error) throw new Error(error);
    const revive = (found) => {
      if (found === "\0") return undefined;
      if (found && typeof found === "object") for (const key of Object.keys(found)) found[key] = revive(found[key]);
      return found;
    };
    return value === undefined || value === null ? undefined : revive(JSON.parse(value));
  };
  const goto = async () => {
    await command("POST", `${session}/url`, { url: `http://localhost:${site.address().port}/` });
    await run(`() => {
      window.notes = [];
      for (const kind of ["error", "warn"]) {
        const say = console[kind];
        console[kind] = (...all) => { notes.push(all.join(" ")); say.apply(console, all); };
      }
      addEventListener("error", (event) => notes.push(event.message));
      addEventListener("unhandledrejection", (event) => notes.push(String(event.reason)));
    }`);
  };
  return {
    name: `${capabilities.browserName} ${capabilities.browserVersion}`,
    goto,
    evaluate: (inPage, argument) => run(String(inPage), argument),
    close: async () => {
      await command("DELETE", session).catch(() => {});
      driver.kill();
      site.close();
    },
  };
}
