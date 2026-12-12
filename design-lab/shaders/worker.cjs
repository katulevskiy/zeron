#!/usr/bin/env node
// A manually started companion. The plugin cannot start processes or pass
// file paths, executables, gallery code or browser options to this worker.
"use strict";
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const readline = require("node:readline");
const { spawn, execFile } = require("node:child_process");
const run = require("node:util").promisify(execFile);

async function render(job) {
  if (job.kind === 'artifact') {
    try {
      if (typeof job.data !== 'string' || job.data.length>11200000) throw Error();
      const raw=Buffer.from(job.data,'base64');
      const result=await require('./artifact.cjs').convert(raw,job.zip===true);
      return {ticket:job.ticket,artifact:result.text,warnings:result.warnings};
    } catch (error) {
      const safe=/^(Choose an artifact|Invalid or oversized ZIP|Export a standalone|This artifact needs JavaScript|Artifact is too large|Too many layers)/;
      return {ticket:job.ticket,error:safe.test(error.message)?error.message.slice(0,160):
        'Could not read this artifact offline. Try a standalone HTML export with embedded assets.'};
    }
  }
  const id = job.id;
  if (typeof id !== "string" || !/^[a-z0-9_-]{1,96}$/.test(id)) throw Error("Invalid shader ID");
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "zeron-render-"));
  try {
    const args = [path.join(__dirname, "render.cjs"), "--quiet", "--id", id, "--out", dir,
      "--width", job.gif ? "480" : "960", "--height", job.gif ? "270" : "540"];
    for (const key of ["text","time","uniforms","preset"]) {
      if (job[key] != null && job[key] !== "") {
        const value = String(job[key]);
        if (value.length > 4096) throw Error("Option too long");
        args.push("--" + key + "=" + value);
      }
    }
    if (job.gif) args.push("--gif", "--duration", "1.6", "--fps", "12");
    await run(process.execPath, args, {timeout: 21000});
    const output = fs.readFileSync(path.join(dir, id + (job.gif ? ".gif" : ".png")));
    return {ticket:job.ticket, base64:output.toString("base64")};
  } finally {
    fs.rmSync(dir,{recursive:true,force:true});
  }
}

async function renderReply(job, renderer) {
  try {
    return await renderer(job);
  } catch (err) {
    const message = String(err.stderr || "Could not render this shader").slice(0,320);
    return {ticket:job.ticket,error:message};
  }
}

// Optional image generation. Only the person can turn it on, by configuring
// the provider (image-provider.cjs) on this machine; a missing or broken
// provider just means images are off. Prompts and provider details never reach
// a log, and failures carry only the provider's own fixed messages.
const IMAGE_KEYS = ["ticket", "kind", "prompt", "width", "height", "seed"];
const IMAGE_OFF = "Image generation is not set up";
const IMAGE_FAILED = "Could not generate this image";

function loadImageProvider() {
  try {
    const provider = require("./image-provider.cjs");
    if (typeof provider.available === "function" && typeof provider.generate === "function") return provider;
  } catch { /* not installed */ }
  return null;
}

function imagesOn(provider) {
  try { return !!provider && provider.available() === true; } catch { return false; }
}

function imageError(err, prompt) {
  if (!err || err.name !== "ImageProviderError" || typeof err.message !== "string") return IMAGE_FAILED;
  const message = err.message.replace(/[\u0000-\u001f\u007f]/g, " ").trim().slice(0, 200);
  if (!message) return IMAGE_FAILED;
  if (typeof prompt === "string" && prompt.trim().length >= 4 && message.includes(prompt.trim().slice(0, 32))) return IMAGE_FAILED;
  return message;
}

