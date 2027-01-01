# PhotoWorks

Photos safe to share. PhotoWorks takes a JPEG, PNG or WebP file and gives back the same picture without the details
a camera, phone or editor hid in it: where it was taken, the camera and its serial number, when, the software, the
owner, captions and comments, embedded thumbnails, and anything stored after the picture's end (a phone's depth or
HDR image, a motion photo's video, a maker's trailer).

Nothing is re-encoded. The compressed picture is copied byte for byte, so the pixels are exactly the original's and
the file only gets smaller. It runs in Rust natively and in a browser as WebAssembly (about 50 KB), so a photo can be
cleaned on the device before it is ever uploaded: no server, no service, no upload.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea.

## In a browser

```js
import init, { scrub } from './pkg/photoworks_wasm.js';
await init();

const clean = scrub(new Uint8Array(await file.arrayBuffer())); // throws an Error saying why, for a file it can't clean
const safe = new File([clean.bytes], file.name, { type: clean.mime });
console.log(clean.location, clean.removed); // true, [{kind: "exif", bytes: 11520}, {kind: "xmp", bytes: 3071}, ...]
clean.free();
```

`just photoworks web` builds `pkg/` and a demo page into `dist/`: drop photos on it, see what was hidden in them,
download the clean copies, one by one or all in one `.zip`. Every photo in the `.zip` is dated 1 January 1980, the
earliest date the format has, so it doesn't tell when they were cleaned.

## On the command line

```sh
just photoworks cli scrub IMG_0042.jpg --out clean.jpg --json
```

`scrub` saves the clean file in the just-works store as `photoworks.photo` ([docs/store.md](../../docs/store.md));
`--no-store --out FILE` only writes the file. The report says what was removed, by kind and size, and whether a GPS
position was there.

## In Rust

```rust
let clean = photoworks::scrub(&bytes)?;
std::fs::write("clean.jpg", &clean.bytes)?;
```

## What stays, what goes

It is an allowlist: every part of the file that a viewer does not need to show the picture goes, so a kind of
metadata nobody has invented yet goes too. A part that the format says a decoder must understand, which PhotoWorks
does not know, is an error rather than a guess.

| Format | Kept | Removed |
|---|---|---|
| JPEG | frame, scan, table and restart markers and the compressed data; JFIF header (thumbnail emptied); ICC profile (APP2); Adobe colour transform (APP14, its 12 bytes) | Exif, XMP and extended XMP, IPTC (APP13), MPF, comments, every other APPn, everything after the end marker |
| PNG | critical chunks; `tRNS cHRM gAMA iCCP sBIT sRGB cICP mDCV cLLI bKGD pHYs`; APNG's `acTL fcTL fdAT` | `eXIf tEXt zTXt iTXt tIME`, every other ancillary chunk, everything after `IEND` |
| WebP | `VP8X VP8 VP8L ALPH ICCP ANIM`, each frame's header and image data | `EXIF`, `XMP `, every other chunk (also inside frames), everything after the RIFF container; padding is written as zero |

The orientation is kept, so the picture still shows the right way up: the first Exif block's orientation, when it
is not upright, is written back as a minimal Exif block holding only that, where the original was (viewers may
ignore one placed after the image data, and moving it would change what they show). A WebP without `VP8X` has no
place for one.

Three things stay on purpose, and you should know them:

- **The colour profile.** Without it colours shift. An ICC profile can name the device or software that made it
  (a phone's is usually a generic "Display P3").
- **The picture itself.** PhotoWorks removes what is hidden in a file, not what is in the photo: a street sign or a
  face is still there.
- **The file's name.** A camera or phone often puts the date and time in it (`20260304_050608.jpg`). The page saves a
  clean photo under its own name unless you tick "Save with neutral names": then they are `photo-1.jpg`, `photo-2.png`
  and so on, in the order you chose them, also in the `.zip`.

## Tests

`just photoworks check` is what CI runs. The fixtures in `crates/photoworks/tests/data` are small pictures with
`PLANTED` written into every place metadata hides (and a GPS position in their Exif); the tests check nothing
planted survives, the decoded pixels and orientation are the original's, a second scrub changes nothing, every
truncation and many corruptions are refused or scrubbed without a panic, and the WebAssembly build gives the native
command line's output byte for byte.

`just photoworks browser` tests the page in Chromium: what it says while photos are cleaned and how it went, which
names photos are saved under, and that the `.zip` holds the clean photos and nothing else.
