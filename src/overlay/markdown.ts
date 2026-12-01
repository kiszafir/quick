// Markdown → sanitised HTML for streamed answers.
// `marked` parses (GFM: tables, fenced code); DOMPurify strips anything
// dangerous since the content comes from a remote model.

import { Marked } from "marked";
import DOMPurify from "dompurify";

const marked = new Marked({ gfm: true, breaks: true, async: false });

export function renderMarkdown(source: string): string {
  const html = marked.parse(source) as string;
  return DOMPurify.sanitize(html, {
    FORBID_TAGS: ["style", "iframe", "form", "input", "img"],
    FORBID_ATTR: ["style"],
  });
}
