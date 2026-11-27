# Cover server

Discord only shows pictures that are on the web, so the covers inside your song files can't appear in your
"Listening to" status by themselves. This is a small server you can run on Cloudflare's free tier (a Worker and a KV
namespace) to keep them: String uploads each song's own cover once, the picture only, and Discord shows it from there.

- String names each picture by its SHA-256 and uploads it with a key only String and the server know.
- Anyone with a picture's address can see that one picture; nothing is listed, and search engines are told to skip it.
- Pictures are JPEGs of at most 1 MiB (String sends them at 420 pixels). A picture already there is never written
  again, which keeps well inside the free tier's 1,000 writes a day.

## Setting it up

You need a Cloudflare account and Node.js. In this folder:

1. `npx wrangler login`
2. `npx wrangler kv namespace create string-covers`, then copy `wrangler.toml.example` to `wrangler.toml` and put the
   id it printed there.
3. Make up a long random path prefix (for example 24 random letters and digits) and put it in `PREFIX` and in the
   route.
4. `npx wrangler secret put UPLOAD_KEY` and paste a long random key (keep a copy for step 6).
5. `npx wrangler deploy`
6. In String: Settings → Discord → Your own cover server. The address is the route without the `/*`
   (`https://example.com/your-prefix`), the key is the one from step 4.

To check it from a terminal: an upload without the key answers 401, and `https://example.com/your-prefix/` answers
404.
