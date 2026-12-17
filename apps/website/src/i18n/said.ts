// The dates and numbers of a page as the build wrote them. `Intl` does not say the same everywhere: browsers
// differ in their language data, and some have none for a language (Chromium writes Albanian dates in
// English). The build keeps what it wrote into a page's file (prerender.tsx), as data beside the page, and
// the browser says exactly that again, so the page it takes over is the page that is there.

const said = new Map<string, string>();
let recording: Map<string, string> | null = null;

/** The text for `key`: what the page's file says, or what `make` gives. */
export function say(key: string, make: () => string): string {
  const known = said.get(key);
  if (known !== undefined) return known;
  const text = make();
  recording?.set(key, text);
  return text;
}

/** Everything said while `run` runs, as pairs. */
export function recordSaid<T>(run: () => T): { result: T; pairs: [string, string][] } {
  const before = recording;
  recording = new Map();
  try {
    const result = run();
    return { result, pairs: [...recording] };
  } finally {
    recording = before;
  }
}

/** What the page's file says, read in the browser before the page is taken over. */
export function rememberSaid(pairs: readonly (readonly [string, string])[]): void {
  for (const [key, text] of pairs) said.set(key, text);
}
