// Checks tools\cover-server\worker.mjs, the small server that keeps covers for Discord, against a fake KV store.
//   node tests\test-cover-server.js
'use strict';
const path = require('path');
const { pathToFileURL } = require('url');
const { createHash } = require('crypto');

let pass = 0, fail = 0;
const check = (name, ok, extra) => { if (ok) pass++; else fail++; console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok || extra === undefined ? '' : '  ' + JSON.stringify(extra)}`); };

function fakeKv() {
  const map = new Map();
  return {
    map, puts: 0,
    async get(key, type) {
      if (!map.has(key)) return null;
      if (type !== 'arrayBuffer') throw new Error('expected arrayBuffer reads, got ' + type);
      const b = map.get(key);
      return b.buffer.slice(b.byteOffset, b.byteOffset + b.byteLength);
    },
    async put(key, value) { this.puts++; map.set(key, Buffer.from(value)); },
  };
}

const PREFIX = '/k3y-pr3fix';
const KEY = 'secret-upload-key';
const jpeg = Buffer.concat([Buffer.from([0xff, 0xd8, 0xff, 0xe0]), Buffer.from('a tiny picture')]);
const name = b => createHash('sha256').update(b).digest('hex') + '.jpg';
const at = p => 'https://covers.test' + p;

(async () => {
  const { default: worker } = await import(pathToFileURL(path.join(__dirname, '..', 'tools', 'cover-server', 'worker.mjs')).href);
  const env = { COVERS: fakeKv(), UPLOAD_KEY: KEY, PREFIX };
  const call = (method, p, { auth, body, e = env } = {}) => {
    const headers = {};
    if (auth !== undefined) headers.Authorization = auth;
    return worker.fetch(new Request(at(p), { method, headers, body }), e);
  };
  const good = `${PREFIX}/${name(jpeg)}`;

  let r = await call('GET', good);
  check('a picture not stored yet is 404', r.status === 404, r.status);
  r = await call('PUT', good, { body: jpeg });
  check('an upload without a key is 401', r.status === 401, r.status);
  r = await call('PUT', good, { body: jpeg, auth: 'Bearer wrong' });
  check('an upload with the wrong key is 401', r.status === 401, r.status);
  check('nothing stored after refused uploads', env.COVERS.puts === 0, env.COVERS.puts);

  r = await call('PUT', good, { body: jpeg, auth: 'Bearer ' + KEY });
  check('a good upload is 201', r.status === 201, r.status);
  r = await call('GET', good);
  const got = Buffer.from(await r.arrayBuffer());
  check('the stored picture comes back', r.status === 200 && got.equals(jpeg), r.status);
  check('as a JPEG', r.headers.get('content-type') === 'image/jpeg', r.headers.get('content-type'));
  check('cached for good', r.headers.get('cache-control') === 'public, max-age=31536000, immutable', r.headers.get('cache-control'));
  check('kept out of search engines', r.headers.get('x-robots-tag') === 'noindex, nofollow', r.headers.get('x-robots-tag'));
  check('never sniffed as anything else', r.headers.get('x-content-type-options') === 'nosniff');

  r = await call('PUT', good, { body: jpeg, auth: 'Bearer ' + KEY });
  check('the same picture again is 200', r.status === 200, r.status);
  check('and is not written again', env.COVERS.puts === 1, env.COVERS.puts);

  const other = Buffer.concat([jpeg, Buffer.from('x')]);
  r = await call('PUT', `${PREFIX}/${name(jpeg)}`, { body: other, auth: 'Bearer ' + KEY });
  check('a name that is not the picture\'s hash is 400', r.status === 400, r.status);
  const png = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  r = await call('PUT', `${PREFIX}/${name(png)}`, { body: png, auth: 'Bearer ' + KEY });
  check('a picture that is not a JPEG is 415', r.status === 415, r.status);
  const big = Buffer.concat([Buffer.from([0xff, 0xd8, 0xff]), Buffer.alloc(1024 * 1024 - 2)]);
  r = await call('PUT', `${PREFIX}/${name(big)}`, { body: big, auth: 'Bearer ' + KEY });
  check('a picture over 1 MiB is 413', r.status === 413, r.status);

  // A chunked transfer has no declared length. Stop reading when the next byte crosses the boundary.
  let cancelled = false, pulls = 0;
  const stream = new ReadableStream({
    pull(controller) {
      if (pulls++ === 0) controller.enqueue(big.subarray(0, 1024 * 1024));
      else if (pulls === 2) controller.enqueue(big.subarray(1024 * 1024));
      else controller.close();
    },
    cancel() { cancelled = true; },
  }, { highWaterMark: 0 });
  const chunked = new Request(at(good), { method: 'PUT', headers: { Authorization: 'Bearer ' + KEY }, body: stream, duplex: 'half' });
  r = await worker.fetch(chunked, env);
  check('a chunked upload stops at the byte limit', r.status === 413 && cancelled && pulls === 2);
  const exact = big.subarray(0, 1024 * 1024);
  r = await call('PUT', '' + PREFIX + '/' + name(exact), { body: exact, auth: 'Bearer ' + KEY, e: { ...env, COVERS: fakeKv() } });
  check('a picture exactly at the limit is accepted', r.status === 201);

  r = await call('GET', `${PREFIX}/`);
  check('no listing', r.status === 404, r.status);
  r = await call('GET', `/other/${name(jpeg)}`);
  check('nothing outside the prefix', r.status === 404, r.status);
  r = await call('GET', `${PREFIX}/${name(jpeg).toUpperCase()}`);
  check('names are lower-case hex only', r.status === 404, r.status);
  r = await call('HEAD', good);
  const headBody = Buffer.from(await r.arrayBuffer());
  check('HEAD answers without a body', r.status === 200 && headBody.length === 0, [r.status, headBody.length]);
  r = await call('DELETE', good, { auth: 'Bearer ' + KEY });
  check('nothing can be deleted', r.status === 404 && env.COVERS.map.size === 1, r.status);

  const locked = { COVERS: fakeKv(), UPLOAD_KEY: '', PREFIX };
  r = await call('PUT', good, { body: jpeg, auth: 'Bearer ', e: locked });
  check('without a key set, every upload is refused', r.status === 401 && locked.COVERS.puts === 0, r.status);

  const bare = { COVERS: fakeKv(), UPLOAD_KEY: KEY };
  r = await call('PUT', `/${name(jpeg)}`, { body: jpeg, auth: 'Bearer ' + KEY, e: bare });
  check('without a prefix, pictures sit at the top', r.status === 201, r.status);

  console.log(`${pass} passed, ${fail} failed`);
  process.exit(fail ? 1 : 0);
})().catch(e => { console.error(e); console.log(`${pass} passed, ${fail + 1} failed`); process.exit(1); });
