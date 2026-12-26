// A one-page PDF for the scripts here: a photograph-like picture of 800 × 800 pixels shown 2 inches wide, a grey one with
// a soft mask, and some words.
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
