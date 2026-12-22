// Regenerates the committed app icons from assets/logo. Not part of the build.
//
//   npm i @resvg/resvg-js@2.6.2   (anywhere; point NODE_PATH or run from there)
//   node generate.mjs <path to the @resvg/resvg-js package>
//
// Sizes up to 32 px come from kiln-small.svg, larger ones from kiln.svg.
import { mkdirSync, readFileSync, writeFileSync, copyFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const { Resvg } = createRequire(import.meta.url)(process.argv[2] ?? "@resvg/resvg-js");
const here = dirname(fileURLToPath(import.meta.url));
const logo = (name) => readFileSync(join(here, "..", "logo", name), "utf8");
const full = logo("kiln.svg");
const small = logo("kiln-small.svg");

// `margin` is empty space on each side, in the logo's 1024 units (macOS icons are inset).
function render(size, margin = 0) {
  let svg = size - (2 * margin * size) / 1024 <= 32 ? small : full;
  const box = 1024 + 2 * margin;
  svg = svg.replace('viewBox="0 0 1024 1024"', `viewBox="${-margin} ${-margin} ${box} ${box}"`);
  return new Resvg(svg, { fitTo: { mode: "width", value: size } }).render();
}

// A 32-bit DIB entry of an .ico: header, BGRA rows bottom up, then an empty AND mask.
function dib(size) {
  const image = render(size);
  const rgba = image.pixels; // premultiplied
  const maskRow = Math.ceil(size / 32) * 4;
  const out = Buffer.alloc(40 + size * size * 4 + maskRow * size);
  out.writeUInt32LE(40, 0);
  out.writeInt32LE(size, 4);
  out.writeInt32LE(size * 2, 8);
  out.writeUInt16LE(1, 12);
  out.writeUInt16LE(32, 14);
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const from = ((size - 1 - y) * size + x) * 4;
      const to = 40 + (y * size + x) * 4;
      const a = rgba[from + 3];
      const straight = (v) => (a === 0 ? 0 : Math.min(255, Math.round((v * 255) / a)));
      out[to] = straight(rgba[from + 2]);
      out[to + 1] = straight(rgba[from + 1]);
      out[to + 2] = straight(rgba[from]);
      out[to + 3] = a;
    }
  }
  return out;
}

function ico(sizes) {
  const images = sizes.map((s) => (s === 256 ? render(s).asPng() : dib(s)));
  const head = Buffer.alloc(6 + 16 * sizes.length);
  head.writeUInt16LE(1, 2);
  head.writeUInt16LE(sizes.length, 4);
  let offset = head.length;
  sizes.forEach((size, i) => {
    const at = 6 + 16 * i;
    head[at] = size % 256;
    head[at + 1] = size % 256;
    head.writeUInt16LE(1, at + 4);
    head.writeUInt16LE(32, at + 6);
    head.writeUInt32LE(images[i].length, at + 8);
    head.writeUInt32LE(offset, at + 12);
    offset += images[i].length;
  });
  return Buffer.concat([head, ...images]);
}

function icns(entries) {
  const chunks = entries.map(([type, size]) => {
    const png = render(size, 100).asPng();
    const head = Buffer.alloc(8);
    head.write(type, 0, "ascii");
    head.writeUInt32BE(png.length + 8, 4);
    return Buffer.concat([head, png]);
  });
  const head = Buffer.alloc(8);
  head.write("icns", 0, "ascii");
  head.writeUInt32BE(8 + chunks.reduce((n, c) => n + c.length, 0), 4);
  return Buffer.concat([head, ...chunks]);
}

writeFileSync(join(here, "kiln.ico"), ico([16, 20, 24, 32, 48, 64, 256]));
writeFileSync(
  join(here, "kiln.icns"),
  icns([
    ["icp4", 16], ["icp5", 32], ["icp6", 64], ["ic07", 128], ["ic08", 256], ["ic09", 512],
    ["ic10", 1024], ["ic11", 32], ["ic12", 64], ["ic13", 256], ["ic14", 512],
  ]),
);
for (const size of [16, 22, 24, 32, 48, 64, 128, 256, 512]) {
  const dir = join(here, "hicolor", `${size}x${size}`, "apps");
  mkdirSync(dir, { recursive: true });
  writeFileSync(join(dir, "kiln.png"), render(size).asPng());
}
const scalable = join(here, "hicolor", "scalable", "apps");
mkdirSync(scalable, { recursive: true });
copyFileSync(join(here, "..", "logo", "kiln.svg"), join(scalable, "kiln.svg"));
