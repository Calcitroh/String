import assert from "node:assert/strict";
import { createHmac } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";

if (process.argv[2] === "--totp-code") {
  const { secret } = JSON.parse(await readFile(process.argv[3], "utf8"));
  assert.match(secret, /^[A-Z2-7]+=*$/);
  if (Date.now()%30_000>28_000) await new Promise((resolve)=>setTimeout(resolve,2200));
  process.stdout.write(totp(secret));
  process.exit(0);
}

const [fixturePath, jpegPath, command = "test"] = process.argv.slice(2);
const fixture = JSON.parse(await readFile(fixturePath, "utf8"));
const factorPath = process.env.STRING_QA_TOTP_FILE;
const base = new URL(process.env.STRING_SUPABASE_URL);
const key = process.env.STRING_SUPABASE_KEY;
assert.equal(base.protocol, "https:");
assert.match(base.hostname, /^\w+\.supabase\.co$/);
assert.equal(base.href, base.origin + "/");
assert.match(key, /^sb_publishable_/);
assert.match(fixture.run, /^[a-f0-9]{12}$/);
assert.deepEqual(fixture.accounts.map((a) => a.role).sort(), ["moderator","owner","viewer"]);
for (const account of fixture.accounts) {
  assert.equal(account.email, `string-qa-${fixture.run}-${account.role}@example.invalid`);
  assert.match(account.id, /^[a-f0-9-]{36}$/);
}

function request(path, { token, method = "POST", body, type = "application/json" } = {}) {
  const headers = { apikey: key, "Content-Type": type };
  if (token) headers.Authorization = `Bearer ${token}`;
  return fetch(new URL(path, base), {
    headers, method, redirect: "error",
    body: body === undefined ? undefined : type === "application/json" ? JSON.stringify(body) : body,
  });
}

async function expect(name, promise, status = 200) {
  const response = await promise;
  assert.equal(response.status, status, name);
  return response;
}

async function signIn(account) {
  const {
    user, access_token: token,
  } = await (await expect("fixture sign-in",request("/auth/v1/token?grant_type=password",{
    body: { email: account.email, password: account.password },
  }))).json();
  assert.equal(user.id, account.id);
  const factor = user.factors?.find((f)=>f.factor_type==="totp" && f.status==="verified");
  return { ...account, token, factor };
}

const rpc = (user, op, args = {}) =>
  request("/rest/v1/rpc/string_profile",{token:user.token,body:{op,args}});
const media = (user, op, args = {}) =>
  request(`/functions/v1/profile-media?op=${op}`,{token:user.token,...args});

function totp(secret) {
  const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  const bits = [...secret.replace(/=+$/, "")].map((c) => letters.indexOf(c).toString(2).padStart(5,"0")).join("");
  const key = Buffer.from((bits.match(/.{8}/g) ?? []).map((b) => Number.parseInt(b,2)));
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(Date.now()/30000)));
  const digest = createHmac("sha1",key).update(counter).digest();
  key.fill(0);
  return String((digest.readUInt32BE(digest.at(-1)&15)&0x7fffffff)%1_000_000).padStart(6,"0");
}

async function elevate(session, id, secret) {
  const challenge = await (await expect("TOTP challenge",request(`/auth/v1/factors/${id}/challenge`,{
    token:session.token,body:{},
  }))).json();
  if (Date.now()%30_000>28_000) await new Promise((resolve)=>setTimeout(resolve,2200));
  const raised = await (await expect("real hosted TOTP verification",request(`/auth/v1/factors/${id}/verify`,{
    token:session.token,body:{challenge_id:challenge.id,code:totp(secret)},
  }))).json();
  session.token = raised.access_token;
}

const config = await (await expect("public Auth settings",request("/auth/v1/settings",{method:"GET"}))).json();
assert.equal(config.disable_signup,true);
if (command === "cleanup") {
  for (const account of fixture.accounts) {
    const session = await signIn(account);
    if (session.factor) {
      assert.ok(factorPath, "provide the disposable fixture authenticator used for this account");
      const { secret } = JSON.parse(await readFile(factorPath, "utf8"));
      await elevate(session, session.factor.id, secret);
    }
    await expect("delete disposable identity", media(session,"delete",{body:{password:account.password}}));
  }
  console.log("Deleted all three disposable accounts through String's hosted deletion endpoint.");
  process.exit(0);
}
assert.equal(command,"test");

const sessions = [];
let temporaryFactor;
try {
  for (const member of fixture.accounts) {
    const session = await signIn(member);
    sessions.push(session);
    await expect("create private fixture profile",rpc(session,"self"));
  }
  const [owner, viewer, moderator] = ["owner","viewer","moderator"].map((r)=>sessions.find((s)=>s.role===r));
  const handle = `Pilot${fixture.run}`;
  await expect("fixture username",rpc(owner,"handle",{handle}));
  await expect("fixture public within pilot",rpc(owner,"visibility",{public:true}));
  const upload = await readFile(jpegPath);
  const { revision } = await (await expect("upload pending picture",media(owner,"avatar",{body:upload,type:"image/jpeg"}))).json();
  const image = (who) => media(who,`image&owner=${owner.id}&revision=${revision}`,{method:"GET"});
  await expect("owner preview",image(owner));
  await expect("pending picture hidden from viewer",image(viewer),404);
  await expect("password-only moderator denied",rpc(moderator,"mod_queue"),403);

  const factor = await (await expect("temporary TOTP enrollment",request("/auth/v1/factors",{
    token:moderator.token,body:{factor_type:"totp",friendly_name:"Release QA"},
  }))).json();
  if (factorPath) {
    // The optional desktop test and later cleanup need this disposable factor.
    await writeFile(factorPath,JSON.stringify({secret:factor.totp.secret}),{flag:"wx",mode:0o600});
  } else {
    temporaryFactor = { id:factor.id, session:moderator };
  }
  await elevate(moderator, factor.id, factor.totp.secret);
  factor.totp.secret = "";
  const queue = await (await expect("hosted moderator queue",rpc(moderator,"mod_queue"))).json();
  const entry = queue.find((row)=>row.target===owner.id&&row.revision===revision);
  assert.ok(entry,"fixture picture queued");
  await expect("moderator preview",image(moderator));
  await expect("approve fixture picture",rpc(moderator,"moderate",{id:entry.id,decision:"approve_picture"}));
  const shown=await expect("approved picture visible to second account",image(viewer));
  assert.equal(shown.headers.get("content-type"),"image/jpeg");
  assert.ok((await shown.arrayBuffer()).byteLength<=65536);
  await expect("viewer reports the approved picture",rpc(viewer,"report",{handle,kind:"avatar",reason:"other",avatar:revision}));
  const reports = await (await expect("hosted report in moderator queue",rpc(moderator,"mod_queue"))).json();
  assert.ok(reports.some((row)=>row.target===owner.id&&row.revision===revision&&row.reason==="other"));
  await expect("remove synthetic picture",media(owner,"remove_avatar",{body:{}}));
  await expect("removed picture unavailable to second account",image(viewer),404);
  await expect("restore fixture profile privacy",rpc(owner,"visibility",{public:false}));
  console.log("Hosted picture pilot passed: pending access, real MFA, approval, viewer read, reporting, removal.");
} finally {
  try {
    if (temporaryFactor) {
      await expect("remove temporary fixture authenticator",request(`/auth/v1/factors/${temporaryFactor.id}`,{
        token:temporaryFactor.session.token,method:"DELETE",
      }));
    }
  } finally {
    for (const session of sessions) {
      await request("/auth/v1/logout?scope=local",{token:session.token,body:{}});
    }
  }
}
