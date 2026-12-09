// node --test tool/updater-manifest.test.mjs
//
// The manifest of the updater and its checks, with a key made in memory for
// the test only (never written): signatures in the layout of minisign, as
// `tauri signer sign` writes them, prehashed or not.

import assert from "node:assert/strict";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import test from "node:test";

import {
  PLATFORMS,
  changelogSection,
  manifest,
  manifestProblems,
  readPublicKey,
  signatureMatches,
} from "./updater-manifest.mjs";

const keyId = Buffer.from("0123456789abcdef", "hex");
const { publicKey: pub, privateKey } = generateKeyPairSync("ed25519");
const rawPublic = pub.export({ format: "der", type: "spki" }).subarray(-32);
const b64 = (text) => Buffer.from(text).toString("base64");

const PUBLIC_KEY = b64(
  `untrusted comment: minisign public key: 0123456789ABCDEF\n${Buffer.concat([
    Buffer.from("Ed"),
    keyId,
    rawPublic,
  ]).toString("base64")}\n`,
);

function signed(data, { prehashed = true, key = privateKey, id = keyId } = {}) {
  const message = prehashed
    ? createHash("blake2b512").update(data).digest()
    : data;
  const signature = sign(null, message, key);
  const trusted = "timestamp:1765400000\tfile:Astro-Sync";
  const global = sign(
    null,
    Buffer.concat([signature, Buffer.from(trusted)]),
    key,
  );
  return b64(
    [
      "untrusted comment: signature from tauri secret key",
      Buffer.concat([
        Buffer.from(prehashed ? "ED" : "Ed"),
        id,
        signature,
      ]).toString("base64"),
      `trusted comment: ${trusted}`,
      global.toString("base64"),
      "",
    ].join("\n"),
  );
}

const BASE = "https://github.com/Sqound/astro-sync/releases/download/v1.3.2";
const files = Object.fromEntries(
  Object.values(PLATFORMS).map((name) => {
    const data = Buffer.from(`the bytes of ${name}`);
    return [name, { data, signature: signed(data) }];
  }),
);

test("the public key reads, and a signature matches its file only", () => {
  assert.equal(
    readPublicKey(PUBLIC_KEY).keyId.toString("hex"),
    "0123456789abcdef",
  );
  const data = Buffer.from("an installer");
  assert.ok(signatureMatches(PUBLIC_KEY, signed(data), data));
  assert.ok(
    signatureMatches(PUBLIC_KEY, signed(data, { prehashed: false }), data),
  );
  assert.ok(
    !signatureMatches(PUBLIC_KEY, signed(data), Buffer.from("another")),
  );
  const other = generateKeyPairSync("ed25519").privateKey;
  assert.ok(!signatureMatches(PUBLIC_KEY, signed(data, { key: other }), data));
  assert.ok(
    !signatureMatches(PUBLIC_KEY, signed(data, { id: Buffer.alloc(8) }), data),
  );
  assert.throws(() => readPublicKey(""), /not a minisign public key/);
});

test("the manifest names each file of the release without a version", () => {
  const json = manifest({
    publicKey: PUBLIC_KEY,
    version: "1.3.2",
    baseUrl: BASE,
    notes: "- A fix.",
    date: "2026-12-10T08:00:00.000Z",
    files,
  });
  assert.deepEqual(Object.keys(json.platforms).sort(), [
    "darwin-aarch64",
    "darwin-x86_64",
    "linux-x86_64",
    "windows-x86_64",
  ]);
  assert.equal(
    json.platforms["darwin-aarch64"].url,
    `${BASE}/Astro-Sync_macos_arm64.app.tar.gz`,
  );
  assert.equal(
    json.platforms["windows-x86_64"].url,
    `${BASE}/Astro-Sync_windows_x64-setup.exe`,
  );
  assert.equal(
    json.platforms["linux-x86_64"].url,
    `${BASE}/Astro-Sync_linux_x64.AppImage`,
  );
  assert.deepEqual(
    manifestProblems({
      json,
      publicKey: PUBLIC_KEY,
      version: "1.3.2",
      baseUrl: BASE,
      files,
    }),
    [],
  );
});

test("a wrong signature, version or address is reported; a stale .sig stops the manifest", () => {
  const stale = {
    ...files,
    "Astro-Sync_windows_x64-setup.exe": {
      // The installer signed again by SignPath after the updater's signature.
      data: Buffer.from("the bytes once signed by SignPath"),
      signature: files["Astro-Sync_windows_x64-setup.exe"].signature,
    },
  };
  assert.throws(
    () =>
      manifest({
        publicKey: PUBLIC_KEY,
        version: "1.3.2",
        baseUrl: BASE,
        notes: "x",
        date: "2026-12-10T08:00:00Z",
        files: stale,
      }),
    /signature of Astro-Sync_windows_x64-setup\.exe does not match/,
  );
  const json = manifest({
    publicKey: PUBLIC_KEY,
    version: "1.3.2",
    baseUrl: BASE,
    notes: "x",
    date: "2026-12-10T08:00:00Z",
    files,
  });
  json.platforms["linux-x86_64"].url =
    `${BASE}/Astro-Sync_1.3.2_amd64.AppImage`;
  const problems = manifestProblems({
    json,
    publicKey: PUBLIC_KEY,
    version: "1.3.3",
    baseUrl: BASE,
    files: stale,
  });
  assert.ok(
    problems.some((p) => p.startsWith("version 1.3.2, not 1.3.3")),
    problems.join("\n"),
  );
  assert.ok(
    problems.some((p) => p.startsWith("linux-x86_64: https://")),
    problems.join("\n"),
  );
  assert.ok(
    problems.some(
      (p) =>
        p ===
        "windows-x86_64: the signature does not match Astro-Sync_windows_x64-setup.exe",
    ),
    problems.join("\n"),
  );
});

test("the notes are the version's section of the changelog", () => {
  const changelog = `# Changelog\n\n## Unreleased\n\n- Next.\n\n## 1.3.2 (2026-12-10)\n\n- Astro Sync announces its new versions.\n  And installs them.\n\n## 1.3.1 (2026-12-09)\n\n- Older.\n`;
  assert.equal(
    changelogSection(changelog, "1.3.2"),
    "- Astro Sync announces its new versions.\n  And installs them.",
  );
  assert.equal(changelogSection(changelog, "1.3.1"), "- Older.");
  assert.equal(changelogSection(changelog, "1.3"), null);
  assert.equal(changelogSection(changelog, "1.4.0"), null);
});
