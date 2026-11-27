// Downloads the bTerm program for this machine from the GitHub release that
// matches this package's version, checks its checksum and unpacks it into
// vendor/. Runs after `npm install`; bin/bterm.js runs it again if needed.
'use strict';

const crypto = require('crypto');
const fs = require('fs');
const https = require('https');
const os = require('os');
const path = require('path');
const { spawnSync } = require('child_process');

const VERSION = require('../package.json').version;
const WINDOWS = process.platform === 'win32';
const VENDOR = path.join(__dirname, '..', 'vendor');
const BINARY = path.join(VENDOR, WINDOWS ? 'bterm.exe' : 'bterm');
const STAMP = path.join(VENDOR, 'version');

function target() {
  const system = { darwin: 'apple-darwin', linux: 'unknown-linux-gnu', win32: 'pc-windows-msvc' }[process.platform];
  const cpu = { arm64: 'aarch64', x64: 'x86_64' }[process.arch];
  if (!system || !cpu) {
    throw new Error(`bTerm has no download for ${process.platform} ${process.arch} (macOS, Linux and Windows, arm64 and x64 only)`);
  }
  return `${cpu}-${system}`;
}

function fetch(url, redirects = 5) {
  return new Promise((resolve, reject) => {
    https
      .get(url, { headers: { 'User-Agent': 'bterm-npm-installer' } }, (res) => {
        if (res.statusCode >= 300 && res.statusCode < 400 && res.headers.location) {
          res.resume();
          if (redirects === 0) return reject(new Error(`too many redirects for ${url}`));
          return resolve(fetch(new URL(res.headers.location, url).toString(), redirects - 1));
        }
        if (res.statusCode !== 200) {
          res.resume();
          return reject(new Error(`${url}: HTTP ${res.statusCode}`));
        }
        const chunks = [];
        res.on('data', (c) => chunks.push(c));
        res.on('end', () => resolve(Buffer.concat(chunks)));
        res.on('error', reject);
      })
      .on('error', reject);
  });
}

function installed() {
  try {
    return fs.readFileSync(STAMP, 'utf8').trim() === VERSION && fs.statSync(BINARY).isFile();
  } catch {
    return false;
  }
}

async function install() {
  if (installed()) return BINARY;
  const name = `bterm-${VERSION}-${target()}`;
  const ext = WINDOWS ? 'zip' : 'tar.gz';
  const base = process.env.BTERM_DOWNLOAD_BASE || `https://github.com/Amonc/bterm/releases/download/v${VERSION}`;
  const [archive, sums] = await Promise.all([fetch(`${base}/${name}.${ext}`), fetch(`${base}/${name}.${ext}.sha256`)]);
  const want = sums.toString('utf8').trim().split(/\s+/)[0];
  const got = crypto.createHash('sha256').update(archive).digest('hex');
  if (want !== got) throw new Error(`checksum mismatch for ${name}.${ext} (expected ${want}, got ${got})`);

  const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'bterm-'));
  try {
    const tarball = path.join(tmp, `bterm.${ext}`);
    fs.writeFileSync(tarball, archive);
    // Windows 10 and newer ship a tar that also reads zip files.
    const r = spawnSync('tar', [WINDOWS ? '-xf' : '-xzf', tarball, '-C', tmp], { stdio: 'inherit' });
    if (r.status !== 0) throw new Error('could not unpack the download (is `tar` installed?)');
    fs.mkdirSync(VENDOR, { recursive: true });
    fs.copyFileSync(path.join(tmp, name, path.basename(BINARY)), BINARY);
    fs.chmodSync(BINARY, 0o755);
    fs.writeFileSync(STAMP, VERSION + '\n');
  } finally {
    fs.rmSync(tmp, { recursive: true, force: true });
  }
  return BINARY;
}

module.exports = { install, BINARY };

if (require.main === module) {
  install().then(
    () => console.log('bTerm installed. Next: run `bterm font install`, then restart your terminal app. To have it in every new terminal: `bterm autostart on`.'),
    (err) => {
      // Do not fail `npm install`; the `bterm` command retries the download.
      console.warn(`bTerm: download failed (${err.message}). It will be retried when you first run \`bterm\`.`);
    }
  );
}
