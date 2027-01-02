// One-page PDFs for the scripts here. photoPdf: a photograph-like picture of 800 × 800 pixels shown 2 inches wide, a grey
// one with a soft mask, and some words. scanPdf: a black and white page of 1241 × 1754 pixels, with a few shapes that come
// back like letters do, and specks. pagePdf: one line of text. textPdf: a PNG on a whole page, words
// and all, and a second page with nothing but a grey picture.
import { deflateSync } from "node:zlib";

const SIDE = 800;

function picture(channels, extra) {
  const data = Buffer.alloc(SIDE * SIDE * channels);
  let grain = 1;
  for (let i = 0; i < data.length; i++) {
    const pixel = Math.floor(i / channels), x = pixel % SIDE, y = Math.floor(pixel / SIDE), c = (i % channels) + 1;
    grain = (grain * 16807) % 2147483647;
    data[i] = 120 + 35 * (Math.sin(x / (17 * c)) + Math.cos(y / (23 + c)) + Math.sin((x * y) / 9000)) + (grain >> 27);
  }
  const space = channels === 3 ? "DeviceRGB" : "DeviceGray";
  return [`/Type /XObject /Subtype /Image /Width ${SIDE} /Height ${SIDE} /BitsPerComponent 8 /ColorSpace /${space} /Filter /FlateDecode ${extra}`, deflateSync(data)];
}

export function photoPdf() {
  const words = "BT /F1 18 Tf 72 700 Td (Blue Heron at the pond) Tj ET";
  const objects = [
    ["/Type /Catalog /Pages 2 0 R"],
    ["/Type /Pages /Kids [3 0 R] /Count 1"],
    ["/Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << /A 5 0 R /B 6 0 R >> /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>"],
    ["", Buffer.from(`${words} q 144 0 0 144 72 500 cm /A Do Q q 144 0 0 144 300 500 cm /B Do Q`)],
    picture(3, ""),
    picture(1, "/SMask 7 0 R"),
    picture(1, ""),
  ];
  return file(objects);
}

export function pagePdf(words) {
  return file([
    ["/Type /Catalog /Pages 2 0 R"],
    ["/Type /Pages /Kids [3 0 R] /Count 1"],
    ["/Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>"],
    ["", Buffer.from(`BT /F1 18 Tf 72 700 Td (${words}) Tj ET`)],
  ]);
}

export function scanPdf() {
  const [width, height] = [1241, 1754], stride = Math.ceil(width / 8), rows = Buffer.alloc(stride * height, 255);
  const black = (x, y) => (rows[y * stride + (x >> 3)] &= ~(128 >> (x & 7)));
  let chance = 1;
  const next = (n) => (chance = (chance * 16807) % 2147483647) % n;
  const letters = Array.from({ length: 26 }, () => Array.from({ length: 6 }, () => [next(9), next(12), next(9), next(12)]));
  for (let top = 100; top < 1600; top += 30) {
    for (let left = 100; left < 1120; left += 15) {
      // Two strokes across and four down, all joined to a stem.
      for (let y = 0; y < 18; y++) black(left, top + y);
      for (const [x, y, w] of letters[next(26)]) for (let i = 0; i < x + w; i++) black(left + Math.min(i, 11), top + y);
    }
  }
  for (let i = 0; i < 300; i++) black(next(width), next(height));
  return file([
    ["/Type /Catalog /Pages 2 0 R"],
    ["/Type /Pages /Kids [3 0 R] /Count 1"],
    ["/Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R /Resources << /XObject << /A 5 0 R >> >>"],
    ["", Buffer.from("q 595 0 0 842 0 0 cm /A Do Q")],
    [`/Type /XObject /Subtype /Image /Width ${width} /Height ${height} /BitsPerComponent 1 /ColorSpace /DeviceGray /Filter /FlateDecode`, deflateSync(rows)],
  ]);
}

// A grey picture on a third of the page above a line of real text, as a phone's scanning app leaves a receipt.
export function receiptPdf() {
  return file([
    ["/Type /Catalog /Pages 2 0 R"],
    ["/Type /Pages /Kids [3 0 R] /Count 1"],
    ["/Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /XObject << /A 5 0 R >> /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>"],
    ["", Buffer.from("q 380 0 0 472 116 200 cm /A Do Q BT /F1 9 Tf 72 30 Td (Scanned with a phone) Tj ET")],
    ["/Type /XObject /Subtype /Image /Width 300 /Height 400 /BitsPerComponent 8 /ColorSpace /DeviceGray", Buffer.alloc(300 * 400, 220)],
  ]);
}

export function textPdf(png) {
  // A PNG's own rows are what a PDF calls a predictor.
  const data = [];
  for (let at = 8; at < png.length; at += 12 + png.readUInt32BE(at)) {
    if (png.toString("latin1", at + 4, at + 8) === "IDAT") data.push(png.subarray(at + 8, at + 8 + png.readUInt32BE(at)));
  }
  const [width, height, colours] = [png.readUInt32BE(16), png.readUInt32BE(20), png[25] === 2 ? 3 : 1];
  const space = colours === 3 ? "DeviceRGB" : "DeviceGray";
  const page = (contents) => `/Type /Page /Parent 2 0 R /MediaBox [0 0 ${width / 2} ${height / 2}] /Contents ${contents} 0 R /Resources << /XObject << /A 7 0 R /B 8 0 R >> >>`;
  const draw = (name) => ["", Buffer.from(`q ${width / 2} 0 0 ${height / 2} 0 0 cm /${name} Do Q`)];
  return file([
    ["/Type /Catalog /Pages 2 0 R"],
    ["/Type /Pages /Kids [3 0 R 4 0 R] /Count 2"],
    [page(5)],
    [page(6)],
    draw("A"),
    draw("B"),
    [`/Type /XObject /Subtype /Image /Width ${width} /Height ${height} /BitsPerComponent 8 /ColorSpace /${space} /Filter /FlateDecode /DecodeParms << /Predictor 15 /Colors ${colours} /Columns ${width} >>`, Buffer.concat(data)],
    ["/Type /XObject /Subtype /Image /Width 300 /Height 400 /BitsPerComponent 8 /ColorSpace /DeviceGray", Buffer.alloc(300 * 400, 220)],
  ]);
}

function file(objects) {
  const parts = [Buffer.from("%PDF-1.7\n")], places = [];
  const at = () => parts.reduce((sum, part) => sum + part.length, 0);
  objects.forEach(([dict, data], i) => {
    places.push(at());
    parts.push(Buffer.from(`${i + 1} 0 obj\n<< ${dict}${data ? ` /Length ${data.length} >>\nstream\n` : " >>"}`));
    if (data) parts.push(data, Buffer.from("\nendstream"));
    parts.push(Buffer.from("\nendobj\n"));
  });
  const table = at(), size = objects.length + 1;
  const rows = places.map((place) => `${String(place).padStart(10, "0")} 00000 n \n`).join("");
  parts.push(Buffer.from(`xref\n0 ${size}\n0000000000 65535 f \n${rows}trailer\n<< /Size ${size} /Root 1 0 R >>\nstartxref\n${table}\n%%EOF\n`));
  return Buffer.concat(parts);
}
