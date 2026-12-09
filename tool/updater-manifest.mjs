#!/usr/bin/env node
// The `latest.json` of a release, which the application reads to announce a
// new version and install it (`app/src-tauri/src/updater.rs`), and its
// checks. Run by the release workflow, and by the maintainer before a draft is
// published:
//
//   node tool/updater-manifest.mjs key <tauri.conf.json>
//       The public key of the updater is set and reads as a minisign key.
//
//   node tool/updater-manifest.mjs write --config <tauri.conf.json>
//       --version 1.3.2 --base-url <…/releases/download/v1.3.2>
//       --changelog CHANGELOG.md --dir dist [--date <RFC 3339>]
//       Writes `<dir>/latest.json`: the version, its section of the changelog
//       as notes, and for each system the address of its file and its
//       signature (`<file>.sig`), checked against the public key first.
//
//   node tool/updater-manifest.mjs verify --config <tauri.conf.json>
//       --version 1.3.2 --base-url <…> --dir <folder> [--manifest <file>]
//       Reads a `latest.json` (by default `<dir>/latest.json`): its version,
//       the address of each system's file, and each signature against the
//       public key and the file in `<dir>`.
//
// The files keep the names of the release, without a version. A signature is
// checked here with Node's own Ed25519 and BLAKE2b, as the application's
// updater checks it (minisign, prehashed or not): nothing is downloaded.

import { createHash, createPublicKey, verify } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

/** The systems of `latest.json` and the file of the release each installs. */
export const PLATFORMS = {
  "darwin-aarch64": "Astro-Sync_macos_arm64.app.tar.gz",
  "darwin-x86_64": "Astro-Sync_macos_x64.app.tar.gz",
  "windows-x86_64": "Astro-Sync_windows_x64-setup.exe",
  "linux-x86_64": "Astro-Sync_linux_x64.AppImage",
};

/** The public key of `tauri.conf.json` (`plugins.updater.pubkey`). */
export function configuredKey(configPath) {
  const config = JSON.parse(readFileSync(configPath, "utf8"));
  return String(config?.plugins?.updater?.pubkey ?? "").trim();
}

function lines(base64) {
  return Buffer.from(base64.trim(), "base64")
    .toString("utf8")
    .split(/\r?\n/)
    .filter((line) => line.length > 0);
}

/** A minisign public key, as `tauri signer generate` writes it (base64 of
 * the whole `.pub` file): its key number and its Ed25519 key. */
export function readPublicKey(base64) {
  const [comment, body] = lines(base64);
  if (!comment?.startsWith("untrusted comment:") || !body)
    throw new Error("not a minisign public key");
  const raw = Buffer.from(body, "base64");
  if (raw.length !== 42 || raw.subarray(0, 2).toString("latin1") !== "Ed")
    throw new Error("not an Ed25519 minisign public key");
  return { keyId: raw.subarray(2, 10), key: raw.subarray(10, 42) };
}

function ed25519(key) {
  // The DER prefix of a raw Ed25519 public key (RFC 8410).
  const der = Buffer.concat([
    Buffer.from("302a300506032b6570032100", "hex"),
    key,
  ]);
  return createPublicKey({ key: der, format: "der", type: "spki" });
}

/** Whether `signatureBase64` (the content of a `.sig`) signs `data` with the
 * minisign key `publicKeyBase64`: the signature and its trusted comment. */
export function signatureMatches(publicKeyBase64, signatureBase64, data) {
  const { keyId, key } = readPublicKey(publicKeyBase64);
  const [untrusted, body, trusted, global] = lines(signatureBase64);
  if (!untrusted?.startsWith("untrusted comment:") || !body) return false;
  const raw = Buffer.from(body, "base64");
  if (raw.length !== 74) return false;
  const algorithm = raw.subarray(0, 2).toString("latin1");
  if (!raw.subarray(2, 10).equals(keyId)) return false;
  const signature = raw.subarray(10, 74);
  const signed =
    algorithm === "ED"
      ? createHash("blake2b512").update(data).digest()
      : algorithm === "Ed"
        ? data
        : null;
  const publicKey = ed25519(key);
  if (signed === null || !verify(null, signed, publicKey, signature))
    return false;
  // The trusted comment is signed with the signature.
  const prefix = "trusted comment: ";
  if (!trusted?.startsWith(prefix) || !global) return false;
  return verify(
    null,
    Buffer.concat([signature, Buffer.from(trusted.slice(prefix.length))]),
    publicKey,
    Buffer.from(global, "base64"),
  );
}

/** The section of `version` in the changelog (`## 1.3.2 (2026-12-10)`), its
 * heading left out. */
