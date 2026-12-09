import { Buffer } from "node:buffer";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import process from "node:process";
import { fileURLToPath } from "node:url";

const scriptDirectory = dirname(fileURLToPath(import.meta.url));
const defaultRepositoryRoot = resolve(scriptDirectory, "..");

export const SCRCPY_SERVER = Object.freeze(
  JSON.parse(
    readFileSync(
      join(defaultRepositoryRoot, "src-tauri", "scrcpy-server-distribution.json"),
      "utf8",
    ),
  ),
);

function sha256(bytes) {
  return createHash("sha256").update(bytes).digest("hex");
}

async function ensureVerifiedDownload(url, expectedSha256, cachePath) {
  if (existsSync(cachePath) && sha256(readFileSync(cachePath)) === expectedSha256) {
    return readFileSync(cachePath);
  }

  const response = await globalThis.fetch(url, {
    signal: globalThis.AbortSignal.timeout(30_000),
  });
  if (!response.ok) {
    throw new Error(`Unable to download ${url}: HTTP ${response.status} ${response.statusText}`);
  }
  const bytes = Buffer.from(await response.arrayBuffer());
  const actualSha256 = sha256(bytes);
  if (actualSha256 !== expectedSha256) {
    throw new Error(
      `Checksum mismatch for ${url}: expected ${expectedSha256}, found ${actualSha256}`,
    );
  }
  mkdirSync(dirname(cachePath), { recursive: true });
  writeFileSync(cachePath, bytes);
  return bytes;
}

export async function prepareScrcpyServer(repositoryRoot) {
  const generatedRoot = join(repositoryRoot, "src-tauri", "generated");
  const resourceDirectory = join(generatedRoot, "scrcpy");
  const cacheDirectory = join(generatedRoot, "cache");
  const server = await ensureVerifiedDownload(
    SCRCPY_SERVER.packageUrl,
    SCRCPY_SERVER.sha256,
    join(cacheDirectory, `scrcpy-server-v${SCRCPY_SERVER.version}`),
  );
  const license = await ensureVerifiedDownload(
    SCRCPY_SERVER.licenseUrl,
    SCRCPY_SERVER.licenseSha256,
    join(cacheDirectory, `scrcpy-v${SCRCPY_SERVER.version}-LICENSE`),
  );

  rmSync(resourceDirectory, { recursive: true, force: true });
  mkdirSync(resourceDirectory, { recursive: true });
  writeFileSync(join(resourceDirectory, "scrcpy-server"), server);
  writeFileSync(join(resourceDirectory, "LICENSE"), license);
  writeFileSync(
    join(resourceDirectory, "PROVENANCE.json"),
    `${JSON.stringify({ component: "scrcpy-server", ...SCRCPY_SERVER }, null, 2)}\n`,
  );
  return resourceDirectory;
}

const isMainModule = process.argv[1]
  ? fileURLToPath(import.meta.url) === resolve(process.argv[1])
  : false;

if (isMainModule) {
  prepareScrcpyServer(defaultRepositoryRoot)
    .then((resourceDirectory) => {
      process.stdout.write(
        `Prepared scrcpy-server ${SCRCPY_SERVER.version} resources: ${resourceDirectory}\n`,
      );
    })
    .catch((error) => {
      const message = error instanceof Error ? error.message : String(error);
      process.stderr.write(`scrcpy-server preparation failed: ${message}\n`);
      process.exitCode = 1;
    });
}
