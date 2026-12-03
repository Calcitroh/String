import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createHmac, randomUUID } from "node:crypto";
import { execFileSync } from "node:child_process";

// Local operator passes credentials using stdin. Exercise the normal API as
// two verified test users. The admin key is used only to seed disposable users.
let input = "";
for await (const chunk of process.stdin) input += chunk;
const local = JSON.parse(input);
const url = new URL(local.API_URL);
assert.equal(url.hostname, "127.0.0.1");
const config = await readFile(new URL("../config.toml", import.meta.url), "utf8");
const project = config.match(/^project_id\s*=\s*"([a-z0-9-]+)"\s*$/m)?.[1];
assert.ok(project, "local project ID is required");
const database = `supabase_db_${project}`;
const created = [];
const password = randomUUID();
const send = async (path, { token, body, method = "POST", admin = false, type = "application/json", ifNoneMatch } = {}) => {
  const headers = {
    apikey: admin ? local.SERVICE_ROLE_KEY : (local.ANON_KEY ?? local.PUBLISHABLE_KEY),
    "Content-Type": type,
  };
  if (token || admin) headers.Authorization = `Bearer ${admin ? local.SERVICE_ROLE_KEY : token}`;
  if (ifNoneMatch) headers["If-None-Match"] = ifNoneMatch;
  const encoded = type === "application/json" && !Buffer.isBuffer(body) ? JSON.stringify(body) : body;
  return fetch(new URL(path, url), { headers, method, body: encoded });
};
async function expect(status, response) {
  const result = await response;
  if (result.status !== status) throw new Error(`Expected ${status}; got ${result.status} ${(await result.text()).slice(0,200)}`);
  return result;
}
async function member() {
  const email = `${randomUUID()}@example.test`;
  const user = await (await expect(200,send("/auth/v1/admin/users",{admin:true,body:{email,password,email_confirm:true}}))).json();
  created.push(user.id);
  assert.match(user.id,/^[0-9a-f-]{36}$/);
  execFileSync("docker",["exec",database,"psql","-U","postgres","-q","-c",
    `insert into string_private.pilot_members values ('${user.id}');`]);
  const session = await (await expect(200,send("/auth/v1/token?grant_type=password",{body:{email,password}}))).json();
  return { id:user.id,email,token:session.access_token };
}
const rpc = (who, op, args = {}) => send("/rest/v1/rpc/string_profile",{token:who?.token,body:{op,args}});
function totp(secret) {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  const bits = [...secret.replace(/=+$/, "")].map((c) => alphabet.indexOf(c).toString(2).padStart(5,"0")).join("");
  const key = Buffer.from((bits.match(/.{8}/g) ?? []).map((binary) => Number.parseInt(binary,2)));
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(Date.now()/30000)));
  const digest = createHmac("sha1",key).update(counter).digest();
  return String((digest.readUInt32BE(digest.at(-1)&15)&0x7fffffff)%1_000_000).padStart(6,"0");
}
async function moderator() {
  const who=await member();
  assert.match(who.id,/^[0-9a-f-]{36}$/);
  execFileSync("docker",["exec",database,"psql","-U","postgres","-q","-c",
    `insert into string_private.mods values ('${who.id}');`]);
  await expect(403,rpc(who,"mod_queue"));
  const factor=await (await expect(200,send("/auth/v1/factors",{token:who.token,body:{factor_type:"totp"}}))).json();
  const challenge=await (await expect(200,send(`/auth/v1/factors/${factor.id}/challenge`,{token:who.token,body:{}}))).json();
  const raised=await (await expect(200,send(`/auth/v1/factors/${factor.id}/verify`,{
    token:who.token,body:{challenge_id:challenge.id,code:totp(factor.totp.secret)},
  }))).json();
  const passwordOnly=await (await expect(200,send("/auth/v1/token?grant_type=password",{body:{email:who.email,password}}))).json();
  await expect(403,rpc({token:passwordOnly.access_token},"self"));
  await expect(403,send("/functions/v1/profile-media?op=delete",{token:passwordOnly.access_token,body:{password}}));
  return {...who,token:raised.access_token};
}
async function mailCode(email, kind) {
  const mail = new URL(local.INBUCKET_URL ?? local.MAILPIT_URL ?? "http://127.0.0.1:56324");
  assert.equal(mail.hostname,"127.0.0.1");
  for (let attempt=0;attempt<40;attempt++) {
    const search=new URL("/api/v1/search",mail);
    search.searchParams.set("query",`to:${email}`);
    const box=await (await fetch(search)).json();
    for (const message of box.messages ?? []) {
      if (!message.Subject.includes(kind)) continue;
      const content=await (await fetch(new URL(`/api/v1/message/${message.ID}`,mail))).json();
      const match=(content.HTML ?? content.Text).match(/\b\d{6,8}\b/);
      if (match) return match[0];
    }
    await new Promise((resolve)=>setTimeout(resolve,250));
  }
  throw new Error(`Local mail capture did not deliver ${kind} code`);
}
try {
  const a=await member(), b=await member();
  const profile=await (await expect(200,rpc(a,"self"))).json();
  assert.equal(profile.public,false);
  await expect(200,rpc(b,"self"));
  await expect(200,rpc(a,"handle",{handle:"CopperBand"}));
  await expect(404,rpc(b,"find",{handle:"copperband"}));
  assert.equal(execFileSync("docker",["exec",database,"psql","-U","postgres","-Atqc",
    `select hits from string_private.rate where owner='${b.id}' and operation='read'`],{encoding:"utf8"}).trim(),"1");
  await expect(200,rpc(a,"visibility",{public:true}));
  assert.equal((await (await expect(200,rpc(b,"find",{handle:"copperband"}))).json()).handle,"CopperBand");
  await expect(403,rpc(b,"mod_queue"));
  await expect(401,send("/functions/v1/profile-media?op=avatar",{body:{}}));
  const fixture=await readFile(process.argv[2]);
  const comment=Buffer.from("String fixture camera note", "ascii");
  const avatar=Buffer.concat([fixture.subarray(0,2),Buffer.from([0xff,0xfe,0,comment.length+2]),comment,fixture.subarray(2)]);
  const picture=await (await expect(200,send("/functions/v1/profile-media?op=avatar",{token:a.token,body:avatar,type:"image/jpeg"}))).json();
  const image=`/functions/v1/profile-media?op=image&owner=${a.id}&revision=${picture.revision}`;
  const preview=Buffer.from(await (await expect(200,send(image,{token:a.token,method:"GET"}))).arrayBuffer());
  assert.ok(preview.length<=65536);
  assert.ok(!preview.includes(comment), "photo metadata is discarded");
  await expect(404,send(image,{token:b.token,method:"GET"}));
  const mod=await moderator();
  const queue=await (await expect(200,rpc(mod,"mod_queue"))).json();
  const pending=queue.find((entry)=>entry.target===a.id && entry.revision===picture.revision);
  assert.ok(pending);
  await expect(200,send(image,{token:mod.token,method:"GET"}));
  await expect(200,rpc(mod,"moderate",{id:pending.id,decision:"approve_picture"}));
  await expect(200,send(image,{token:b.token,method:"GET"}));
  await expect(200,rpc(b,"report",{handle:"copperband",kind:"avatar",reason:"other",avatar:picture.revision}));
  const reports=await (await expect(200,rpc(mod,"mod_queue"))).json();
  assert.ok(reports.some((entry)=>entry.target===a.id && entry.reason==="other"));

  const legacyRevision=randomUUID();
  const exif=Buffer.concat([Buffer.from("Exif\0\0","ascii"),Buffer.from("49492a0008000000000000000000","hex")]);
  const jfif=Buffer.from("ffe000104a46494600010100000100010000","hex");
  const legacy=Buffer.concat([preview.subarray(0,2),jfif,Buffer.from([0xff,0xe1,0,exif.length+2]),exif,
    Buffer.from([0xff,0xfe,0,comment.length+2]),comment,preview.subarray(2)]);
  await expect(200,send(`/storage/v1/object/string-avatars/${a.id}/${legacyRevision}.jpg`,
    {admin:true,body:legacy,type:"image/jpeg"}));
  await expect(200,send("/rest/v1/rpc/string_media",{admin:true,body:{actor:a.id,op:"avatar",args:{revision:legacyRevision,aal:"aal1"}}}));
  const legacyQueue=await (await expect(200,rpc(mod,"mod_queue"))).json();
  const legacyEntry=legacyQueue.find((entry)=>entry.target===a.id && entry.revision===legacyRevision);
  await expect(200,rpc(mod,"moderate",{id:legacyEntry.id,decision:"approve_picture"}));
  const legacyImage=`/functions/v1/profile-media?op=image&owner=${a.id}&revision=${legacyRevision}`;
  const legacyRead=await expect(200,send(legacyImage,{token:b.token,method:"GET"}));
  const served=Buffer.from(await legacyRead.arrayBuffer());
  const previousTag=`"${legacyRevision}"`;
  const revalidated=await send(legacyImage,{token:b.token,method:"GET",ifNoneMatch:previousTag});
  assert.deepEqual([served.includes(exif),served.includes(comment),revalidated.status],[false,false,200],
    "legacy metadata is stripped and the old representation is refreshed");
  assert.deepEqual(served,preview,"compressed picture data remains unchanged");
  assert.deepEqual(Buffer.from(await revalidated.arrayBuffer()),preview);
  const currentTag=legacyRead.headers.get("etag");
  assert.ok(currentTag && currentTag!==previousTag);
  await expect(304,send(legacyImage,{token:b.token,method:"GET",ifNoneMatch:currentTag}));

  await expect(403,send("/functions/v1/profile-media?op=maintenance",{token:b.token,body:{}}));
  await expect(200,send("/functions/v1/profile-media?op=maintenance",{token:mod.token,body:{}}));
  const invalidBodies=[Buffer.from('{"password":'),null,undefined,{password:"x".repeat(2049)}];
  const statuses=[];
  for (const body of invalidBodies) {
    statuses.push((await send("/functions/v1/profile-media?op=delete",{token:b.token,body})).status);
  }
  assert.deepEqual(statuses,[400,400,400,413],"malformed, null, missing and oversized deletion bodies");
  await expect(200,send("/functions/v1/profile-media?op=delete",{token:b.token,body:{password}}));
  await expect(403,rpc(b,"self"));
  await expect(200,rpc(mod,"self"));
  await expect(400,send("/functions/v1/profile-media?op=avatar",{token:a.token,body:Buffer.from("broken"),type:"image/jpeg"}));
  await expect(200,send("/functions/v1/profile-media?op=remove_avatar",{token:a.token,body:{}}));
  await expect(404,send(image,{token:a.token,method:"GET"}));
  await expect(403,send("/functions/v1/profile-media?op=delete",{token:a.token,body:{password:"DifferentPassword"}}));
  // Seed a second page of historical objects beneath this disposable owner.
  // Account erasure must finish Storage cleanup before dropping its Auth row.
  const storage = "/storage/v1/object";
  for (let first=0; first<101; first+=10) {
    const count=Math.min(10,101-first);
    await Promise.all(Array.from({length:count},()=>expect(200,send(`${storage}/string-avatars/${a.id}/${randomUUID()}.jpg`,
      {admin:true,type:"image/jpeg",body:fixture}))));
  }
  await expect(200,send("/rest/v1/rpc/string_media",{admin:true,body:{actor:a.id,op:"delete",args:{aal:"aal1"}}}));
  const fresh=await (await expect(200,send("/auth/v1/token?grant_type=password",{body:{email:a.email,password}}))).json();
  const resumed=await (await expect(200,rpc({token:fresh.access_token},"self"))).json();
  assert.deepEqual(Object.keys(resumed).sort(),["generation","id","state"]);
  assert.equal(resumed.state,"deleting");
  await expect(200,send("/functions/v1/profile-media?op=delete",{token:fresh.access_token,body:{password}}));
  const files=await (await expect(200,send(`${storage}/list/string-avatars`,{admin:true,body:{prefix:a.id,limit:100}}))).json();
  assert.deepEqual(files,[]);
  await expect(403,rpc(a,"self"));
  await expect(404,rpc(mod,"find",{handle:"copperband"}));
  const email=`${randomUUID()}@example.test`;
  const signup=await (await expect(200,send("/auth/v1/signup",{body:{email,password}}))).json();
  created.push(signup.id ?? signup.user?.id);
  const confirmation=await mailCode(email,"Confirm");
  const verified=await (await expect(200,send("/auth/v1/verify",{body:{type:"signup",email,token:confirmation}}))).json();
  assert.ok(verified.refresh_token);
  await expect(200,send("/auth/v1/token?grant_type=refresh_token",{body:{refresh_token:verified.refresh_token}}));
  const reset=await send("/auth/v1/recover",{body:{email}});
  if (reset.status===429) {
    // Local Auth enforces the per-recipient interval across account emails.
    await new Promise((resolve)=>setTimeout(resolve,61000));
    await expect(200,send("/auth/v1/recover",{body:{email}}));
  } else await expect(200,reset);
  const recovery=await mailCode(email,"Reset");
  const recovered=await (await expect(200,send("/auth/v1/verify",{body:{type:"recovery",email,token:recovery}}))).json();
  const newPassword=randomUUID();
  await expect(200,send("/auth/v1/user",{method:"PUT",token:recovered.access_token,body:{password:newPassword}}));
  await expect(200,send("/auth/v1/token?grant_type=password",{body:{email,password:newPassword}}));
  console.log("Profile API checks passed for auth, privacy, moderation privilege, image validation, image removal and account deletion.");
} finally {
  for (const id of created.filter(Boolean)) await send(`/auth/v1/admin/users/${id}`,{admin:true,method:"DELETE"});
}
