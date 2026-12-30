/** A lopsided ball with waves on it (no two places alike, so findings have one order), of 2 × rings × around triangles. */
export function bumpy(rings, around) {
  const at = (i, j) => {
    const [a, b] = [(Math.PI * i) / rings, (2 * Math.PI * (j % around)) / around];
    const [r, z] = [i === 0 || i === rings ? 0 : Math.sin(a), -Math.cos(a)];
    const big = 50 * (1 + 0.03 * Math.sin(24 * b) * (1 - z * z) * Math.sin(40 * z) + 0.05 * (1 - z * z) * Math.sin(b + 1 + z));
    return [big * r * Math.cos(b), big * r * Math.sin(b), Math.max(big * z, -40)];
  };
  const triangles = [];
  for (let i = 0; i < rings; i++) {
    for (let j = 0; j < around; j++) {
      const [a, b, c, d] = [at(i, j), at(i, j + 1), at(i + 1, j + 1), at(i + 1, j)];
      triangles.push([a, b, c], [a, c, d]);
    }
  }
  const file = new DataView(new ArrayBuffer(84 + triangles.length * 50));
  file.setUint32(80, triangles.length, true);
  triangles.forEach((t, i) => t.flat().forEach((n, k) => file.setFloat32(96 + i * 50 + k * 4, n, true)));
  return new Uint8Array(file.buffer);
}