async function imageReply(job, provider) {
  const ticket = job.ticket;
  if (!imagesOn(provider)) return {ticket, error:IMAGE_OFF};
  const request = {};
  for (const key of IMAGE_KEYS) if (job[key] != null) request[key] = job[key];
  try {
    const out = await provider.generate(request);
    if (!out || typeof out.base64 !== "string" || out.base64 === "") return {ticket, error:IMAGE_FAILED};
    return {ticket, base64:out.base64};
  } catch (err) {
    return {ticket, error:imageError(err, job.prompt)};
  }
}

// The CLI answers each line we write with exactly one line, in order, so all
// writes go through one queue. That lets an image (up to ~90 s) run beside the
// polling loop, so shader renders keep flowing while it generates.
function exchanger(input, output) {
  const lines = readline.createInterface({input})[Symbol.asyncIterator]();
  let chain = Promise.resolve();
  return data => {
    const reply = chain.then(async () => {
      output.write(JSON.stringify(data) + "\n");
      const next = await lines.next();
      if (next.done) throw Error("The renderer bridge closed");
      return JSON.parse(next.value);
    });
    chain = reply.catch(() => {});
    return reply;
  };
}

async function loop(input, output, deps = {}) {
  const renderer = deps.render || render;
  const provider = deps.provider === undefined ? loadImageProvider() : deps.provider;
  const idleMs = deps.idleMs == null ? 650 : deps.idleMs;
  const exchange = exchanger(input, output);
  const live = deps.live || require("./live.cjs").createLive();
  let warmUntil = 0;
  const poll = () => imagesOn(provider) ? {images:true,live:true} : {live:true};
  let imaging = null;
  let baking = null;
  try {
  let job = await exchange(poll());
  for (;;) {
    if (typeof job.ticket === "string" && job.kind === "image") {
      if (imaging) {
        job = await exchange({ticket:job.ticket, error:"An image is generating. Try again shortly."});
        continue;
      }
      imaging = imageReply(job, provider)
        .then(reply => exchange(reply))
        .catch(() => {})
        .finally(() => { imaging = null; });
      job = await exchange(poll());
    } else if (typeof job.ticket === "string" && job.kind === "live") {
      const reply = await renderReply(job, live.frame);
      warmUntil = Date.now() + 350;
      const ready = await exchange({...reply,more:true});
      job = ready.kind === "live" ? ready : await exchange(poll());
    } else if (typeof job.ticket === "string") {
      // A PNG or GIF can occupy the exporter for seconds. The live
      // browser is independent, so keep serving the board during export.
      if (baking) {
        job = await exchange({ticket:job.ticket, error:"A shader is already rendering."});
        continue;
      }
      baking = renderReply(job, renderer)
        .then(reply => exchange(reply))
        .catch(() => {})
        .finally(() => { baking = null; });
      job = await exchange(poll());
    } else {
      if (job.idle) await new Promise(r => setTimeout(r, Date.now() < warmUntil ? 12 : idleMs));
      job = await exchange(poll());
    }
  }
  } finally { await live.close(); }
}

async function main() {
  const cli = spawn(process.env.ZERON_BIN || "zeron", ["plugin", "design-renderer"],
    {stdio:["pipe","pipe","inherit"]});
  cli.on("error", (e) => {console.error(e.message); process.exitCode = 1;});
  cli.on("exit", code => {if (code) process.exitCode = code;});
  try {
    await loop(cli.stdout, cli.stdin);
  } catch (e) {
    if (e.message !== "The renderer bridge closed") throw e;
  } finally {
    cli.stdin.end();
  }
  // Keep the CLI's exit code: wait (briefly) for it to finish closing.
  if (cli.exitCode === null && cli.signalCode === null) {
    await new Promise(r => { cli.once("close", r); setTimeout(r, 2000).unref(); });
  }
}

// Exit explicitly: an image still generating when the bridge closes is
// stopped by the provider's exit hook instead of keeping us alive.
if (require.main === module) {
  main().then(() => process.exit(process.exitCode || 0),
    e => {console.error(e.message); process.exit(1);});
}
module.exports = {render, imageReply, loop};
