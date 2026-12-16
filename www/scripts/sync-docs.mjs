#!/usr/bin/env node
/**
 * Split the repo's long-form Markdown into Starlight pages.
 *
 * LANGUAGE.md and DOCS.md are the canonical prose for the language and its
 * standard library. Rather than fork them into the website — where the copy
 * would rot the first time a feature lands — this script slices them on `##`
 * boundaries into one page per section and rewrites the cross-references.
 *
 * README.md is deliberately *not* a source here: it is the repository's front
 * door, a short page of install-and-orient that links to both of these. The
 * language guide used to live in it, which made the front door 3,900 lines
 * long.
 *
 * The hard part is links. Inside a single document, `[classes](#classes)` is
 * an in-page anchor; once `## Classes` becomes its own route, that anchor has
 * to become `/saule/language/classes/`. So the script first indexes *every*
 * heading in both files (h2 and h3, since some links target h3s like
 * `#escaping-any-with-as`), then rewrites each `](#...)` against that index.
 *
 * Run it with `npm run sync-docs` from `www/`. Output goes to
 * `src/content/docs/{language,stdlib,reference}` and is overwritten wholesale
 * — never hand-edit those files; edit LANGUAGE.md/DOCS.md instead.
 */
import { readFileSync, writeFileSync, mkdirSync, rmSync, existsSync, readdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import { withBase, repo, examplesRepo } from '../site.config.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = join(here, '..', '..');
const docsRoot = join(here, '..', 'src', 'content', 'docs');

/**
 * GitHub's heading-slug algorithm, which is what the existing `](#...)`
 * links in LANGUAGE.md were written against. Lowercase, strip anything that
 * isn't a word character/space/hyphen, spaces to hyphens. Backticks and
 * parens vanish, which is why `### Folder Modules (\`init.sau\`)` is linked
 * as `#folder-modules-initsau`.
 */
function slugify(heading) {
	return heading
		.trim()
		.toLowerCase()
		.replace(/[^\w\s-]/g, '')
		.replace(/\s+/g, '-');
}

/**
 * Split a Markdown document into `##` sections, ignoring `#` headings that
 * sit inside fenced code blocks (Saule comments never start with `#`, but
 * shell fences in the install docs do).
 */
function splitSections(markdown) {
	const lines = markdown.split('\n');
	const sections = [];
	let current = null;
	let inFence = false;

	for (const line of lines) {
		if (/^\s*```/.test(line)) inFence = !inFence;

		const h2 = !inFence && /^## (.+)$/.exec(line);
		if (h2) {
			if (current) sections.push(current);
			current = { title: h2[1].trim(), lines: [] };
			continue;
		}
		if (current) current.lines.push(line);
	}
	if (current) sections.push(current);

	return sections.map((s) => ({ ...s, body: s.lines.join('\n').trim() }));
}

/** Collect every h2/h3 slug in a document, in order. */
function headingsOf(markdown) {
	const out = [];
	let inFence = false;
	for (const line of markdown.split('\n')) {
		if (/^\s*```/.test(line)) inFence = !inFence;
		if (inFence) continue;
		// A per-function entry (`#### \`String.sub(...)\``) anchors under the
		// name alone, matching the id `renderApiEntries` gives it — so a
		// `[...](#string-sub)` written anywhere in the source resolves to the
		// page that function actually lives on.
		const api = /^#### `([^`]+)`\s*$/.exec(line);
		if (api) {
			out.push({ level: 4, text: api[1], slug: signatureAnchor(api[1]) });
			continue;
		}
		const m = /^(#{2,3}) (.+)$/.exec(line);
		if (m) out.push({ level: m[1].length, text: m[2].trim(), slug: slugify(m[2]) });
	}
	return out;
}

/**
 * Strip inline Markdown so a heading can be used as a frontmatter title and
 * as sidebar text: `` `nil` Is a Value `` → `nil Is a Value`.
 */
function plainText(md) {
	return md
		.replace(/`([^`]*)`/g, '$1')
		.replace(/\*\*([^*]*)\*\*/g, '$1')
		.replace(/\[([^\]]*)\]\([^)]*\)/g, '$1')
		.trim();
}

/** YAML-safe scalar: always quote, escape embedded quotes and backslashes. */
function yamlString(value) {
	return `"${value.replace(/\\/g, '\\\\').replace(/"/g, '\\"')}"`;
}

/**
 * A `tree/main/...` URL into the repository, with each path segment percent-
 * encoded.
 *
 * The "Also in the repository" list is built from `readdirSync`, so the
 * segments are whatever the directories are actually called — and
 * `examples/UI Project` produced a link with a raw space in it, which stops
 * being a link at all once a Markdown parser reaches the space.
 *
 * Separators are preserved: only the segments between them are encoded.
 */
function repoUrl(path) {
	const encoded = path.split('/').map(encodeURIComponent).join('/');
	return `${repo}/tree/main/${encoded}`;
}

/**
 * The same for an example project, `dir` being its folder: the examples
 * live in a repository of their own (`examplesRepo`), which this one only
 * carries as a submodule — and a path into a submodule is not a page on
 * GitHub.
 */
