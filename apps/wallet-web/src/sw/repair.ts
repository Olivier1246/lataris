// What a repaired file of the browser wallet's build carries (sw.ts, "Repair"; docs/WALLET.md, "Pinned
// builds"). A file the worker fetches again after its cache lost it keeps no header from the network: its
// headers are these, built into the worker, so the bytes are pinned and so is everything served with them.
// Used by sw.ts (the worker) and vite/pinned-sw.ts (the build refuses a file the worker could not repair).
//
// - PAGE_HEADERS: the headers the wallet site sets on its static files, as Caddy resolves them for that site:
//   contrib/deploy/templates/caddy/sites/wallet.caddy's `header` block, then the `security_headers` snippet of
//   contrib/deploy/templates/caddy/Caddyfile for the names the site leaves unset ("?"). Left out: HSTS (a
//   transport header, which browsers ignore on a worker's response), Cache-Control (no meaning for a worker's
//   response). repair.test.ts reads both templates and fails when they and this constant differ.
// - CONTENT_TYPES: the Content-Type by file extension, as the server sends it (Caddy's types, and the
//   static_cache snippet's for .webmanifest). A file whose extension is not here is never repaired.
// - REPAIR_MAX_BYTES: the largest body a repair reads. The build fails on a larger file (pinned-sw.ts).

/** The page's Trusted Types policies (the vault worker's and the service worker's registration). */
const TRUSTED_TYPES = ["lataris-vault", "lataris-sw"];

/** wallet.caddy's Content-Security-Policy, one directive per entry. */
const CSP = [
  "default-src 'none'",
  "script-src 'self' 'wasm-unsafe-eval'",
  "worker-src 'self' blob:",
  "connect-src 'self'",
  "img-src 'self' data: blob:",
  "style-src 'self'",
  "font-src 'self'",
  "manifest-src 'self'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
  "object-src 'none'",
  "require-trusted-types-for 'script'",
  ["trusted-types", ...TRUSTED_TYPES].join(" "),
  "upgrade-insecure-requests",
];

export const PAGE_HEADERS: Readonly<Record<string, string>> = {
  "content-security-policy": CSP.join("; "),
  "permissions-policy": "camera=(self), microphone=(), geolocation=(), payment=(), usb=()",
  "cross-origin-opener-policy": "same-origin",
  "cross-origin-resource-policy": "same-origin",
  "integrity-policy": "blocked-destinations=(script)",
  "x-content-type-options": "nosniff",
  "referrer-policy": "no-referrer",
  "x-frame-options": "DENY",
};

export const CONTENT_TYPES: Readonly<Record<string, string>> = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".wasm": "application/wasm",
  ".json": "application/json",
  ".webmanifest": "application/manifest+json",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".ico": "image/vnd.microsoft.icon",
  ".woff2": "font/woff2",
  ".txt": "text/plain; charset=utf-8",
};

/** 4 MiB. The largest files of a build, the page's script and the vault's wasm core, are under 1 MB each. */
export const REPAIR_MAX_BYTES = 4 * 1024 * 1024;

/** The Content-Type for a URL path, by the extension of its last segment (lower case), or null. */
export function contentTypeOf(path: string): string | null {
  const name = path.slice(path.lastIndexOf("/") + 1);
  const dot = name.lastIndexOf(".");
  if (dot <= 0) return null;
  const ext = name.slice(dot).toLowerCase();
  return Object.hasOwn(CONTENT_TYPES, ext) ? (CONTENT_TYPES[ext] ?? null) : null;
}

/** The whole header set of a repaired file at `path`, or null when its type is not known. */
export function repairHeaders(path: string): Headers | null {
  const type = contentTypeOf(path);
  if (type === null) return null;
  const headers = new Headers(PAGE_HEADERS);
  headers.set("content-type", type);
  return headers;
}
