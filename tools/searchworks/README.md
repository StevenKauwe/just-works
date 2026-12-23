# SearchWorks

A search box for a static site, with no server. Give SearchWorks the site's pages when you publish and it makes one
index file. Serve that beside the site, and each reader's browser searches it as they type: what they look for never
leaves their device. It runs in Rust natively and in a browser as WebAssembly.

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea.

## Build the index

List the pages as JSON, their text without markup (most site generators can write this with a template):

```json
[
  {"url": "/pears", "title": "Baked pears", "text": "Halve the pears, add honey and walnuts, and bake."},
  {"url": "/soup", "title": "Lentil soup", "text": "Simmer lentils with onion, carrot and cumin."}
]
```

```sh
just searchworks cli build pages.json --out search.idx
just searchworks cli search search.idx baked pears        # try it; --json for scripts
```

The input can be a path, store id or `@name`. `build` saves the index as `searchworks.index` in the
[just-works store](../../docs/store.md) too; `--no-store --out FILE` only writes the file. The same pages always give
the same bytes.

**The index holds the full text of every page**, to show the lines around a match. Leave out pages that readers of the
site may not see.

## In a browser

```js
import init, { Index } from './pkg/searchworks_wasm.js';
await init();

const index = new Index(new Uint8Array(await (await fetch('/search.idx')).arrayBuffer()));

box.addEventListener('input', () => {
  const { total, hits } = index.search(box.value, 10);
  count.textContent = `${total} found`;
  list.replaceChildren(...hits.map(({ url, title, snippet }) => {
    const link = document.createElement('a');
    link.href = url;
    link.textContent = title;
    const lines = document.createElement('p');
    lines.append(...snippet.map(({ text, hit }) => {
      if (!hit) return text;
      const mark = document.createElement('mark');
      mark.textContent = text;
      return mark;
    }));
    const item = document.createElement('li');
    item.append(link, lines);
    return item;
  }));
});
```

`box` is an `<input type="search">`, `count` an element with `role="status"` and `list` an `<ol>`. A snippet comes in
parts, so its words can be marked without ever treating a page's text as HTML.

`just searchworks wasm` builds `pkg/web/` to serve at `./pkg/`. `Index.build(pages)` indexes an array of pages right
in the browser, for documents that only the reader has, and `toBytes()` gives the file.

## In Rust

```rust
let index = searchworks::Index::build(pages); // Vec<searchworks::Page>
std::fs::write("search.idx", index.to_bytes())?;

let index = searchworks::Index::from_bytes(&std::fs::read("search.idx")?)?;
for hit in index.search("baked pears", 10).hits {
    println!("{} {}", hit.url, hit.title);
}
```

## How it searches

- **Every word has to match**, in the title or the text. Up to 16 different words count; more are ignored.
- **Case, accents and apostrophes make no difference:** `creme` finds "Crème", `dont` finds "don't". Words are split by
  Unicode's rules (UAX #29).
- **A word also finds longer words that start with it,** so results come while typing and `pear` finds "pears".
- **If that finds nothing, one typing slip is forgiven** in words of four letters or more: a letter missing, extra or
  wrong, or two swapped.
- **Best first**, by BM25: rare words count for more, long pages need more matches, and a match in the title counts five
  times one in the text. The word itself beats a longer one, which beats a slip.
- **The index file is checked as it is read**, so a damaged one is an error, not a crash.

## What it can't do yet

- **Read HTML.** Take the text out of the pages first.
- **Other forms of a word.** `baking` doesn't find "bake", nor `strasse` "Straße"; there are no stemmers or synonyms.
- **Phrases.** Quotation marks are ignored.
- **Chinese, Japanese and Thai words.** Their characters are looked up one by one, so a query finds pages that have
  them all, together or not.
- **Very large sites.** The whole index is loaded, text included, before the first search: 1.8 MB gzipped for 1,000
  long pages (below).

What comes next is in [IDEAS.md](../../IDEAS.md).

## How it compares

Measured on the documentation pages of a real site (parts of [MDN](https://github.com/mdn/content), about 700 words a
page) under Node on an Apple M2 Max, load average 5, against [MiniSearch](https://github.com/lucaong/minisearch) 7.2.0
and [Lunr](https://lunrjs.com) 2.3.9. All three search titles and text, match the starts of words, forgive a slip and
have the page's text at hand to show; only SearchWorks picks out the lines around a match, which is part of its time.

| 4,247 pages, 19 MB as JSON | SearchWorks | MiniSearch | Lunr |
|---|---|---|---|
| Index file, gzipped | **7.3 MB** | 8.2 MB | 14.0 MB |
| Build it | **0.65 s** | 1.3 s | 3.1 s |
| Load it, once fetched | **10 ms** | 239 ms | 304 ms |
| Search, median of a few whole words | 1 to 2 ms | **0.2 to 0.9 ms** | 0.4 to 4 ms |
| Search, slowest while typing | **2 ms** | 21 ms | 63 ms |
| A page's own title finds it first, of 500 | 481 | **497** | 280 |

With 1,000 pages the index is 5.5 MB (1.8 MB gzipped) and loads in 3 ms; with 100 it is 0.6 MB (0.2 MB). The engine is
267 KB of WebAssembly (116 KB gzipped); MiniSearch and Lunr are smaller scripts.

[Pagefind](https://pagefind.app) 1.6.0 splits its index and fetches only the parts a search needs: by the sizes of its
files, about 0.16 MB for a first one-word search of the 4,247 pages with ten results. **For a
public site of more than a hundred or so pages, take Pagefind.** SearchWorks fits a small site, pages that must be
searched offline or as fast as someone types, documents only the reader has (`Index.build` in the browser), and search
inside a Rust program.

## Licences

SearchWorks is MIT OR Apache-2.0. The Unicode tables of the unicode-normalization crate are built in, under the Unicode
License: ship [LICENSE-unicode](LICENSE-unicode) with a searchworks binary or the WebAssembly (`just searchworks wasm`
puts it in `pkg/web/`).
