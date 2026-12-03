// Release mirror (GPL-3.0): /releases.json and /download/<tag>/<file> from a private B2 bucket, else GitHub Releases.

const SAFE = /^[A-Za-z0-9._-]{1,128}$/;
const AUTH_URL = "https://api.backblazeb2.com/b2api/v3/b2_authorize_account";
const PASSED_HEADERS = ["content-type", "content-length", "content-range", "accept-ranges", "etag", "last-modified"];

type Config = Env & { B2_KEY_ID: string; B2_KEY: string };

interface B2Auth {
	token: string;
	downloadUrl: string;
	at: number;
}

let auth: B2Auth | null = null;

function log(event: string, fields: Record<string, unknown>): void {
	console.log(JSON.stringify({ event, ...fields }));
}

function error(status: number, message: string): Response {
	return Response.json({ error: message }, { status });
}

async function authorize(env: Config): Promise<B2Auth> {
	if (auth && Date.now() - auth.at < 20 * 3600 * 1000) {
		return auth;
	}
	const r = await fetch(AUTH_URL, { headers: { authorization: `Basic ${btoa(`${env.B2_KEY_ID}:${env.B2_KEY}`)}` } });
	if (!r.ok) {
		throw new Error(`B2 authorize ${r.status}`);
	}
	const body = (await r.json()) as { authorizationToken: string; apiInfo: { storageApi: { downloadUrl: string } } };
	auth = { token: body.authorizationToken, downloadUrl: body.apiInfo.storageApi.downloadUrl, at: Date.now() };
	return auth;
}

async function fromBucket(env: Config, key: string, request: Request): Promise<Response> {
	const headers: Record<string, string> = {};
	const range = request.headers.get("range");
	if (range) {
		headers.range = range;
	}
	for (let attempt = 0; attempt < 2; attempt++) {
		const a = await authorize(env);
		headers.authorization = a.token;
		const url = `${a.downloadUrl}/file/${env.B2_BUCKET}/${key.split("/").map(encodeURIComponent).join("/")}`;
		const r = await fetch(url, { method: request.method, headers });
		if (r.status === 401 && attempt === 0) {
			auth = null;
			continue;
		}
		return r;
	}
	throw new Error("B2 refused the renewed token");
}

function passThrough(r: Response, cacheControl: string): Response {
	const headers = new Headers();
	for (const h of PASSED_HEADERS) {
		const v = r.headers.get(h);
		if (v) {
			headers.set(h, v);
		}
	}
	headers.set("cache-control", cacheControl);
	return new Response(r.body, { status: r.status, headers });
}

// Cloudflare's free cache takes files up to 512 MB; larger ones always come from B2.
const CACHE_MAX_BYTES = 500 * 1000 * 1000;

function cacheFor(file: string): string {
	return file.endsWith(".json") ? "public, max-age=300" : "public, max-age=604800";
}

async function download(env: Config, ctx: ExecutionContext, request: Request, tag: string, file: string): Promise<Response | null> {
	const cache = caches.default;
	const key = new Request(new URL(`/download/${tag}/${file}`, request.url).toString(), { method: "GET" });
	const hit = await cache.match(new Request(key.url, { headers: request.headers }));
	if (hit) {
		log("download", { tag, file, cache: "hit", range: request.headers.get("range") ?? undefined });
		return hit;
	}
	const r = await fromBucket(env, `${tag}/${file}`, request);
	if (r.status !== 200 && r.status !== 206) {
		return null;
	}
	const out = passThrough(r, cacheFor(file));
	const size = Number(r.headers.get("content-length") ?? "0");
	log("download", { tag, file, cache: "miss", range: request.headers.get("range") ?? undefined });
	if (r.status === 200 && request.method === "GET" && size > 0 && size <= CACHE_MAX_BYTES) {
		ctx.waitUntil(cache.put(key, out.clone()));
	}
	return out;
}

// The list is read from B2 at most every 5 minutes per Cloudflare location; when B2 refuses (its free daily cap), the last good copy is served.
const LIST_FRESH_S = 300;
async function releaseList(env: Config, ctx: ExecutionContext, request: Request): Promise<Response> {
	const cache = caches.default;
	const fresh = new Request(new URL("/releases.json?fresh", request.url).toString(), { method: "GET" });
	const lastGood = new Request(new URL("/releases.json?last-good", request.url).toString(), { method: "GET" });
	const hit = await cache.match(fresh);
	if (hit) {
		return hit;
	}
	let r: Response | null = null;
	try {
		r = await fromBucket(env, "releases.json", request);
	} catch (e) {
		log("error", { path: "/releases.json", message: e instanceof Error ? e.message : String(e) });
	}
	if (r && r.ok) {
		const body = await r.text();
		const headers = { "content-type": "application/json", "cache-control": `public, max-age=${LIST_FRESH_S}` };
		ctx.waitUntil(cache.put(fresh, new Response(body, { headers })));
		ctx.waitUntil(cache.put(lastGood, new Response(body, { headers: { "content-type": "application/json", "cache-control": "public, max-age=2592000" } })));
		return new Response(body, { headers: { "content-type": "application/json", "cache-control": "public, max-age=60" } });
	}
	const stale = await cache.match(lastGood);
	if (stale) {
		log("stale", { path: "/releases.json", status: r?.status });
		return new Response(stale.body, { headers: { "content-type": "application/json", "cache-control": "public, max-age=60" } });
	}
	// mirror_b2.py attaches the same list to the latest GitHub release.
	const copy = await fetch(`https://github.com/${env.GITHUB_REPO}/releases/latest/download/mirror-releases.json`, { headers: { "user-agent": "a380-mirror" } });
	if (copy.ok) {
		log("github-copy", { path: "/releases.json", status: r?.status });
		return new Response(copy.body, { headers: { "content-type": "application/json", "cache-control": "public, max-age=60" } });
	}
	return error(r && r.status === 404 ? 404 : 502, "no release list in the mirror");
}

export default {
	async fetch(request, env: Config, ctx): Promise<Response> {
		const url = new URL(request.url);
		if (request.method !== "GET" && request.method !== "HEAD") {
			return error(405, "method not allowed");
		}
		try {
			if (url.pathname === "/releases.json") {
				return releaseList(env, ctx, request);
			}

			const parts = url.pathname.split("/").filter((p) => p.length > 0);
			if (parts.length === 3 && parts[0] === "download") {
				const [, tag, file] = parts;
				if (!SAFE.test(tag) || !SAFE.test(file) || tag.startsWith(".") || file.startsWith(".")) {
					return error(400, "bad release path");
				}
				const served = await download(env, ctx, request, tag, file);
				if (served) {
					return served;
				}
				log("fallback", { tag, file });
				return Response.redirect(`https://github.com/${env.GITHUB_REPO}/releases/download/${tag}/${file}`, 302);
			}

			return error(404, "not found");
		} catch (e) {
			log("error", { path: url.pathname, message: e instanceof Error ? e.message : String(e) });
			return error(502, "the mirror could not reach its storage");
		}
	},
} satisfies ExportedHandler<Config>;
