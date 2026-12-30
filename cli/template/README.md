# __title__

__summary__

**Free to copy.** MIT OR Apache-2.0, like the rest of just-works. Take the code, the crate or just the idea.

## On the command line

```sh
just __tool__ cli tidy notes.txt                 # save the result in the store and print its id
just __tool__ cli tidy notes.txt --out tidy.txt  # and write it here too
```

The input can be a path, store id or `@name` ([the store](../../docs/store.md)).

## In a browser

```js
import init, { tidy } from './pkg/web/__ident___wasm.js';
await init();
const text = tidy('some text  \n');
```

`just __tool__ wasm` builds `pkg/web/`.

## In Rust

```rust
let text = __ident__::tidy("some text  \n");
```
