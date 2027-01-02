# The queue

Some jobs load the machine, or one part of it, so heavily that two at once only make both slower: checking a change,
painting frames, encoding video, transcribing. On one machine they take turns through one queue,
`~/.just-works/queue`, whichever tool, agent or terminal they come from, and wherever its [store](store.md) is: a
command run with a store of its own (`JUST_WORKS_HOME`) still waits for everyone else. Only `JW_QUEUE_HOME` moves the
queue, for tests and sandboxes that must not touch the machine's. The shared crate
[`jw-queue`](../shared/jw-queue) is the queue; `jw queue` shows it.

| lane | what runs in it |
|---|---|
| `check` | `just ci`, and any other heavy build |
| `gpu` | painting and other graphics work: on the GPU where there is one, else on every core |
| `encode` | video encoding (the hardware encoder, or x264 on every core) |
| `transcribe` | speech recognition |

The rules:

- **One job per lane at a time, first come first served.** A job takes a ticket at the back of its lane and runs
  when every ticket ahead of it is done. While it waits it says on standard error what is running and since when,
  and again only when that changes.
- **No second copy.** A ticket has a key that says which job it is (for `cueworks render`, the frames it makes); a
  second ticket with a key already in the lane is refused, and says who holds it.
- **Lanes are taken in the order of the table.** A job that holds one may wait for a later one, never for an earlier
  one: that is refused before it joins. So no two jobs can wait for each other. `just ci` holds `check` while a check
  it runs takes its turn in `gpu`; `jw queue run gpu -- just ci` would be the other way round, and is refused.
- **A dead job leaves nothing behind.** A ticket's process holds an operating-system lock on it, and the system lets
  go of that lock when the process ends, however it ends (finished, killed, crashed, the machine slept). A ticket
  whose lock is free is removed the next time anyone looks, and the job waiting behind it wakes at once. Nothing
  depends on timeouts, heartbeats or process ids. Programs a killed job had started are not the job: stop them too, or
  they go on beside the next one.

## `just ci`

Just run it. It takes its turn in the `check` lane itself, also when `just merge` of several runs it, so there is
nothing to look for or wait for first.

- It waits only when there is a long check to run (a tool's, or `just check-cli`). Commit addresses, formatting, `just
  privacy` and `just deps` take seconds and go before the wait; a run whose long checks all passed before never waits.
- When it had to wait, it starts over once its turn comes, as a new `just ci`: the files, the commit, `main`, the
  remembered passes and the planner itself are read as they are then. What another worktree passed meanwhile is not run
  again, and the wait is in none of the times it reports or records.
- Each worktree has its own turn. The same run in the same worktree, with nothing changed since, is refused while the
  first is running or waiting.
- `just merge` of several refuses to start inside a turn, for the same reason as the order of the lanes.

A worktree from before the `check` lane runs its checks without a turn until it has merged `main`.

## On the command line

```sh
jw queue                                   # each lane: what runs, what waits, for how long (--json for scripts)
jw queue run gpu -- cargo bench -p brushworks   # any command, with a ticket in a lane
jw queue run check -- cargo build --release # any other heavy build, in turn with every `just ci`
jw queue run gpu --key bench-paint -- ./bench.sh # --key: what makes two runs the same job
                                                 # (default: the command and the folder)
```

A command that queues for a lane itself (`cueworks render`, `cueworks encode`) needs no `jw queue run` around it. If
it gets one for the same lane anyway it runs inside that turn: `jw queue run` tells its command which lanes it holds
(`JW_QUEUE_HELD=gpu`), and a job in a held lane doesn't queue again.

`jw queue run` is how a script, a benchmark or an agent that is not a just-works tool takes its turn: benchmarks
run through the `gpu` lane are not slowed by a render that started at the same moment.

## In a tool

Only a tool's command line queues; its library and WebAssembly binding never do. Wrap the heavy part of a verb:

```rust
let job = jw_queue::Job { tool: "cueworks".into(), what: "render pulse, frames 0..48".into(), key: id.clone() };
jw_queue::run(jw_queue::Lane::Gpu, job, || render(...))?;
```

Queue only the heavy part: building a film crate, reading inputs and writing the store happen outside it, and so does
a turn in another lane.

## How it works

A lane is a folder, `queue/<lane>/`. A ticket is two files, `<n>.json` (the job, its process and folder, when it
joined and started) and `<n>.lock`, which its process holds an exclusive lock on (`flock` on Unix, `LockFileEx` on
Windows) until it gives the ticket back. Numbers come from `queue/<lane>/next` and are never reused, so they order the
lane. Every change to a lane is made holding `queue/<lane>/lane.lock`. A waiting ticket blocks on the lock of the ticket
just ahead of it, so it wakes the moment that one is given back or its process dies, without polling.