export function changelogSection(changelog, version) {
  const heading = new RegExp(
    `^## ${version.replace(/[.]/g, "\\.")}(?:\\s|$)`,
    "m",
  );
  const start = changelog.search(heading);
  if (start < 0) return null;
  const body = changelog.slice(changelog.indexOf("\n", start) + 1);
  const end = body.search(/^## /m);
  return (end < 0 ? body : body.slice(0, end)).trim();
}

/** The manifest of a release. */
export function manifest({ publicKey, version, baseUrl, notes, date, files }) {
  readPublicKey(publicKey);
  const platforms = {};
  for (const [platform, name] of Object.entries(PLATFORMS)) {
    const file = files[name];
    if (!file) throw new Error(`missing: ${name}`);
    const signature = file.signature.trim();
    if (!signatureMatches(publicKey, signature, file.data))
      throw new Error(`the signature of ${name} does not match the public key`);
    platforms[platform] = {
      signature,
      url: `${baseUrl.replace(/\/$/, "")}/${name}`,
    };
  }
  return { version, notes, pub_date: date, platforms };
}

/** What is wrong with a manifest, or nothing. */
export function manifestProblems({ json, publicKey, version, baseUrl, files }) {
  const problems = [];
  if (json.version !== version)
    problems.push(`version ${json.version}, not ${version}`);
  if (typeof json.notes !== "string" || !json.notes.trim())
    problems.push("no notes");
  if (Number.isNaN(Date.parse(json.pub_date ?? "")))
    problems.push("no date of publication");
  const listed = Object.keys(json.platforms ?? {}).sort();
  const expected = Object.keys(PLATFORMS).sort();
  if (listed.join() !== expected.join())
    problems.push(`platforms ${listed.join(", ")}, not ${expected.join(", ")}`);
  for (const [platform, name] of Object.entries(PLATFORMS)) {
    const entry = json.platforms?.[platform];
    if (!entry) continue;
    const url = `${baseUrl.replace(/\/$/, "")}/${name}`;
    if (entry.url !== url)
      problems.push(`${platform}: ${entry.url}, not ${url}`);
    const file = files[name];
    if (!file) {
      problems.push(`${platform}: ${name} is not here`);
      continue;
    }
    if (!signatureMatches(publicKey, entry.signature ?? "", file.data))
      problems.push(`${platform}: the signature does not match ${name}`);
    if (file.signature && file.signature.trim() !== entry.signature)
      problems.push(`${platform}: the signature is not the one of ${name}.sig`);
  }
  return problems;
}

function option(argv, name) {
  const index = argv.indexOf(`--${name}`);
  return index >= 0 ? argv[index + 1] : undefined;
}

function required(argv, name) {
  const value = option(argv, name);
  if (!value) throw new Error(`--${name} is required`);
  return value;
}

function filesIn(dir, withSignature) {
  const files = {};
  for (const name of Object.values(PLATFORMS)) {
    let data;
    try {
      data = readFileSync(join(dir, name));
    } catch {
      continue;
    }
    let signature = null;
    try {
      signature = readFileSync(join(dir, `${name}.sig`), "utf8");
    } catch {
      if (withSignature) throw new Error(`missing: ${name}.sig`);
    }
    files[name] = { data, signature };
  }
  return files;
}

function main(argv) {
  const [command] = argv;
  if (command === "key") {
    const key = configuredKey(argv[1]);
    if (!key)
      throw new Error(
        "plugins.updater.pubkey is empty in tauri.conf.json: paste the public key of the updater there",
      );
    readPublicKey(key);
    console.log("The public key of the updater is set.");
    return;
  }
  const publicKey = configuredKey(required(argv, "config"));
  const version = required(argv, "version");
  const baseUrl = required(argv, "base-url");
  const dir = required(argv, "dir");
  if (command === "write") {
    const notes = changelogSection(
      readFileSync(required(argv, "changelog"), "utf8"),
      version,
    );
    if (!notes)
      throw new Error(`no section « ## ${version} » in the changelog`);
    const json = manifest({
      publicKey,
      version,
      baseUrl,
      notes,
      date: option(argv, "date") ?? new Date().toISOString(),
      files: filesIn(dir, true),
    });
    writeFileSync(
      join(dir, "latest.json"),
      `${JSON.stringify(json, null, 2)}\n`,
    );
    console.log(JSON.stringify(json, null, 2));
    return;
  }
  if (command === "verify") {
    const json = JSON.parse(
      readFileSync(
        option(argv, "manifest") ?? join(dir, "latest.json"),
        "utf8",
      ),
    );
    const problems = manifestProblems({
      json,
      publicKey,
      version,
      baseUrl,
      files: filesIn(dir, false),
    });
    if (problems.length) throw new Error(problems.join("\n"));
    console.log(
      `latest.json ${version}: ${Object.keys(PLATFORMS).length} platforms, addresses and signatures checked.`,
    );
    return;
  }
  throw new Error("usage: updater-manifest.mjs key|write|verify …");
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(`updater-manifest: ${error.message}`);
    process.exit(1);
  }
}
