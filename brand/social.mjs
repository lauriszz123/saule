#!/usr/bin/env node
// Draw the social preview: the card a link to the repository or the website
// unfolds into on GitHub, Slack, Discord and the rest.
//
//   node brand/social.mjs
//
// 1280x640, which is what GitHub asks for (Settings → Social preview). Unlike
// every other asset here it has a background, because a card is shown on
// whatever the other site chose and has to bring its own.
//
// The text is set in whatever sans-serif this machine has, so the result is
// committed as a PNG and not redrawn in CI.

import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..');

let sharp;
try {
	sharp = createRequire(join(root, 'www', 'package.json'))('sharp');
} catch {
	console.error('sharp not found. Run `npm install` in www/ first.');
	process.exit(1);
}

const W = 1280;
const H = 640;
const font = 'Ubuntu, DejaVu Sans, Helvetica, Arial, sans-serif';
const mono = 'DejaVu Sans Mono, Menlo, Consolas, monospace';

const card = `
<svg xmlns="http://www.w3.org/2000/svg" width="${W}" height="${H}" viewBox="0 0 ${W} ${H}">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0" stop-color="#1c1810"/>
      <stop offset="1" stop-color="#13110c"/>
    </linearGradient>
    <linearGradient id="rule" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0" stop-color="#FFD84D"/>
      <stop offset="1" stop-color="#EF7F25"/>
    </linearGradient>
  </defs>
  <rect width="${W}" height="${H}" fill="url(#bg)"/>
  <rect x="0" y="${H - 10}" width="${W}" height="10" fill="url(#rule)"/>

  <text x="520" y="218" font-family="${font}" font-weight="700" font-size="62" fill="#fff6d8">Lua's simplicity.</text>
  <text x="520" y="300" font-family="${font}" font-weight="700" font-size="62" fill="#FBAE34">Checked before it runs.</text>

  <text x="520" y="376" font-family="${font}" font-size="30" fill="#cfc6b3">A statically typed, class-oriented language</text>
  <text x="520" y="418" font-family="${font}" font-size="30" fill="#cfc6b3">for writing whole programs.</text>

  <text x="520" y="512" font-family="${mono}" font-size="24" fill="#8f8674">lauriszz123.github.io/saule</text>
</svg>`;

const logo = await sharp(join(here, 'saule-logo.svg'), { density: 600 })
	.resize(400, 400, { fit: 'contain', background: { r: 0, g: 0, b: 0, alpha: 0 } })
	.png()
	.toBuffer();

await sharp(Buffer.from(card))
	.composite([{ input: logo, left: 70, top: 115 }])
	.png({ compressionLevel: 9 })
	.toFile(join(here, 'png', 'saule-social.png'));

console.log('✓ png/saule-social.png');
