// Tauri invokes this for every desktop build, including Windows builds.
import { createHash } from "node:crypto";
import { createReadStream, createWriteStream } from "node:fs";
import { mkdir, mkdtemp, rename, rm } from "node:fs/promises";
import { join } from "node:path";
import { pipeline } from "node:stream/promises";
import { fileURLToPath } from "node:url";

const revision = "5c38ec7c405ec4b44b94cc5a9bb96e735b38267a";
const model = "bge-small-en-v1.5";
const resources = fileURLToPath(new URL("../resources/", import.meta.url));
const destination = join(resources, "models", model);
const files = {
  "config.json": "094f8e891b932f2000c92cfc663bac4c62069f5d8af5b5278c4306aef3084750",
  "tokenizer.json": "d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66",
  "model.safetensors": "3c9f31665447c8911517620762200d2245a2518d6e7208acc78cd9db317e21ad",
};

async function digest(path) {
  const hash = createHash("sha256");
  try {
    for await (const chunk of createReadStream(path)) hash.update(chunk);
  } catch (error) {
    if (error.code === "ENOENT") return null;
    throw error;
  }
  return hash.digest("hex");
}

await mkdir(destination, { recursive: true });
// Stage next to the model directory, outside the resources included in the app.
const staging = await mkdtemp(join(resources, ".model-download-"));
try {
  for (const [name, expected] of Object.entries(files)) {
    const path = join(destination, name);
    if (await digest(path) === expected) continue;
    console.log(`Fetching ${model}/${name}`);
    const response = await fetch(`https://huggingface.co/BAAI/${model}/resolve/${revision}/${name}`);
    if (!response.ok) throw new Error(`Downloading ${name} returned HTTP ${response.status}`);
    const temporary = join(staging, name);
    await pipeline(response.body, createWriteStream(temporary));
    if (await digest(temporary) !== expected) throw new Error(`Checksum mismatch for ${name}`);
    await rename(temporary, path);
  }
} finally {
  await rm(staging, { recursive: true, force: true });
}
