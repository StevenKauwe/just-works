// The example part, as a binary STL: a hook to hang a bag on, lying down the way it is printed.

/** Triangles, each three corners `[x, y, z]` in mm, as one STL. */
export function stl(triangles) {
  const file = new DataView(new ArrayBuffer(84 + triangles.length * 50));
  file.setUint32(80, triangles.length, true);
  triangles.forEach((t, i) => t.flat().forEach((n, k) => file.setFloat32(84 + i * 50 + 12 + k * 4, n, true)));
  return new Uint8Array(file.buffer);
}

/** The triangles of a box, from corner to corner. */
export function box(low, high) {
  const corner = (i) => [0, 1, 2].map((k) => ((i >> k) & 1 ? high : low)[k]);
  const sides = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
  return sides.flatMap(([a, b, c, d]) => [[a, b, c], [a, c, d]].map((t) => t.map(corner)));
}

/** A strip standing on its edge along a line of `[x, y]`, so thick, from z = 0 up to `high`. */
export function strip(line, thick, high) {
  const sides = line.map(([x, y], i) => {
    const [from, to] = [line[Math.max(i - 1, 0)], line[Math.min(i + 1, line.length - 1)]];
    const long = Math.hypot(to[0] - from[0], to[1] - from[1]);
    const [nx, ny] = [((from[1] - to[1]) / long) * (thick / 2), ((to[0] - from[0]) / long) * (thick / 2)];
    return [[x + nx, y + ny], [x - nx, y - ny]]; // Left of the way it goes, and right.
  });
  const at = ([x, y], z) => [x, y, z];
  const quad = (a, b, c, d) => [[a, b, c], [a, c, d]];
  const out = [];
  for (let i = 1; i < sides.length; i++) {
    const [[l, r], [m, s]] = [sides[i - 1], sides[i]];
    out.push(...quad(at(r, high), at(s, high), at(m, high), at(l, high)), ...quad(at(l, 0), at(m, 0), at(s, 0), at(r, 0)));
    out.push(...quad(at(r, 0), at(s, 0), at(s, high), at(r, high)), ...quad(at(m, 0), at(l, 0), at(l, high), at(m, high)));
  }
  const [[l, r], [m, s]] = [sides[0], sides.at(-1)];
  out.push(...quad(at(l, 0), at(r, 0), at(r, high), at(l, high)), ...quad(at(s, 0), at(m, 0), at(m, high), at(s, high)));
  return out;
}

/** The hook: a back against the wall, round the bend, and up to the tip. */
export function example() {
  const bend = Array.from({ length: 25 }, (_, i) => Math.PI * (1 + i / 24));
  return stl(strip([[2, 50], [2, 34], [2, 18], ...bend.map((a) => [14 + 12 * Math.cos(a), 14 + 12 * Math.sin(a)]), [26, 22]], 4, 12));
}

/** How the example is held and pushed: its back on the wall, a bag in the bend. */
export const exampleCase = { hold: 'x=min', spot: [14, 4, 6], toward: [0, -1, 0], radius: 3.5, newtons: 20, material: 'petg' };