function exampleUrl(dir) {
	const encoded = dir.split('/').map(encodeURIComponent).join('/');
	return `${examplesRepo}/tree/main/${encoded}`;
}

/**
 * A path as it should appear inside a `sh` code block. Anything the shell
 * would split on gets single-quoted, so the `cd` line in "Run it" still works
 * when copied verbatim.
 */
function shellPath(path) {
	return /^[A-Za-z0-9._\-/]+$/.test(path) ? path : `'${path.replace(/'/g, `'\\''`)}'`;
}

/**
 * Pull the first real prose paragraph out of a section body, for use as the
 * page description (feeds `<meta name="description">` and search results).
 */
function firstParagraph(body) {
	let inFence = false;
	const buf = [];
	for (const line of body.split('\n')) {
		if (/^\s*```/.test(line)) {
			if (buf.length) break;
			inFence = !inFence;
			continue;
		}
		if (inFence) continue;
		const t = line.trim();
		if (!t) {
			if (buf.length) break;
			continue;
		}
		// Skip structural lines — headings, tables, list bullets, quotes.
		if (/^[#>|\-*]/.test(t) || /^\d+\./.test(t)) {
			if (buf.length) break;
			continue;
		}
		buf.push(t);
	}
	const text = plainText(buf.join(' '));
	if (!text) return undefined;
	return text.length > 155 ? `${text.slice(0, 152).replace(/\s+\S*$/, '')}…` : text;
}

/**
 * Build the anchor index: every heading slug in the source documents mapped
 * to the route + fragment it ends up at on the website.
 */
function buildAnchorIndex(plans) {
	const index = new Map();
	for (const plan of plans) {
		for (const section of plan.sections) {
			// `section.dir`, not `plan.dir`: a rerouted section (see REROUTE)
			// is written somewhere other than its document's default directory,
			// and a link to it has to point where the page actually landed.
			const route = withBase(`/${section.dir}/${section.fileSlug}/`);
			// The h2 itself becomes the page, so it has no fragment.
			index.set(section.sourceSlug, route);
			for (const h of headingsOf(section.body)) {
				// h3s stay as fragments within their page. First writer wins, so
				// a duplicate sub-heading elsewhere can't hijack an existing link.
				if (!index.has(h.slug)) index.set(h.slug, `${route}#${h.slug}`);
			}
		}
	}
	return index;
}

/**
 * Rewrite links for the website:
 *   `](#classes)`               → `](/saule/language/classes/)`
 *   `](./DOCS.md#table)`        → `](/saule/stdlib/table/)`
 *   `](./DOCS.md)`              → `](/saule/stdlib/prelude/)`
 *   `](./LANGUAGE.md#...)`      → the matching language page
 *
 * Both `./` and `../` prefixes are accepted. DOCS.md's own prose reaches the
 * language guide as `../LANGUAGE.md#...` in places, and when only `./` was
 * matched those links were left verbatim in the generated page — a relative
 * path to a repository file, which is a 404 on the site.
 *
 * Anything unresolved is reported so a broken link surfaces at sync time
 * rather than as a 404 in production.
 */
function rewriteLinks(body, index, { file, section }) {
	const unresolved = [];

	const resolve = (anchor) => {
		const target = index.get(anchor);
		if (!target) unresolved.push(anchor);
		return target;
	};

	let out = body.replace(
		/\]\((\.{1,2}\/(?:LANGUAGE|DOCS)\.md)?#([^)\s]+)\)/g,
		(match, _doc, anchor) => {
			const target = resolve(anchor);
			return target ? `](${target})` : match;
		},
	);

	// Bare document links, with no fragment, land on each doc's first page.
	out = out
		.replace(/\]\(\.{1,2}\/DOCS\.md\)/g, `](${withBase('/stdlib/prelude/')})`)
		.replace(/\]\(\.{1,2}\/LANGUAGE\.md\)/g, `](${withBase('/guides/introduction/')})`)
		.replace(/\]\(\.{1,2}\/README\.md\)/g, `](${withBase('/guides/introduction/')})`);

	// A link to an example project: written as its page in the examples
	// repository, which is what works when the guide is read on GitHub (or
	// as `./examples/<dir>`, which is where it is in a checkout). On the
	// site it becomes that example's generated page — or stays a link to
	// the examples repository when the project has no page.
	const toExample = (match, dir) => {
		const name = decodeURIComponent(dir);
		return EXAMPLES.some((e) => e.dir === name)
			? `](${withBase(`/examples/${name}/`)})`
			: `](${exampleUrl(name)})`;
	};
	out = out.replace(/\]\(\.{1,2}\/examples\/([^)\s]+?)\/?\)/g, toExample);
	const inExamplesRepo = new RegExp(
		`\\]\\(${examplesRepo.replaceAll('.', '\\.')}/tree/main/([^)\\s/]+)/?\\)`,
		'g'
	);
	out = out.replace(inExamplesRepo, toExample);

	for (const anchor of unresolved) {
		console.warn(`  ! ${file} › ${section}: unresolved link target #${anchor}`);
	}
	return out;
}

