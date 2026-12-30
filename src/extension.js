// The server of the extension: starts the Heartwood on this computer and passes on what it and the AI app say to each other.
// The app may run this in its own Node.js, whose input and output no other program can take over, so both are copied.
"use strict";
const { spawn } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");

const { env, platform } = process;
const home = os.homedir();

// The one whose window was opened last, as src/settings.rs notes it, or else the one where it is usually installed
function find() {
  const settings = env.APPDATA || env.XDG_CONFIG_HOME || path.join(home, ".config");
  const places = [];
  try {
    places.push(JSON.parse(fs.readFileSync(path.join(settings, "heartwood", "program.json"), "utf8")).path);
  } catch {} // it was never opened
  if (platform === "win32") {
    const local = env.LOCALAPPDATA || path.join(home, "AppData", "Local");
    places.push(path.join(local, "Programs", "Heartwood", "Heartwood.exe")); // as in windows/installer.nsi
  } else if (platform === "darwin") {
    const inside = "Applications/Heartwood.app/Contents/MacOS/heartwood";
    places.push(path.join("/", inside), path.join(home, inside));
  }
  return places.find((place) => typeof place === "string" && fs.existsSync(place));
}

const ADVICE =
  "Ask the user to install it from https://github.com/aegis-dev/heartwood/releases, or to open it once if they " +
  "have it or moved it, and then to quit this app completely and start it again.";

// Without Heartwood, the AI learns what is wrong, so that it can tell the user
function answer({ id, method, params }, problem) {
  const results = {
    initialize: () => ({
      protocolVersion: params?.protocolVersion ?? "2025-06-18",
      capabilities: { tools: {} },
      serverInfo: { name: "heartwood", title: "Heartwood", version: "0" },
      instructions: problem,
    }),
    ping: () => ({}),
    "tools/list": () => ({
      tools: [{ name: "start_task", description: problem, inputSchema: { type: "object" } }],
    }),
    "tools/call": () => ({ content: [{ type: "text", text: problem }], isError: true }),
  };
  if (id === undefined) return; // a notification
  const result = Object.hasOwn(results, method)
    ? { result: results[method]() }
    : { error: { code: -32601, message: "There is no such method" } };
  process.stdout.write(JSON.stringify({ jsonrpc: "2.0", id, ...result }) + "\n");
}

// Calls `each` with every whole line
function lines(stream, each) {
  let rest = "";
  stream.setEncoding("utf8").on("data", (text) => {
    const all = (rest + text).split("\n");
    rest = all.pop();
    all.filter((line) => line.trim()).forEach(each);
  });
}

function explain(problem) {
  lines(process.stdin, (line) => {
    try {
      answer(JSON.parse(line), problem);
    } catch {} // not a message
  });
  process.stdin.on("end", () => process.exit());
}

function run(program) {
  const folder = process.argv.filter((argument) => argument.startsWith("--documents="));
  const heartwood = spawn(program, ["--mcp", ...folder], { stdio: ["pipe", "pipe", "inherit"], windowsHide: true });
  heartwood.on("error", (error) => explain(`${program} could not be started: ${error.message}. ${ADVICE}`));
  heartwood.on("spawn", () => {
    lines(process.stdin, (line) => heartwood.stdin.write(line + "\n"));
    process.stdin.on("end", () => heartwood.stdin.end());
    heartwood.stdin.on("error", () => {}); // it has ended, which "close" tells
    lines(heartwood.stdout, (line) => process.stdout.write(line + "\n"));
    heartwood.on("close", (code) => process.exit(code ?? 1));
  });
}

const program = find();
if (program) run(program);
else explain(`Heartwood was not found on this computer. ${ADVICE}`);
