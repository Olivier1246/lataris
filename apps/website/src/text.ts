// HTML to the text a reader sees: for the structured data (prerender.tsx) and the tests.

/** Elements that break the text, as a reader sees it; the others (links, code, emphasis) run on inline. */
const BLOCK = /<\/?(p|li|ul|ol|h[1-6]|div|section|article|header|footer|nav|main|table|caption|thead|tbody|tr|th|td|dl|dt|dd|pre|details|summary|br|img|figure|figcaption)\b[^>]*>/gi;

/** HTML to text: tags dropped, entities decoded, whitespace collapsed. */
export function htmlText(html: string): string {
  return html
    .replace(BLOCK, " ")
    .replace(/<[^>]*>/g, "")
    .replace(/&nbsp;/g, " ")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#x27;|&#39;/g, "'")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();
}
