const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const crypto = require('node:crypto');
const { verifySha256 } = require('../lib/runner');

function makeTempAsset(content = 'hello-binary') {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'ag-npm-sha-'));
  const file = path.join(dir, 'asset.zip');
  fs.writeFileSync(file, content);
  const sha = crypto.createHash('sha256').update(content).digest('hex');
  return { dir, file, sha };
}

test('verifySha256 accepts matching digest', async () => {
  const { dir, file, sha } = makeTempAsset();
  await verifySha256(file, 'https://example.invalid/a.sha256', async () => `${sha}  asset.zip\n`);
  assert.equal(fs.existsSync(file), true);
  fs.rmSync(dir, { recursive: true, force: true });
});

test('verifySha256 rejects mismatch, missing, and malformed checksums and deletes file', async () => {
  const prev = process.env.AGENT_GUIDANCE_SKIP_CHECKSUM;
  delete process.env.AGENT_GUIDANCE_SKIP_CHECKSUM;
  try {
    for (const [label, payload] of [
      ['mismatch', '0'.repeat(64)],
      ['missing', null],
      ['malformed', 'not-a-sha'],
    ]) {
      const { dir, file } = makeTempAsset(`payload-${label}`);
      await assert.rejects(
        () => verifySha256(file, 'https://example.invalid/a.sha256', async () => payload),
        /SHA-256/
      );
      assert.equal(fs.existsSync(file), false, `${label} must unlink downloaded file`);
      fs.rmSync(dir, { recursive: true, force: true });
    }
  } finally {
    if (prev !== undefined) process.env.AGENT_GUIDANCE_SKIP_CHECKSUM = prev;
  }
});

test('verifySha256 allows missing checksum only when AGENT_GUIDANCE_SKIP_CHECKSUM=1', async () => {
  const prev = process.env.AGENT_GUIDANCE_SKIP_CHECKSUM;
  process.env.AGENT_GUIDANCE_SKIP_CHECKSUM = '1';
  const { dir, file } = makeTempAsset();
  try {
    await verifySha256(file, 'https://example.invalid/a.sha256', async () => null);
    assert.equal(fs.existsSync(file), true);
  } finally {
    if (prev === undefined) delete process.env.AGENT_GUIDANCE_SKIP_CHECKSUM;
    else process.env.AGENT_GUIDANCE_SKIP_CHECKSUM = prev;
    fs.rmSync(dir, { recursive: true, force: true });
  }
});
