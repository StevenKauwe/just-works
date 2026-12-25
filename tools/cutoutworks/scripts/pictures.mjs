// Drawn pictures for the tests, and just enough PNG to write them and to read a mask.
import { crc32, deflateSync, inflateSync } from "node:zlib";

function chunk(kind, data) {
  const body = Buffer.concat([Buffer.from(kind), data]);
  const [length, sum] = [Buffer.alloc(4), Buffer.alloc(4)];
  length.writeUInt32BE(data.length);
  sum.writeUInt32BE(crc32(body));
  return Buffer.concat([length, body, sum]);
}

/** An RGB PNG. `colour(x, y)` gives [r, g, b]. */
export function png(width, height, colour) {
  const rows = Buffer.alloc(height * (1 + width * 3));
  for (let y = 0, at = 0; y < height; y++) {
    at++; // No filter.
    for (let x = 0; x < width; x++) for (const v of colour(x, y)) rows[at++] = v;
  }
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, 2], 8);
  const data = deflateSync(rows, { level: 1 });
  const signature = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);
  return Buffer.concat([signature, chunk("IHDR", header), chunk("IDAT", data), chunk("IEND", Buffer.alloc(0))]);
}

/** A shaded orange ball on a grey wall. */
export function ball(width, height) {
  const [cx, cy, radius] = [width * 0.42, height * 0.45, Math.min(width, height) * 0.3];
  return png(width, height, (x, y) => {
    const [dx, dy] = [(x - cx) / radius, (y - cy) / radius];
    const out = dx * dx + dy * dy;
    if (out > 1) return [115, 140, 158];
    const light = 0.25 + 0.75 * Math.max(0, 0.6 * Math.sqrt(1 - out) - 0.45 * dx - 0.6 * dy);
    return [242 * light, 107 * light, 26 * light];
  });
}

/** How much of a pixel the ball is: 0, 1 or, on its edge, between. */
export function inBall(width, height, x, y) {
  const radius = Math.min(width, height) * 0.3;
  return Math.min(Math.max(radius - Math.hypot(x - width * 0.42, y - height * 0.45) + 0.5, 0), 1);
}

/** The pixels of a grey 8-bit PNG. */
export function grey(file) {
  const bytes = Buffer.from(file);
  const [width, height] = [bytes.readUInt32BE(16), bytes.readUInt32BE(20)];
  if (bytes[24] !== 8 || bytes[25] !== 0) throw new Error("not an 8-bit grey PNG");
  const parts = [];
  for (let at = 8; at < bytes.length; at += 12 + bytes.readUInt32BE(at)) {
    if (bytes.toString("latin1", at + 4, at + 8) === "IDAT") parts.push(bytes.subarray(at + 8, at + 8 + bytes.readUInt32BE(at)));
  }
  const rows = inflateSync(Buffer.concat(parts));
  const pixels = new Uint8Array(width * height);
  for (let y = 0; y < height; y++) {
    const filter = rows[y * (width + 1)];
    for (let x = 0; x < width; x++) {
      const a = x ? pixels[y * width + x - 1] : 0;
      const b = y ? pixels[(y - 1) * width + x] : 0;
      const c = x && y ? pixels[(y - 1) * width + x - 1] : 0;
      const [da, db, dc] = [Math.abs(b - c), Math.abs(a - c), Math.abs(a + b - 2 * c)];
      const paeth = da <= db && da <= dc ? a : db <= dc ? b : c;
      pixels[y * width + x] = rows[y * (width + 1) + 1 + x] + [0, a, b, (a + b) >> 1, paeth][filter];
    }
  }
  return { width, height, pixels };
}
