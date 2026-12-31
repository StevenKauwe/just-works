// A plain .zip of files that are already compressed: stored as they are, names in UTF-8. The format is PKWARE's
// APPNOTE.TXT, sections 4.3.7 (local header), 4.3.12 (central directory) and 4.3.16 (its end). PhotoWorks' page uses
// this file too.

const TABLE = Uint32Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let bit = 0; bit < 8; bit += 1) c = c & 1 ? (c >>> 1) ^ 0xedb88320 : c >>> 1;
  return c;
});

export function crc32(bytes) {
  let crc = 0xffffffff;
  for (let i = 0; i < bytes.length; i += 1) crc = TABLE[(crc ^ bytes[i]) & 255] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

// Mac and Windows disks take names that differ only in case, or in how an accent is spelled, for the same file.
const sameFile = (name) => name.normalize('NFC').toUpperCase();

// `stem` + `end` as a name for a file beside `files`, with -2, -3… before the `end` when one of them already has it.
// What Windows refuses in a name, and a dot that would hide the file, become "_", as browsers do when they save:
// nothing does that for a name inside a .zip.
export function freeName(stem, end, files) {
  const [first, last] = [stem.replace(/^\./, '_'), end].map((part) => part.replace(/[\\/:*?"<>|\p{Cc}\p{Cs}]/gu, '_'));
  const taken = new Set(files.map(({ name }) => sameFile(name)));
  let name = first + last;
  for (let n = 2; taken.has(sameFile(name)); n += 1) name = `${first}-${n}${last}`;
  return name;
}

// `values` are [bytes, number] pairs, little-endian.
function record(...values) {
  const view = new DataView(new ArrayBuffer(values.reduce((sum, [width]) => sum + width, 0)));
  let at = 0;
  for (const [width, value] of values) {
    if (width === 2) view.setUint16(at, value, true);
    else view.setUint32(at, value, true);
    at += width;
  }
  return view.buffer;
}

// One Blob of `files`, each { name, blob, crc }, dated `date` in local time. It refers to the Blobs it is given, so no
// picture is read or copied here. Throws when they are more than a plain .zip can hold: the highest values of its
// 16-bit count and 32-bit sizes mean "see the zip64 record", which this does not write.
export function zip(files, date = new Date()) {
  const time = (date.getHours() << 11) | (date.getMinutes() << 5) | (date.getSeconds() >> 1);
  const day = (Math.max(0, date.getFullYear() - 1980) << 9) | ((date.getMonth() + 1) << 5) | date.getDate();
  const local = [];
  const central = [];
  let offset = 0;
  let directory = 0;
  for (const { name, blob, crc } of files) {
    const label = new TextEncoder().encode(name);
    // Needs version 2.0, UTF-8 name, stored, when, CRC, size stored and unpacked, length of the name, nothing extra.
    const about = [[2, 20], [2, 0x0800], [2, 0], [2, time], [2, day], [4, crc], [4, blob.size], [4, blob.size],
      [2, label.length], [2, 0]];
    const header = record([4, 0x04034b50], ...about);
    // Made by version 2.0 on Unix (3): from MS-DOS (0), Info-ZIP's unzip reads the name in an old code page whatever
    // the UTF-8 flag says. No comment, first disk, a plain file with mode 644, where the local header is.
    const entry = record([4, 0x02014b50], [2, (3 << 8) | 20], ...about, [2, 0], [2, 0], [2, 0], [4, 0o100644 * 0x10000],
      [4, offset]);
    local.push(header, label, blob);
    central.push(entry, label);
    offset += header.byteLength + label.length + blob.size;
    directory += entry.byteLength + label.length;
  }
  if (files.length >= 0xffff) throw new Error('a .zip file holds at most 65,534 files');
  if (offset + directory >= 0xffffffff) throw new Error('it would be larger than 4 GB');
  const end = record([4, 0x06054b50], [2, 0], [2, 0], [2, files.length], [2, files.length], [4, directory], [4, offset], [2, 0]);
  return new Blob([...local, ...central, end], { type: 'application/zip' });
}
