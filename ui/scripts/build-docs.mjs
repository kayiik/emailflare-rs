// This page has no runtime dependencies. Copy dist/docs alone to a static host.
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { marked } from "marked";

const source = await readFile(new URL("../../docs/API.md", import.meta.url), "utf8");
const repo = "https://github.com/kayiik/emailflare-rs";
const sections = [];
const renderer = new marked.Renderer();
renderer.heading = function ({ tokens, depth, text }) {
	const label = this.parser.parseInline(tokens);
	if (depth === 1) return "";
	if (depth !== 2) return `<h${depth}>${label}</h${depth}>`;
	const id = text.toLowerCase().replace(/[^a-z0-9 ]/g, "").replace(/ +/g, "-");
	sections.push(`<a href="#${id}">${label}</a>`);
	return `<h2 id="${id}"><a href="#${id}">${label}</a></h2>`;
};
const article = marked.parse(source.replaceAll("(TRUST-AND-LABELS.md)", `(${repo}/blob/main/docs/TRUST-AND-LABELS.md)`), { renderer });
const template = await readFile(new URL("reference.html", import.meta.url), "utf8");
const out = new URL("../dist/docs/", import.meta.url);
await mkdir(out, { recursive: true });
await writeFile(new URL("index.html", out), template
	.replaceAll("{{repo}}", repo)
	.replace("{{contents}}", () => sections.join("\n"))
	.replace("{{article}}", () => article));
