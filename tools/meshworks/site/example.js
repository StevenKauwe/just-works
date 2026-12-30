// The example part, as a binary STL: a plate with something wrong on it of every kind.

/** Boxes, each `[[x, y, z], [x, y, z]]` from corner to corner in mm, as one STL. */
export function stl(boxes) {
  const sides = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
  const file = new DataView(new ArrayBuffer(84 + boxes.length * 12 * 50));
  file.setUint32(80, boxes.length * 12, true);
  let at = 84;
  for (const box of boxes) {
    const corner = (i) => [0, 1, 2].map((k) => box[(i >> k) & 1][k]);
    for (const [a, b, c, d] of sides) {
      for (const triangle of [[a, b, c], [a, c, d]]) {
        triangle.flatMap(corner).forEach((n, i) => file.setFloat32(at + 12 + i * 4, n, true));
        at += 50;
      }
    }
  }
  return new Uint8Array(file.buffer);
}

export const example = () => stl([
  [[0, 0, 0], [64, 30, 3]], // The plate.
  [[5, 5, 3], [9, 25, 18]], // Two posts,
  [[27, 5, 3], [31, 25, 18]],
  [[4.9, 4.9, 18], [40.1, 25.1, 22]], // a beam over them that goes on past the second,
  [[36, 5, 12], [40, 25, 18]], // and a tip that hangs down from its end.
  [[44, 5, 3], [44.25, 25, 15]], // A wall thinner than a line.
  [[53, 11, 3], [57, 19, 18]], // A post with a top wider than itself.
  [[49, 7, 18], [61, 23, 21]],
]);