/**
 * Sections that shouldn't become pages: a hand-maintained table of contents
 * is redundant once Starlight generates the sidebar.
 *
 * "Quick Reference" and "Grammar" are reference material rather than parts of
 * the language guide — they are things to come back to, not things read
 * once — so they are routed out of `language/` into `reference/`.
 */
const SKIP = new Set(['Table of Contents']);
const REROUTE = new Map([
	['Quick Reference', { dir: 'reference', fileSlug: 'quick-reference' }],
	['Grammar', { dir: 'reference', fileSlug: 'grammar' }],
]);

/** Explicit sidebar ordering — teaching order, not the order of the guide. */
const ORDER = {
	language: [
		'types',
		'variables',
		'tables',
		'functions',
		'lambdas-and-closures',
		'classes',
		'interfaces',
		'enums',
		'pattern-matching',
		'null-safety',
		'error-handling',
		'loops',
		'coroutines',
		'imports-and-file-structure',
		'project-configuration',
		'testing',
	],
	stdlib: [
		'prelude-always-in-scope',
		'string',
		'bytes',
		'math',
		'table',
		'iter',
		'coroutine',
		'io-file',
		'os',
		'saule',
		'project',
		'conventions',
	],
};

/**
 * Turn ```luau fences back into ```saule.
 *
 * LANGUAGE.md and DOCS.md are read on GitHub first, and GitHub highlights a
 * fence only when Linguist knows the language — it has no Saule entry, so
 * ```saule renders as flat grey text there. The sources therefore tag their
 * blocks `luau`, the nearest language Linguist *does* know (Lua plus `:`
 * annotations, `->`, `?` and `<T>`), and this script swaps the tag back on the
 * way into the site, where the real grammar is registered.
 *
 * Only the tag is touched; anything after it — Expressive Code's `title=`,
 * line markers — is preserved.
 */
