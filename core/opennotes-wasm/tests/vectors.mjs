// Runs spec/test-vectors against the WebAssembly build (the API the web client uses).
// Usage: core/opennotes-wasm/test.sh
import { readdirSync, readFileSync } from 'node:fs';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';
import assert from 'node:assert/strict';

const here = dirname(fileURLToPath(import.meta.url));
const core = createRequire(import.meta.url)(process.argv[2]);
const vectorsDir = join(here, '../../../spec/test-vectors');
const load = (dir) => readdirSync(join(vectorsDir, dir)).filter((f) => f.endsWith('.json')).sort()
  .map((f) => [f, JSON.parse(readFileSync(join(vectorsDir, dir, f), 'utf8'))]);
const hex = (s) => Uint8Array.from(s.match(/../g) ?? [], (b) => parseInt(b, 16));
let checks = 0;

for (const [name, v] of load('document')) {
  const doc = core.decodeDocument(JSON.stringify(v.input));
  const info = core.documentInfo(doc, 200);
  const actual = {
    encoded: JSON.parse(core.encodeDocument(doc)),
    title: info.title,
    plainText: info.plainText,
    preview: info.preview,
    tags: [...info.tags].sort(),
    mentions: [...info.mentions].sort(),
    checklist: { done: info.checklistDone, total: info.checklistTotal },
    numbering: core.listNumbers(doc),
    hidden: core.hiddenByCollapse(doc),
    markdown: core.exportMarkdown(doc),
    attachmentIds: info.attachmentIds,
  };
  for (const [key, expected] of Object.entries(v.expected)) {
    assert.deepStrictEqual(actual[key], expected, `${name}: ${key}`);
    checks++;
  }
}

for (const [name, file] of load('links')) {
  for (const c of file.cases ?? []) {
    assert.deepStrictEqual(core.detectLinks(c.text), c.links, `${name}: ${c.text}`);
    checks++;
  }
  for (const c of file.urls ?? []) {
    assert.equal(core.cleanUrl(c.url), c.cleaned, `${name}: ${c.url}`);
    checks++;
  }
  for (const c of file.texts ?? []) {
    assert.equal(core.cleanLinksInText(c.text), c.cleanedText, `${name}: ${c.text}`);
    checks++;
  }
}

for (const [, file] of load('crypto')) {
  for (const c of file.cases) {
    if (c.blob) {
      assert.deepStrictEqual(core.decrypt(hex(c.key), hex(c.blob)), hex(c.plaintext), c.name);
    } else {
      assert.deepStrictEqual(core.unwrapKeyWithPassword(c.key, c.password), hex(c.dataKey), c.name);
    }
    checks++;
  }
}

// Encrypted backup round trip entirely in the browser API.
const dataKey = core.generateDataKey();
const wrapped = core.wrapKeyWithPassword(dataKey, 'pw', 1000);
const note = { id: 'n1', document: core.documentFromPlainText('Hello\nweb'), createdAt: 1, updatedAt: 2 };
const contents = {
  manifest: { format: 'open-notes-backup', version: 1, exportedAt: 3, noteCount: 1, app: 'open-notes-web' },
  notes: [note],
  attachments: [{ id: 'a1', noteId: 'n1', mimeType: 'text/plain', fileName: 'a.txt', byteSize: 3, sha256: '00', createdAt: 1 }],
};
const zip = core.writeBackupArchive(contents, new Map([['a1', new Uint8Array([1, 2, 3])]]));
const sealed = core.sealBackup(zip, dataKey, wrapped);
assert.ok(core.isEncryptedBackup(sealed));
assert.throws(() => core.openBackup(sealed, 'wrong'), /WrongKeyOrCorrupted/);
const read = core.readBackupArchive(core.openBackup(sealed, 'pw'), 'open-notes-backup');
assert.equal(read.contents.notes[0].document.blocks[1].content.text, 'web');
assert.deepStrictEqual(read.blobs.get('a1'), new Uint8Array([1, 2, 3]));
assert.ok(core.smartFilterMatches({ tags: ['x'] }, { tags: ['x'], createdAt: 0, updatedAt: 0 }, 0));
assert.deepStrictEqual(core.folderPath('c', [{ id: 'a' }, { id: 'b', parentId: 'a' }, { id: 'c', parentId: 'b' }]), ['a', 'b', 'c']);
checks += 6;

console.log(`wasm: ${checks} checks passed`);
