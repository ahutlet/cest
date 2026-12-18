// Runs a chess engine built for a browser Web Worker (usually Emscripten
// output: a .js script and a .wasm module) as a command-line UCI engine.
//
//   node uci-worker.mjs path/to/engine.js
//
// The script runs in a fresh V8 context that looks like a dedicated worker:
// postMessage, onmessage, addEventListener, importScripts, self, location,
// and a fetch that reads files next to the script. Each line on stdin is
// posted to the engine as a message, and each message the engine posts is
// written to stdout as a line. Builds that need threads (SharedArrayBuffer
// and nested workers) are not supported.

import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { dirname, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import vm from "node:vm";

const script = process.argv[2];
if (!script) {
  process.stderr.write("usage: node uci-worker.mjs engine.js\n");
  process.exit(2);
}
const scriptPath = resolve(script);
const scriptUrl = pathToFileURL(scriptPath).href;

const listeners = [];
const context = {
  console: { log: say, info: say, warn: complain, error: complain, debug: complain },
  setTimeout, clearTimeout, setInterval, clearInterval, queueMicrotask,
  performance, crypto, TextDecoder, TextEncoder, URL, Blob, Response, Headers,
  ReadableStream, WritableStream, TransformStream,
  navigator: { hardwareConcurrency: 1, userAgent: "cest-uci-worker" },
  location: workerLocation(scriptUrl),
  onmessage: null,
  postMessage: (data) => say(typeof data === "string" ? data : JSON.stringify(data)),
  addEventListener: (type, fn) => { if (type === "message") listeners.push(fn); },
  removeEventListener: (type, fn) => {
    const i = listeners.indexOf(fn);
    if (i >= 0) listeners.splice(i, 1);
  },
  importScripts: (...urls) => {
    for (const url of urls) run(readFileSync(localPath(url), "utf8"), url);
  },
  fetch: async (url) => {
    const path = localPath(typeof url === "string" ? url : url.url);
    const type = path.endsWith(".wasm") ? "application/wasm" : "application/octet-stream";
    return new Response(readFileSync(path), { headers: { "content-type": type } });
  },
  close: () => process.exit(0),
};
context.self = context;
context.globalThis = context;
vm.createContext(context);
// The context's own streaming compilation does not accept a Response made
// outside it, so read the whole response and compile the bytes instead.
vm.runInContext(`
  WebAssembly.instantiateStreaming = async (source, imports) =>
    WebAssembly.instantiate(await (await source).arrayBuffer(), imports);
  WebAssembly.compileStreaming = async (source) =>
    WebAssembly.compile(await (await source).arrayBuffer());
`, context);

// A file URL's origin is the string "null", which scripts that build URLs
// from location.origin + location.pathname turn into a bad path.
function workerLocation(href) {
  const url = new URL(href);
  return {
    href: url.href, origin: "file://", protocol: url.protocol, host: "", hostname: "",
    port: "", pathname: url.pathname, search: "", hash: "", toString: () => url.href,
  };
}

function say(...parts) {
  process.stdout.write(parts.join(" ") + "\n");
}

function complain(...parts) {
  process.stderr.write(parts.join(" ") + "\n");
}

function localPath(url) {
  const resolved = new URL(url, scriptUrl);
  if (resolved.protocol !== "file:") throw new Error(`only local files can be loaded, not ${url}`);
  return fileURLToPath(resolved);
}

function run(code, filename) {
  vm.runInContext(code, context, { filename });
}

function post(line) {
  const event = { data: line, type: "message" };
  if (typeof context.onmessage === "function") context.onmessage(event);
  for (const fn of listeners) fn(event);
}

process.chdir(dirname(scriptPath));
run(readFileSync(scriptPath, "utf8"), scriptPath);

const input = createInterface({ input: process.stdin });
input.on("line", (line) => {
  post(line);
  if (line.trim() === "quit") setTimeout(() => process.exit(0), 50);
});
input.on("close", () => setTimeout(() => process.exit(0), 50));
