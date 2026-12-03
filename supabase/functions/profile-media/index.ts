import { createClient } from "npm:@supabase/supabase-js@2.98.0";
import jpeg from "npm:jpeg-js@0.4.4";

const url = Deno.env.get("SUPABASE_URL")!;
const clientKey = Deno.env.get("SUPABASE_ANON_KEY")!;
const serviceKey = Deno.env.get("SUPABASE_SERVICE_ROLE_KEY")!;
const options = { auth: { persistSession: false, autoRefreshToken: false } };
const admin = createClient(url, serviceKey, options);
const bucket = admin.storage.from("string-avatars");
const maxBytes = 65536;
const identifier = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

class Refusal extends Error {
  constructor(readonly status: number, message: string) {
    super(message);
  }
}

async function bounded(request: Request, limit: number) {
  if (!request.body || Number(request.headers.get("content-length")) > limit) {
    throw new Refusal(413, "Request too large.");
  }
  const reader = request.body.getReader();
  const data = new Uint8Array(limit);
  let length = 0;
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      if (length + value.length > limit) {
        await reader.cancel();
        throw new Refusal(413, "Request too large.");
      }
      data.set(value, length);
      length += value.length;
    }
    return data.subarray(0, length);
  } finally {
    reader.releaseLock();
  }
}

function picture(input: Uint8Array) {
  try {
    const decoded = jpeg.decode(input, {
      useTArray: true, tolerantDecoding: false,
      maxResolutionInMP: 0.066, maxMemoryUsageInMB: 8,
    });
    if (decoded.width !== 256 || decoded.height !== 256) throw new Error();
    const { width, height, data } = decoded;
    const bytes = jpeg.encode({ width, height, data }, 78).data;
    if (bytes.length > maxBytes) throw new Error();
    return new Uint8Array(bytes);
  } catch {
    throw new Refusal(400, "Choose a valid profile picture.");
  }
}

// Both generations of the server encoder produce baseline, single-scan JPEGs.
// Keep the coding tables, frame and entropy-coded scan byte-for-byte. Older
// revisions can also contain application markers and comments from the upload.
function servedPicture(bytes: Uint8Array) {
  const invalid = new Refusal(404, "Picture unavailable.");
  if (bytes.length > maxBytes || bytes[0] !== 0xff || bytes[1] !== 0xd8) throw invalid;
  let offset = 2;
  let written = 2;
  while (offset < bytes.length) {
    const start = offset;
    if (bytes[offset++] !== 0xff) throw invalid;
    while (bytes[offset] === 0xff) offset++;
    const marker = bytes[offset++];
    if (offset + 2 > bytes.length) throw invalid;
    const length = bytes[offset] * 256 + bytes[offset + 1];
    const end = offset + length;
    if (length < 2 || end > bytes.length) throw invalid;
    offset = end;
    if ((marker >= 0xe0 && marker <= 0xef) || marker === 0xfe) continue;
    if (![0xdb, 0xc0, 0xc4, 0xdd, 0xda].includes(marker)) throw invalid;
    bytes.copyWithin(written, start, end);
    written += end - start;
    if (marker !== 0xda) continue;

    const scan = offset;
    while (offset < bytes.length) {
      if (bytes[offset++] !== 0xff) continue;
      while (bytes[offset] === 0xff) offset++;
      const next = bytes[offset++];
      if (next === 0 || (next >= 0xd0 && next <= 0xd7)) continue;
      if (next !== 0xd9) throw invalid;
      bytes.copyWithin(written, scan, offset);
      return bytes.subarray(0, written + offset - scan);
    }
  }
  throw invalid;
}

async function media(actor: string, aal: string, op: string, args: object = {}) {
  const { data, error } = await admin.rpc("string_media", { actor, op, args: { ...args, aal } });
  if (error) {
    const status = /^PT\d{3}$/.test(error.code) ? Number(error.code.slice(2)) : 503;
    if (status === 503) console.error("Profile database operation failed", op, error.code);
    throw new Refusal(status, status === 429 ? "Try again later." : "Profile operation unavailable.");
  }
  return data;
}

function path(user: string, revision: string) {
  return `${user}/${revision}.jpg`;
}

async function removeObjects(names: string[]) {
  if (names.length && (await bucket.remove(names)).error) {
    throw new Refusal(503, "Picture cleanup can be retried.");
  }
}

async function erasePictures(user: string) {
  // The account is already marked deleting. Drain bounded pages and keep the
  // Auth account available for another attempt if any objects remain.
  for (let page = 0; page < 3; page++) {
    const { data, error } = await bucket.list(user, { limit: 100 });
    if (error) throw new Refusal(503, "Picture cleanup can be retried.");
    if (!data.length) return;
    const names = data.map((file) => {
      if (!file.id || file.name.includes("/")) throw new Refusal(503, "Picture cleanup needs attention.");
      return `${user}/${file.name}`;
    });
    await removeObjects(names);
    if (data.length < 100) return;
  }
  const { data, error } = await bucket.list(user, { limit: 1 });
  if (error || data.length) throw new Refusal(503, "Account hidden. Retry to finish picture cleanup.");
}

async function collect(user: string, aal: string) {
  const { data, error } = await bucket.list(user, { limit: 100 });
  if (error) throw new Refusal(503, "Picture cleanup can be retried.");
  const remove = [];
  for (const file of data) {
    const revision = file.name.endsWith(".jpg") && file.name.slice(0, -4);
    if (!revision || !identifier.test(revision)) continue;
    // Leave concurrent uploads alone until their commit window has elapsed.
    if (Date.now() - Date.parse(file.created_at) > 3600000 && await media(user, aal, "orphan", { revision })) {
      remove.push(path(user, revision));
    }
  }
  await removeObjects(remove);
}

