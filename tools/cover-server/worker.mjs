// A small server that keeps your songs' covers on the web, so Discord can show them (it only shows pictures that are
// online). String uploads each cover once, as a JPEG named by its SHA-256, with a key only it knows; anyone with a
// picture's address can see that one picture, and nothing is ever listed. See README.md in this folder.
//
// Settings (Cloudflare Worker): COVERS, a KV namespace; UPLOAD_KEY, a secret; PREFIX, an optional path like
// "/a-long-random-string" that the pictures sit under.

const LIMIT = 1024 * 1024;
const NAME = /^[0-9a-f]{64}\.jpg$/;

const nothing = () => new Response(null, { status: 404 });

export default {
  async fetch(request, env) {
    const prefix = (env.PREFIX || '').replace(/\/+$/, '');
    const path = new URL(request.url).pathname;
    if (!path.startsWith(prefix + '/')) return nothing();
    const name = path.slice(prefix.length + 1);
    if (!NAME.test(name)) return nothing();

    if (request.method === 'GET' || request.method === 'HEAD') {
      const picture = await env.COVERS.get(name, 'arrayBuffer');
      if (!picture) return nothing();
      return new Response(request.method === 'HEAD' ? null : picture, {
        headers: {
          'Content-Type': 'image/jpeg',
          'Content-Length': String(picture.byteLength),
          'Cache-Control': 'public, max-age=31536000, immutable',
          'X-Robots-Tag': 'noindex, nofollow',
          'X-Content-Type-Options': 'nosniff',
        },
      });
    }

    if (request.method !== 'PUT') return nothing();
    if (!(await allowed(request.headers.get('Authorization') || '', env.UPLOAD_KEY || ''))) {
      return new Response(null, { status: 401 });
    }
    const declared = Number(request.headers.get('Content-Length') || 0);
    if (declared > LIMIT) return new Response(null, { status: 413 });
    const body = await readPicture(request.body);
    if (!body) return new Response(null, { status: 413 });
    if (body.length < 3 || body[0] !== 0xff || body[1] !== 0xd8 || body[2] !== 0xff) {
      return new Response(null, { status: 415 });
    }
    if ((await sha256(body)) + '.jpg' !== name) return new Response(null, { status: 400 });
    if (await env.COVERS.get(name, 'arrayBuffer')) return new Response(null, { status: 200 });
    await env.COVERS.put(name, body);
    return new Response(null, { status: 201 });
  },
};

// Enforce the limit while reading, including uploads without a declared length.
async function readPicture(stream) {
  if (!stream) return new Uint8Array();
  const reader = stream.getReader();
  let picture = new Uint8Array(0);
  let size = 0;
  try {
    for (;;) {
      const { value, done } = await reader.read();
      if (done) break;
      const end = size + value.byteLength;
      if (end > LIMIT) {
        await reader.cancel();
        return null;
      }
      if (end > picture.byteLength) {
        const next = new Uint8Array(Math.min(LIMIT, Math.max(end, 4096, picture.byteLength * 2)));
        next.set(picture);
        picture = next;
      }
      picture.set(value, size);
      size = end;
    }
  } finally {
    reader.releaseLock();
  }
  return picture.subarray(0, size);
}

/** The upload key, compared in time that doesn't depend on where the two differ. No key set: nothing is allowed. */
async function allowed(header, key) {
  if (!key) return false;
  const [a, b] = await Promise.all([sha256(new TextEncoder().encode(header)), sha256(new TextEncoder().encode('Bearer ' + key))]);
  let diff = 0;
  for (let i = 0; i < a.length; i++) diff |= a.charCodeAt(i) ^ b.charCodeAt(i);
  return diff === 0;
}

async function sha256(bytes) {
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  return Array.from(digest, b => b.toString(16).padStart(2, '0')).join('');
}
