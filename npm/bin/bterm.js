#!/usr/bin/env node
'use strict';

const { spawnSync } = require('child_process');
const { install } = require('../lib/install.js');

install().then(
  (binary) => {
    const r = spawnSync(binary, process.argv.slice(2), { stdio: 'inherit' });
    if (r.error) {
      console.error(`bterm: ${r.error.message}`);
      process.exit(126);
    }
    if (r.signal) process.kill(process.pid, r.signal);
    process.exit(r.status === null ? 1 : r.status);
  },
  (err) => {
    console.error(`bterm: ${err.message}`);
    process.exit(1);
  }
);