function reply(body: unknown, status = 200) {
  return Response.json(body, { status, headers: { "Cache-Control": "no-store" } });
}

Deno.serve(async (request) => {
  try {
    const token = request.headers.get("Authorization")?.match(/^Bearer (\S+)$/)?.[1];
    if (!token) return reply({ error: "Sign in first." }, 401);
    const verification = createClient(url, clientKey, options);
    const { data: { user }, error } = await verification.auth.getUser(token);
    if (error || !user?.email_confirmed_at) return reply({ error: "Verify your email and sign in." }, 401);
    const query = new URL(request.url).searchParams;
    const op = query.get("op");
    const payload = token.split(".")[1].replaceAll("-", "+").replaceAll("_", "/");
    // getUser verified the JWT before its claims are inspected.
    const claims = JSON.parse(atob(payload));
    const aal = claims.aal === "aal2" ? "aal2" : "aal1";
    if (op === "image" && request.method === "GET") {
      const owner = query.get("owner") ?? "";
      const revision = query.get("revision") ?? "";
      if (!identifier.test(owner) || !identifier.test(revision)) throw new Refusal(404, "Picture unavailable.");
      const object = await media(user.id, aal, "image", { owner, revision, session: claims.session_id });
      if (typeof object !== "string") throw new Refusal(404, "Picture unavailable.");
      const tag = `"pixels-v2-${revision}"`;
      const headers = {
        "Content-Type": "image/jpeg", "Cache-Control": "private, no-cache",
        "X-Content-Type-Options": "nosniff", ETag: tag,
      };
      if (request.headers.get("if-none-match") === tag) return new Response(null, { status: 304, headers });
      const { data, error: failure } = await bucket.download(object);
      if (failure || data.size > maxBytes) throw new Refusal(404, "Picture unavailable.");
      return new Response(servedPicture(new Uint8Array(await data.arrayBuffer())), { headers });
    }
    if (request.method !== "POST") return reply({ error: "Unknown request." }, 405);
    if (op === "maintenance") {
      if (claims.aal !== "aal2" || !identifier.test(claims.session_id ?? "")) {
        throw new Refusal(403, "Moderator sign-in required.");
      }
      const { data, error } = await admin.rpc("string_profile_maintenance", {
        actor: user.id, actor_session: claims.session_id,
      });
      if (error) throw new Refusal(error.code === "PT429" ? 429 : 403, "Maintenance unavailable.");
      if (data.length && (await bucket.remove(data)).error) throw new Refusal(503, "Picture cleanup can be retried.");
      return reply({ removed: data.length });
    }
    if (op === "avatar") {
      if (request.headers.get("content-type") !== "image/jpeg") throw new Refusal(415, "JPEG required.");
      await media(user.id, aal, "reserve_avatar");
      const bytes = picture(await bounded(request, maxBytes));
      await collect(user.id, aal);
      const revision = crypto.randomUUID();
      const name = path(user.id, revision);
      const { error: upload } = await bucket.upload(name, bytes, { contentType: "image/jpeg", upsert: false });
      if (upload) throw new Refusal(503, "Picture upload failed.");
      // A timeout may hide a committed transaction. Collection checks whether
      // a revision is referenced before removing it.
      let outdated: string[];
      try {
        outdated = await media(user.id, aal, "avatar", { revision });
      } catch (failure) {
        // A withdrawal or deletion may have committed while Storage was writing.
        // The authorizer has definitively declined this unique revision.
        if (failure instanceof Refusal && failure.status === 403) await removeObjects([name]);
        throw failure;
      }
      await removeObjects(outdated.map((id) => path(user.id, id)));
      return reply({ revision });
    }
    if (op === "remove_avatar") {
      const outdated: string[] = await media(user.id, aal, "remove_avatar");
      await removeObjects(outdated.map((id) => path(user.id, id)));
      await collect(user.id, aal);
      return reply({});
    }
    if (op === "delete") {
      await media(user.id, aal, "delete_attempt");
      const invalidPassword = new Refusal(400, "Enter your current password.");
      if (!request.body) throw invalidPassword;
      const bytes = await bounded(request, 2048);
      let form;
      try {
        form = JSON.parse(new TextDecoder().decode(bytes));
      } catch {
        throw invalidPassword;
      }
      if (typeof form?.password !== "string" || !user.email) throw invalidPassword;
      const { data, error: failed } = await verification.auth.signInWithPassword({ email: user.email, password: form.password });
      if (failed || data.user?.id !== user.id) throw new Refusal(403, "Password verification failed.");
      await media(user.id, aal, "delete");
      await erasePictures(user.id);
      const revoked = await admin.auth.admin.signOut(token, "global");
      if (revoked.error) throw new Refusal(503, "Account hidden. Sign in to retry deletion.");
      const deleted = await admin.auth.admin.deleteUser(user.id);
      if (deleted.error) throw new Refusal(503, "Account hidden. Sign in to retry deletion.");
      return reply({});
    }
    return reply({ error: "Unknown request." }, 404);
  } catch (error) {
    if (!(error instanceof Refusal)) console.error("Unexpected profile media error", error instanceof Error ? error.name : typeof error);
    return error instanceof Refusal ? reply({ error: error.message }, error.status)
      : reply({ error: "Profile operation unavailable." }, 503);
  }
});