function restoreSauleFences(body) {
	return body.replace(/^(\s*`{3,})luau\b/gm, '$1saule');
}

function planDocument({ file, dir, sourcePath }) {
	const markdown = readFileSync(sourcePath, 'utf8');
	const sections = splitSections(markdown)
		.filter((s) => !SKIP.has(plainText(s.title)))
		.map((s) => {
			const sourceSlug = slugify(s.title);
			const reroute = REROUTE.get(plainText(s.title));
			return {
				...s,
				sourceSlug,
				fileSlug: reroute?.fileSlug ?? sourceSlug,
				dir: reroute?.dir ?? dir,
			};
		});
	return { file, dir, sections };
}

// ---------------------------------------------------------------------------
// API tables
// ---------------------------------------------------------------------------

/**
 * The standard library's reference tables are the pages people *use*, and a
 * two-column table of inline code is the wrong shape for them: the signature
 * wraps mid-type, nothing is highlighted, and every description is expanded
 * at once whether or not it is the one that was wanted.
 *
 * These turn each row into an expandable entry with a highlighted signature.
 * Done here, at generation time, rather than in the browser: the markup is
 * static, there is no flash of unstyled table, and the generated pages stay
 * plain `.md` — they are lifted verbatim from `DOCS.md`, so a stray `{` must
 * not be able to break a build.
 */

/** Type and keyword names the signatures use, longest first so `bytes` wins over `byte`. */
const SIG_TYPES = [
	'integer', 'boolean', 'string', 'bytes', 'float', 'table', 'byte', 'any', 'nil', 'fn',
	'File', 'Process', 'FsInfo', 'FsKind', 'IoMode', 'IoSeek', 'OsPlatform',
];

/**
 * Colour a signature the way the code blocks on the same page are coloured.
 *
 * A scanner rather than a chain of replacements: replacing names inside text
 * that already holds `<span>` tags corrupts the tags themselves, and the
 * order the patterns run in silently decides the result.
 */
function highlightSignature(sig, { code = false } = {}) {
	const token = new RegExp(
		[
			'(?<comment>--[^\\n]*)',
			'(?<str>"(?:[^"\\\\]|\\\\.)*")',
			'(?<num>\\b0[xX][0-9a-fA-F]+\\b|\\b\\d+(?:\\.\\d+)?\\b)',
			'(?<kw>\\b(?:true|false|nil|local|fn|return|end|if|then|else|for|in|do|not|and|or)\\b)',
			code
				? '(?<fn>\\b[A-Za-z_][\\w]*(?:\\.[A-Za-z_][\\w]*)?(?=\\())'
				: '(?<fn>^[A-Za-z_][\\w]*\\.[A-Za-z_][\\w]*|^[a-z_][\\w]*(?=\\())',
			`(?<type>\\b(?:${SIG_TYPES.join('|')})\\b|\\b[A-Z][A-Za-z0-9]*\\b)`,
			'(?<arrow>->|==|!=|<=|>=|\\?\\?)',
			'(?<punct>[(),:?<>\\[\\]{}|=+*/%#!-]|\\.\\.\\.)',
			'(?<name>[A-Za-z_][\\w]*)',
			'(?<other>\\s+|.)',
		].join('|'),
		'gu'
	);
	let out = '';
	for (const m of sig.matchAll(token)) {
		const g = m.groups;
		const text = escapeHtml(m[0]);
		if (g.comment) out += `<span class="sig-comment">${text}</span>`;
		else if (g.str) out += `<span class="sig-str">${text}</span>`;
		else if (g.num) out += `<span class="sig-num">${text}</span>`;
		else if (g.kw) out += `<span class="sig-kw">${text}</span>`;
		else if (g.fn) out += `<span class="sig-fn">${text}</span>`;
		else if (g.type) out += `<span class="sig-type">${text}</span>`;
		else if (g.arrow) out += `<span class="sig-arrow">${text}</span>`;
		else if (g.punct) out += `<span class="sig-punct">${text}</span>`;
		else if (g.name) out += `<span class="sig-param">${text}</span>`;
		else out += text;
	}
	return out;
}

function escapeHtml(text) {
	return text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
}

/**
 * The slice of markdown these descriptions actually use — code spans, links,
 * bold and italics. Raw HTML suspends markdown parsing, so once a row is an
 * HTML block its description has to arrive already rendered.
 */
function renderInline(md) {
	const code = [];
	// Code spans first and stashed, so a `*` or `_` inside one is not read as
	// emphasis and a `<` inside one is escaped exactly once.
	let out = md.replace(/`([^`]+)`/g, (_, inner) => {
		code.push(`<code>${escapeHtml(inner)}</code>`);
		return `\u0000${code.length - 1}\u0000`;
	});
	out = escapeHtml(out);
	out = out.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, '<a href="$2">$1</a>');
	out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
	out = out.replace(/(^|[^*])\*([^*]+)\*/g, '$1<em>$2</em>');
	return out.replace(/\u0000(\d+)\u0000/g, (_, i) => code[Number(i)]);
}

/**
 * Pull the worked examples out of a description.
 *
 * They are written as a trailing sentence of inline code — `` `expr == v` ``
 * — which reads correctly in `DOCS.md` on GitHub, where there is no room for
 * a code block inside a table cell. Here there *is* room, so they are lifted
 * out and rendered as one, syntax-highlighted like any other Saule code on
 * the page. What is left behind is the prose.
 */
function splitExamples(desc) {
	// Only the closing sentence, and only when it reads as a claim about a
	// result — `x == y`, or `expr` is `value`. A sentence that merely
	// *mentions* a function ("Same operation as `Table.concat(t, sep)`")
	// says nothing worth running, and lifting it would turn prose into a
	// code block that proves nothing.
	const sentences = desc.split(/(?<=\.)\s+/);
	const last = sentences[sentences.length - 1] ?? '';
	if (!/==|\sis\s/.test(last)) return { prose: desc, examples: [] };

	const examples = [];
	let tail = last.replace(/`([^`]+)`/g, (match, inner) => {
		// An expression, not a name: it calls something, indexes something,
		// or is a literal being compared against one.
		if (!/[(#{]/.test(inner) && !/^-?\d/.test(inner)) return match;
		examples.push(inner);
		return '\u0000';
	});
	if (examples.length === 0) return { prose: desc, examples: [] };

	// What is left of that sentence is connective tissue — ", and", "is 6." —
	// and reads as noise once the code is a block of its own.
	tail = tail.replace(/\u0000/g, '').replace(/\s+/g, ' ').trim();
	const keep = /^[,.;:]?\s*(?:and|while|,|is|where|—|-|\.|\s|[a-z0-9 ]{0,24}\.)?$/i.test(tail)
		? ''
		: tail;

	const prose = [...sentences.slice(0, -1), keep]
		.join(' ')
		.replace(/\s+/g, ' ')
		.replace(/[\s:,]+$/, '')
		.trim();
	return { prose: prose.endsWith('.') || prose === '' ? prose : `${prose}.`, examples };
}

/** `String.sub(...)` -> `string-sub`, for a stable anchor. */
function signatureAnchor(sig) {
	const name = sig.match(/^([A-Za-z_][\w]*(?:\.[A-Za-z_][\w]*)?)/)?.[1] ?? sig;
	return name.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '');
}

/**
 * Turn each `#### \`signature\`` block into an expandable entry.
 *
 * This is the shape the reference is written in: one heading per function,
 * carrying its own prose and its own runnable example. The heading is
 * replaced by a `<summary>` so the page collapses to a scannable list of
 * signatures, and everything under it is handed back to the markdown parser
 * untouched — links, lists, and fenced blocks that Expressive Code
 * highlights with the project's own grammar.
 */
function renderApiEntries(body) {
	const lines = body.split('\n');
	const out = [];
	let open = false;
	// An overload set — `Math.random()`, `Math.random(n)`, `Math.random(lo, hi)`
	// — gives every entry the same name, and three elements sharing one `id`
	// is invalid HTML whose anchor links all land on the first of them.
	const used = new Map();
	const uniqueAnchor = (sig) => {
		const base = signatureAnchor(sig);
		const n = (used.get(base) ?? 0) + 1;
		used.set(base, n);
		return n === 1 ? base : `${base}-${n}`;
	};
	const close = () => {
		if (open) {
			// The trailing blank line is load-bearing: without it the next
			// line continues the HTML block, and a `### heading` right after
			// a `</div>` renders as the literal text `### heading`.
			out.push('', '</details>', '</div>', '');
			open = false;
		}
	};
	for (let i = 0; i < lines.length; i++) {
		const heading = lines[i].match(/^####\s+`([^`]+)`\s*$/);
		// Any other heading ends the run: a `###` is a new group of
		// functions, and its own prose must not land inside the last entry.
		if (!heading && /^#{1,3}\s/.test(lines[i])) {
			close();
			out.push(lines[i]);
			continue;
		}
		if (!heading) {
			out.push(lines[i]);
			continue;
		}
		close();
		const sig = heading[1];
		out.push('<div class="api-list">');
		out.push(`<details class="api-entry" id="${uniqueAnchor(sig)}">`);
		out.push(`<summary><code class="api-sig">${highlightSignature(sig)}</code></summary>`);
		out.push('');
		open = true;
	}
	close();
	return out.join('\n');
}

/**
 * Rewrite every `| Signature | Description |` table in `body` into expandable
 * entries. A table with any other shape is left exactly as it is.
 */
function renderApiTables(body) {
	const lines = body.split('\n');
	const out = [];
	for (let i = 0; i < lines.length; i++) {
		const header = lines[i].match(/^\|\s*Signature\s*\|\s*Description\s*\|\s*$/);
		if (!header || !/^\|\s*-+\s*\|\s*-+\s*\|\s*$/.test(lines[i + 1] ?? '')) {
			out.push(lines[i]);
			continue;
		}
		const rows = [];
		let j = i + 2;
		for (; j < lines.length && lines[j].startsWith('|'); j++) {
			// `\|` is an escaped pipe inside a cell, not a column break.
			const cells = lines[j]
				.replace(/\\\|/g, '\u0001')
				.split('|')
				.slice(1, -1)
				.map((c) => c.trim().replace(/\u0001/g, '\\|'));
			if (cells.length < 2) break;
			rows.push(cells);
		}
		if (rows.length === 0) {
			out.push(lines[i]);
			continue;
		}
		out.push('<div class="api-list">');
		for (const [sigCell, descCell] of rows) {
			const sig = sigCell.replace(/^`|`$/g, '');
			const anchor = signatureAnchor(sig);
			const { prose, examples } = splitExamples(descCell);
			// A blank line after the `<summary>` hands the rest back to the
			// markdown parser, so the description keeps its links and the
			// example becomes a real fenced block — highlighted by Expressive
			// Code with the project's own TextMate grammar, exactly as the
			// playground and every other code block on the site is. A
			// hand-rolled tokeniser cannot stay in step with that grammar and
			// did not: it invented its own palette.
			out.push(`<details class="api-entry" id="${anchor}">`);
			out.push(`<summary><code class="api-sig">${highlightSignature(sig)}</code></summary>`);
			out.push('');
			out.push(prose);
			if (examples.length > 0) {
				out.push('');
				out.push('```saule');
				out.push(...examples);
				out.push('```');
			}
			out.push('');
			out.push('</details>');
		}
		out.push('</div>');
		i = j - 1;
	}
	return out.join('\n');
}

function write(plans, index) {
	for (const plan of plans) {
		for (const section of plan.sections) {
			const title = plainText(section.title);
			const description = firstParagraph(section.body);
			const orderList = ORDER[section.dir];
			const position = orderList?.indexOf(section.fileSlug) ?? -1;

			const frontmatter = [
				'---',
				`title: ${yamlString(title)}`,
				description ? `description: ${yamlString(description)}` : null,
				position >= 0 ? 'sidebar:' : null,
				position >= 0 ? `  order: ${position + 1}` : null,
				'---',
				'',
				`<!-- Generated from ${plan.file} by \`npm run sync-docs\`. Edit that file, not this one. -->`,
				'',
			]
				.filter((l) => l !== null)
				.join('\n');

			let body = restoreSauleFences(
				rewriteLinks(section.body, index, {
					file: plan.file,
					section: title,
				})
			);
			// Only the standard library: those are the reference pages, where
			// a reader is looking one function up rather than reading through.
			if (section.dir === 'stdlib') body = renderApiEntries(renderApiTables(body));

			const dir = join(docsRoot, section.dir);
			mkdirSync(dir, { recursive: true });
			// Plain `.md`, not `.mdx`: this content is lifted verbatim from a
			// hand-written Markdown source, so a stray `{` or `<` in future
			// prose would be parsed as JSX and fail the build. Nothing here
			// needs components.
			writeFileSync(join(dir, `${section.fileSlug}.md`), `${frontmatter}\n${body}\n`, 'utf8');
			console.log(`  → ${section.dir}/${section.fileSlug}.md  (${title})`);
		}
	}
}

// ---------------------------------------------------------------------------
// Examples
// ---------------------------------------------------------------------------

/**
 * The example projects under `examples/`, in the order they should appear.
 * Each entry supplies the prose; the code is read from the actual project so
 * a page can never show source that no longer compiles.
 *
 * `files` lists the sources to embed, in reading order. `run` is the command
 * that actually works for that project — several take arguments, so a bare
 * `saule run` would just print usage. `note` carries a prerequisite.
 *
 * `tier` is the difficulty heading the index groups the project under, and
 * the badge the sidebar shows next to it: a project is tiered by the features
 * needed to read it, not by how long it is. The array is kept in
 * tier order, because that order is also the sidebar's.
 *
 * Projects are left out of this list on purpose when they exist only as a
 * fixture (`native-package` has no Saule source of its own) or when the source
 * is too long to read on a web page (`json`, at ~500 lines, is linked instead).
 */
/**
 * The tiers, in the order they are read. `badge` is the Starlight variant
 * the sidebar paints the label with: green, blue, then a warm red — easy to
 * hard, as a trail map marks its runs (see "Sidebar chips" in `theme.css`).
 */
const TIERS = [
	{
		name: 'Simple',
		badge: 'success',
		intro:
			'Classes, enums, tables and `match`, in programs short enough to read over a coffee.',
	},
	{
		name: 'Intermediate',
		badge: 'note',
		intro:
			'A bigger program built out of plain features: a parser, a file kept between runs, a board packed into integers.',
	},
	{
		name: 'Advanced',
		badge: 'caution',
		intro:
			'What Saule does that its ancestors do not: operators as interfaces, generics, and coroutines with types.',
	},
];

/**
 * Each entry is a program a reader runs and types into.
 *
 * `prompts` are the prompts the program prints. A project's `demo.txt` is a
 * session as someone would type it and `demo.out` what the program prints
 * for it with that input piped in, where nothing echoes what was typed. The
 * page shows the two woven back together: each prompt in the output gets
 * the next typed line after it. `sessionLines` is how much of that to show.
 *
 * `shows` is the list of language features, each with where it is used.
 */
const EXAMPLES = [
	// --- Simple --------------------------------------------------------
	{
		dir: 'hangman',
		tier: 'Simple',
		title: 'Hangman',
		blurb:
			'Guess a word a letter at a time, against the program or a friend. Three short files: the round, the drawing, and the prompt.',
		prompts: ['word> ', 'letter> ', 'again? (y/n) '],
		sessionLines: 40,
		shows: [
			'Classes with private fields (`local`) and a default argument',
			'An enum as the answer to a question: `Hit(times)`, `Miss`, `Repeat`, `NotALetter`',
			'`match` with a guard: `case Guess.Hit(times) when times > 1`',
			'An array is `string[]` and a map is `table<string, boolean>`: the map is a set, where a missing entry counts as `false`',
			'`Io.read` is a `string?`: running out of input is one of the cases',
		],
		files: ['src/game.sau', 'src/gallows.sau', 'src/main.sau'],
	},
	{
		dir: 'adventure',
		tier: 'Simple',
		title: 'Text Adventure',
		blurb:
			'Five rooms, a locked gate, a dark cellar and a chest to reach. The words typed become a `Command`, and one exhaustive `match` runs the game.',
		prompts: ['> '],
		sessionLines: 46,
		shows: [
			'An enum for what the player meant, each variant with what it needs: `Go(direction)`, `Take(what)`',
			'One exhaustive `match` that runs the game: a new command does not compile until it is handled',
			'An interface with two implementations',
			'`Room?`, `Item?`, `string?`: every lookup that can miss says so, and is handled where it is read',
			'Named arguments: `Room("The cellar", "…", dark: true)`',
		],
		files: ['src/commands.sau', 'src/world.sau', 'src/game.sau', 'src/main.sau'],
	},
	// --- Intermediate --------------------------------------------------
	{
		dir: 'calculator',
		tier: 'Intermediate',
		title: 'Calculator',
		blurb:
			'Arithmetic with the usual precedence, variables and functions, at a prompt. A lexer, a recursive-descent parser and an evaluator, and a mistake in a line is an error message, not the end of the program.',
		prompts: ['> '],
		sessionLines: 44,
		shows: [
			'A recursive enum: an expression is a tree of `Expr`',
			'`match` that takes a value apart and must cover every case',
			'An error of the program\'s own: `class CalcError extends Error`, thrown and caught by its name',
			'A checked cast out of a string: `text as float` is `nil` when it is not a number',
			'A table read that may find nothing, kept as a `float?` and dealt with',
		],
		files: ['src/errors.sau', 'src/lexer.sau', 'src/parser.sau', 'src/machine.sau', 'src/main.sau'],
	},
	{
		dir: 'life',
		tier: 'Intermediate',
		title: 'Game of Life',
		blurb:
			'Conway\'s Game of Life on a board that wraps at the edges: drop patterns on it, step it, or let it play. A row of the board is one integer and a cell is one bit.',
		prompts: ['> '],
		sessionLines: 42,
		shows: [
			'The bitwise operators, doing what they are for',
			'`OpToString`: `println(board)` draws it',
			'A map from a name to an array of strings, read as a `string[]?`',
			'`!` where a missing value would be a bug in the program itself',
		],
		files: ['src/board.sau', 'src/patterns.sau', 'src/main.sau'],
	},
	{
		dir: 'todo',
		tier: 'Intermediate',
		title: 'Todo List',
		blurb:
			'A todo list at a prompt, saved to a JSON file after every change. It depends on a JSON library written in Saule, and draws its list with trailing blocks.',
		prompts: ['> '],
		sessionLines: 44,
		shows: [
			'A dependency on another project, named in `saule.config`',
			'Reading untyped data safely: every value out of the JSON is cast with `as` and checked',
			'Files: `Io.open` answers a `File?`',
			'Catching a library\'s own error: `catch e: JsonError`',
			'Trailing blocks: `Panel(title: "Todo") do … end` passes the block as the last argument',
			'`Iter.sortBy`, `Iter.filter` and `Iter.count` with lambdas',
		],
		files: ['src/task.sau', 'src/store.sau', 'src/ui.sau', 'src/main.sau'],
	},
	{
		dir: 'bf',
		tier: 'Intermediate',
		title: 'Brainfuck Interpreter',
		blurb:
			'An interpreter for another language, with a prompt: type a program and it runs, on a tape kept from one line to the next. With a file name it runs the file.',
		prompts: ['bf> '],
		sessionLines: 21,
		shows: [
			'An enum of instructions, some with data: `Add(by)`, `JumpIfZero(target)`',
			'A constructor that can fail, by throwing a `BfError`, which extends `Error`',
			'A nested `match`, on a pair of values',
			'Private methods: `local fn`',
			'A sparse table: a cell that was never written reads as 0 through `??`',
		],
		files: ['src/program.sau', 'src/machine.sau', 'src/main.sau'],
	},
	// --- Advanced ------------------------------------------------------
	{
		dir: 'bank',
		tier: 'Advanced',
		title: 'Bank',
		// No literal `|` in a blurb: the index renders it inside a markdown
		// table cell, where a pipe would start a new column.
		blurb:
			'Three kinds of account, money that cannot lose a cent, and a bank that refuses what it should. `Money` is a class that adds, compares and prints like a number.',
		prompts: ['> '],
		sessionLines: 48,
		shows: [
			'Operator overloading: each operator is an interface, `OpAdd`, `OpCompare`, `OpToString`',
			'`Assignable`: `local fee: Money = 5` builds a `Money` from a whole number',
			'Inheritance and overriding: `Savings` and `Checking` extend `Account`',
			'A generic class, `History<T>`, and `Iterable` for `for … in`',
			'`OpIndex`: `bank["ada"]` finds the account or throws',
			'A family of errors under `Error`, and a `catch` clause for each, the narrow ones first',
		],
		files: [
			'src/money.sau',
			'src/errors.sau',
			'src/history.sau',
			'src/account.sau',
			'src/bank.sau',
			'src/main.sau',
		],
	},
	{
		dir: 'scheduler',
		tier: 'Advanced',
		title: 'Coroutine Scheduler',
		blurb:
			'Start a few tasks and step them by hand. Each task is a coroutine, and the scheduler gives every live one a turn per tick. One of the jobs fails on purpose, and takes nothing else with it.',
		prompts: ['> '],
		sessionLines: 44,
		shows: [
			'Coroutines: a function that stops at `co.yield(v)` and carries on at the next `resume()`',
			'`Coroutine<T>` and `Yielder<T>` as ordinary types',
			'A `for` loop over a coroutine, and a generator that never ends',
			'A failure inside a task ends that task and no other',
			'Functions that return functions, closing over their arguments',
		],
		files: ['src/scheduler.sau', 'src/jobs.sau', 'src/main.sau'],
	},
];

/**
 * A program's demo as a person would see it: what it printed, with each
 * typed line put back after the prompt that asked for it.
 */
function sessionOf(projectDir, example) {
	const scriptPath = join(projectDir, 'demo.txt');
	const outputPath = join(projectDir, 'demo.out');
	if (!existsSync(scriptPath) || !existsSync(outputPath)) return null;

	const typed = readFileSync(scriptPath, 'utf8').replace(/\n$/, '').split('\n');
	const escape = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
	const prompt = new RegExp(`^(${example.prompts.map(escape).join('|')})`, 'gm');

	let next = 0;
	const woven = readFileSync(outputPath, 'utf8').replace(prompt, (found) =>
		next < typed.length ? `${found}${typed[next++]}\n` : found
	);

	const lines = woven.replace(/\s+$/, '').split('\n');
	if (lines.length <= example.sessionLines) return lines.join('\n');
	return [...lines.slice(0, example.sessionLines), '…'].join('\n');
}

function writeExamples() {
	const examplesRoot = join(repoRoot, 'examples');
	const outDir = join(docsRoot, 'examples');
	rmSync(outDir, { recursive: true, force: true });
	mkdirSync(outDir, { recursive: true });

	const listed = [];

	EXAMPLES.forEach((example, i) => {
		const projectDir = join(examplesRoot, example.dir);
		if (!existsSync(projectDir)) {
			console.warn(`  ! examples/${example.dir} does not exist — skipping`);
			return;
		}

		const tier = TIERS.find((t) => t.name === example.tier);
		if (!tier) throw new Error(`examples/${example.dir}: unknown tier ${example.tier}`);

		const parts = [
			'---',
			`title: ${yamlString(example.title)}`,
			`description: ${yamlString(plainText(example.blurb))}`,
			'sidebar:',
			`  order: ${i + 2}`, // 1 is reserved for the index page
			// The tier, painted beside the title in the sidebar, so the
			// listing says how hard each one is without being read.
			'  badge:',
			`    text: ${yamlString(tier.name)}`,
			`    variant: ${tier.badge}`,
			'---',
			'',
			`<!-- Generated from examples/${example.dir} by \`npm run sync-docs\`. Edit the example, not this file. -->`,
			'',
			example.blurb,
			'',
			`[Browse this example on GitHub](${exampleUrl(example.dir)})`,
			'',
		];

		parts.push(
			'## Run it',
			'',
			'```sh',
			`git clone ${examplesRepo}.git`,
			`cd ${shellPath(`saule-examples/${example.dir}`)}`,
			'saule run',
			'```',
			'',
			'Then type at the prompt. `help` lists what it understands.',
			''
		);

		const session = sessionOf(projectDir, example);
		if (session) {
			parts.push('## A session', '', '```text', session, '```', '');
		}

		parts.push('## What it shows', '', ...example.shows.map((line) => `- ${line}`), '');

		parts.push(
			'## The source',
			'',
			'In reading order. `src/main.sau` is last: it is the prompt, and the program is in the files before it.',
			''
		);

		for (const file of example.files) {
			const source = join(projectDir, file);
			if (!existsSync(source)) {
				console.warn(`  ! examples/${example.dir}/${file} is missing — skipping file`);
				continue;
			}
			parts.push(
				`### \`${file}\``,
				'',
				`\`\`\`saule title="${file}"`,
				readFileSync(source, 'utf8').replace(/\s+$/, ''),
				'```',
				''
			);
		}

		const configPath = join(projectDir, 'saule.config');
		if (existsSync(configPath)) {
			parts.push('### `saule.config`', '', '```', readFileSync(configPath, 'utf8').trim(), '```', '');
		}

		writeFileSync(join(outDir, `${example.dir}.md`), parts.join('\n'), 'utf8');
		console.log(`  → examples/${example.dir}.md  (${example.title})`);
		listed.push(example);
	});

	// A hand-written index that links the generated pages, so the Examples
	// section has a landing page rather than landing on whichever
	// example happens to sort first.
	const knownDirs = new Set(EXAMPLES.map((e) => e.dir));
	const extras = readdirSync(examplesRoot, { withFileTypes: true })
		.filter((d) => d.isDirectory() && !knownDirs.has(d.name))
		.map((d) => d.name);

	const index = [
		'---',
		'title: Overview',
		'description: "Whole programs written in Saule, to run and type into, grouped simple to advanced."',
		'sidebar:',
		'  order: 1',
		'---',
		'',
		'<!-- Generated by `npm run sync-docs`. -->',
		'',
		`Every example is a whole program in the [examples repository](${examplesRepo}):`,
		'something to run and type into, small enough to read in one sitting. The',
		'code and the session on each page are read straight from the project, so',
		'they match what a clone does.',
		'',
		'```sh',
		`git clone ${examplesRepo}.git`,
		'cd saule-examples/calculator',
		'saule run',
		'```',
		'',
		'They are grouped by what needs to be known to read one, not by how long it',
		'is, and each group is in reading order.',
		'',
		// One table per tier. A tier with nothing in it is left out rather
		// than printed empty, so a project moving between tiers needs no
		// second edit here.
		...TIERS.flatMap((tier) => {
			const inTier = listed.filter((e) => e.tier === tier.name);
			if (inTier.length === 0) return [];

			return [
				`## ${tier.name}`,
				'',
				tier.intro,
				'',
				'| Program | What it is |',
				'|---|---|',
				...inTier.map(
					(e) => `| [${e.title}](${withBase(`/examples/${e.dir}/`)}) | ${plainText(e.blurb)} |`
				),
				'',
			];
		}),
	];

	if (extras.length) {
		index.push(
			'## Also in the repository',
			'',
			...extras.map((name) => `- [\`${name}\`](${exampleUrl(name)})`),
			''
		);
	}

	writeFileSync(join(outDir, 'index.md'), index.join('\n'), 'utf8');
	console.log('  → examples/index.md  (Overview)');
}

console.log('Syncing repo Markdown into Starlight pages…');

// Generated directories are rebuilt from scratch every run, so a section
// renamed in the guide doesn't leave a stale orphan page behind.
for (const dir of ['language', 'stdlib']) {
	rmSync(join(docsRoot, dir), { recursive: true, force: true });
}

const plans = [
	planDocument({ file: 'LANGUAGE.md', dir: 'language', sourcePath: join(repoRoot, 'LANGUAGE.md') }),
	planDocument({ file: 'DOCS.md', dir: 'stdlib', sourcePath: join(repoRoot, 'DOCS.md') }),
];

const index = buildAnchorIndex(plans);
write(plans, index);
writeExamples();

console.log('Done.');
