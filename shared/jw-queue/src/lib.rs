//! jw-queue: the machine's job queue. Heavy jobs (painting frames, encoding video, transcribing) take a ticket in
//! the lane for the hardware they load, and run one at a time per lane, first come first served, whichever tool or
//! process they come from. A job that is already queued or running is not started twice. Checking a change (`just ci`)
//! is such a job too, for every core.
//!
//! The queue is one folder for the whole machine, `~/.just-works/queue/<lane>/`, wherever the store is: a command
//! with a store of its own (`JUST_WORKS_HOME`) still waits its turn with everyone else. Only `JW_QUEUE_HOME` moves
//! it, for tests and sandboxes that must not touch the machine's queue. A ticket is two files: `<n>.json`
//! (what the job is, for `jw queue`) and `<n>.lock`, which its process holds an OS file lock on for as long as the
//! ticket lives. The operating system lets go of that lock when the process ends, however it ends, so a ticket whose
//! lock can be taken belongs to a dead job and is removed: no heartbeats, timeouts or process ids to go stale.
//! A waiting job blocks on the lock of the ticket just ahead of it and wakes the moment that one finishes or dies.
//! Changes to a lane's tickets are made holding `<lane>/lane.lock`.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::SystemTime;

/// Every error is a sentence for the person at the command line.
pub type Result<T> = std::result::Result<T, String>;

/// What one heavy job at a time should have to itself. The order is the one lanes are taken in: a job that holds one
/// may wait only for a later one ([`take`]), so no two jobs can ever wait for each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lane {
    /// The checks of a change (`just ci`) and other heavy builds: every core, for minutes. First, since a check may
    /// run jobs of every other lane.
    Check,
    /// Painting and other graphics work: on the GPU where there is one, else on every core.
    Gpu,
    /// Video encoding (the hardware encoder, or x264 on every core).
    Encode,
    /// Speech recognition.
    Transcribe,
}

impl Lane {
    pub const ALL: [Lane; 4] = [Lane::Check, Lane::Gpu, Lane::Encode, Lane::Transcribe];

    pub fn name(self) -> &'static str {
        match self {
            Lane::Check => "check",
            Lane::Gpu => "gpu",
            Lane::Encode => "encode",
            Lane::Transcribe => "transcribe",
        }
    }
}

impl fmt::Display for Lane {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.pad(self.name())
    }
}

impl FromStr for Lane {
    type Err = String;
    fn from_str(s: &str) -> Result<Lane> {
        Lane::ALL
            .into_iter()
            .find(|l| l.name() == s)
            .ok_or_else(|| {
                let names = Lane::ALL.map(Lane::name).join(", ");
                format!("{s:?} is not a lane: {names}")
            })
    }
}

/// What a ticket is for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Job {
    /// The tool that runs it.
    pub tool: String,
    /// What it is, for people: `render pulse, frames 0..48`.
    pub what: String,
    /// The same job, whoever asks for it: a second ticket with a key already in the lane is refused.
    pub key: String,
}

/// A live ticket, as `jw queue` shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub lane: Lane,
    pub ticket: u64,
    #[serde(flatten)]
    pub job: Job,
    pub pid: u32,
    /// The folder its process was in when it joined; none in a ticket from before this was written down.
    #[serde(default)]
    pub folder: Option<PathBuf>,
    pub queued: String,
    /// When it started running; none while it waits.
    #[serde(default)]
    pub started: Option<String>,
}

/// The queue folder.
#[derive(Clone, Debug)]
pub struct Queue {
    dir: PathBuf,
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", path.display())
}

/// How long ago `stamp` was, for people: `42s`, `3m 5s`, `2h 10m`.
pub fn since(stamp: &str) -> String {
    let Ok(then) = humantime::parse_rfc3339(stamp) else {
        return stamp.to_string();
    };
    let s = SystemTime::now()
        .duration_since(then)
        .map_or(0, |d| d.as_secs());
    match s {
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, s % 3600 / 60),
    }
}

fn stamp() -> String {
    humantime::format_rfc3339_seconds(SystemTime::now()).to_string()
}

/// Write a small file whole or not at all.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(".{name}.{}", std::process::id()));
    fs::write(&tmp, bytes).map_err(io(&tmp))?;
    fs::rename(&tmp, path).map_err(io(path))
}

impl Queue {
    /// The machine's queue: `$JW_QUEUE_HOME`, or `~/.just-works/queue` whatever `JUST_WORKS_HOME` says.
    pub fn open() -> Queue {
        let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        match var("JW_QUEUE_HOME") {
            Some(dir) => Queue::at(Path::new(&dir)),
            None => {
                let home = var("HOME")
                    .or_else(|| var("USERPROFILE"))
                    .unwrap_or_default();
                Queue::at(&PathBuf::from(home).join(".just-works").join("queue"))
            }
        }
    }

    pub fn at(dir: &Path) -> Queue {
        Queue {
            dir: dir.to_path_buf(),
        }
    }

    fn lane_dir(&self, lane: Lane) -> PathBuf {
        self.dir.join(lane.name())
    }

    fn ticket_path(&self, lane: Lane, n: u64, ext: &str) -> PathBuf {
        self.lane_dir(lane).join(format!("{n:012}.{ext}"))
    }

    /// Hold the lane's lock (until the file is dropped): every change to its tickets is made holding it.
    fn hold_lane(&self, lane: Lane) -> Result<File> {
        let dir = self.lane_dir(lane);
        fs::create_dir_all(&dir).map_err(io(&dir))?;
        let path = dir.join("lane.lock");
        let f = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&path)
            .map_err(io(&path))?;
        f.lock().map_err(io(&path))?;
        Ok(f)
    }

    /// The lane's live tickets in order, removing dead ones. Call holding the lane.
    fn live(&self, lane: Lane) -> Result<Vec<Entry>> {
        let dir = self.lane_dir(lane);
        let mut numbers = Vec::new();
        let mut infos = Vec::new();
        for e in fs::read_dir(&dir).map_err(io(&dir))?.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some((n, ext)) = name.split_once('.')
                && let Ok(n) = n.parse::<u64>()
            {
                match ext {
                    "lock" => numbers.push(n),
                    "json" => infos.push(n),
                    _ => {}
                }
            }
        }
        numbers.sort_unstable();
        // a description whose ticket was never made (its job stopped while joining)
        for n in infos.into_iter().filter(|n| !numbers.contains(n)) {
            let _ = fs::remove_file(self.ticket_path(lane, n, "json"));
        }
        let mut live = Vec::new();
        for n in numbers {
            let lock = self.ticket_path(lane, n, "lock");
            let Ok(f) = File::open(&lock) else { continue };
            match f.try_lock() {
                // nobody holds it: its job is over
                Ok(()) => {
                    let _ = fs::remove_file(self.ticket_path(lane, n, "json"));
                    let _ = fs::remove_file(&lock);
                }
                Err(TryLockError::WouldBlock) => {
                    // a ticket with no description is being given back right now
                    if let Ok(text) = fs::read_to_string(self.ticket_path(lane, n, "json"))
                        && let Ok(entry) = serde_json::from_str::<Entry>(&text)
                    {
                        live.push(entry);
                    }
                }
                Err(TryLockError::Error(e)) => return Err(format!("{}: {e}", lock.display())),
            }
        }
        Ok(live)
    }

    /// The lane's live tickets, first (running) to last.
    pub fn lane(&self, lane: Lane) -> Result<Vec<Entry>> {
        let _held = self.hold_lane(lane)?;
        self.live(lane)
    }

    /// Every lane's live tickets.
    pub fn status(&self) -> Result<Vec<Entry>> {
        let mut all = Vec::new();
        for lane in Lane::ALL {
            all.extend(self.lane(lane)?);
        }
        Ok(all)
    }

    /// Take a ticket at the back of `lane`. Refused if a live ticket there has the same key.
    pub fn join(&self, lane: Lane, job: Job) -> Result<Ticket> {
        let _held = self.hold_lane(lane)?;
        if let Some(e) = self.live(lane)?.into_iter().find(|e| e.job.key == job.key) {
            return Err(format!(
                "{} {} is already {} in the {lane} lane (ticket {}, process {}): `jw queue` shows the queue",
                e.job.tool,
                e.job.what,
                if e.started.is_some() {
                    "running"
                } else {
                    "waiting"
                },
                e.ticket,
                e.pid
            ));
        }
        let next = self.lane_dir(lane).join("next");
        let n = fs::read_to_string(&next)
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(1);
        write_atomic(&next, format!("{}\n", n + 1).as_bytes())?;
        let entry = Entry {
            lane,
            ticket: n,
            job,
            pid: std::process::id(),
            folder: std::env::current_dir().ok(),
            queued: stamp(),
            started: None,
        };
        let mut ticket = Ticket {
            queue: self.clone(),
            entry,
            lock: None,
        };
        ticket.describe()?;
        let path = self.ticket_path(lane, n, "lock");
        let lock = OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&path)
            .map_err(io(&path))?;
        lock.lock().map_err(io(&path))?;
        ticket.lock = Some(lock);
        Ok(ticket)
    }
}

/// A place in a lane, held until dropped (or until its process ends).
#[derive(Debug)]
pub struct Ticket {
    queue: Queue,
    entry: Entry,
    lock: Option<File>,
}

impl Ticket {
    pub fn entry(&self) -> &Entry {
        &self.entry
    }

    fn describe(&self) -> Result<()> {
        let path = self
            .queue
            .ticket_path(self.entry.lane, self.entry.ticket, "json");
        let text = serde_json::to_string_pretty(&self.entry).map_err(|e| e.to_string())?;
        write_atomic(&path, text.as_bytes())
    }

    /// The live tickets ahead of this one.
    pub fn ahead(&self) -> Result<Vec<Entry>> {
        let mut live = self.queue.lane(self.entry.lane)?;
        live.retain(|e| e.ticket < self.entry.ticket);
        Ok(live)
    }

    /// Wait until this ticket is first in its lane, then mark it running. `waiting` hears the ticket that runs
    /// meanwhile and how many are ahead, whenever that changes.
    pub fn wait(&mut self, mut waiting: impl FnMut(&Entry, usize)) -> Result<()> {
        let lane = self.entry.lane;
        let mut heard = None;
        loop {
            let wait_on = {
                let _held = self.queue.hold_lane(lane)?;
                let live = self.queue.live(lane)?;
                let pos = live
                    .iter()
                    .position(|e| e.ticket == self.entry.ticket)
                    .ok_or(format!(
                        "ticket {} has left the {lane} lane",
                        self.entry.ticket
                    ))?;
                if pos == 0 {
                    break;
                }
                // opened while holding the lane, locked after letting go of it; gone already: look again
                let just_ahead = self.queue.ticket_path(lane, live[pos - 1].ticket, "lock");
                File::open(&just_ahead)
                    .ok()
                    .map(|f| (live[0].clone(), pos, f))
            };
            let Some((first, pos, just_ahead)) = wait_on else {
                continue;
            };
            if heard != Some((first.ticket, pos)) {
                waiting(&first, pos);
                heard = Some((first.ticket, pos));
            }
            // returns once that ticket is given back or its process ends
            just_ahead
                .lock()
                .map_err(|e| format!("waiting in the {lane} lane: {e}"))?;
        }
        self.entry.started = Some(stamp());
        self.describe()
    }
}

impl Drop for Ticket {
    fn drop(&mut self) {
        if let Some(lock) = self.lock.take() {
            let (lane, n) = (self.entry.lane, self.entry.ticket);
            // the description first: a lock file with none is a ticket being given back
            let _ = fs::remove_file(self.queue.ticket_path(lane, n, "json"));
            let _ = fs::remove_file(self.queue.ticket_path(lane, n, "lock"));
            drop(lock);
        }
    }
}

/// The environment variable that tells a child process which lanes its parent already holds a ticket in
/// (`gpu,encode`): a job started by a job that holds its lane runs at once, inside the parent's turn, instead of
/// queueing behind it for ever. `jw queue run` sets it for the command it runs.
pub const HELD: &str = "JW_QUEUE_HELD";

/// The lanes the process that started this one holds ([`HELD`]).
pub fn held() -> Vec<Lane> {
    std::env::var(HELD)
        .unwrap_or_default()
        .split(',')
        .filter_map(|l| l.parse().ok())
        .collect()
}

/// [`HELD`]'s value for a child of a process that holds `lane` (and whatever its own parent held).
pub fn held_with(lane: Lane) -> String {
    let mut lanes = held();
    if !lanes.contains(&lane) {
        lanes.push(lane);
    }
    lanes.iter().map(|l| l.name()).collect::<Vec<_>>().join(",")
}

/// Whether a job started by one that holds `held` runs in `lane` at once, inside that turn, or has to join. Joining a
/// lane that comes before one it holds is refused: with one job holding `gpu` and waiting for `check`, and another
/// holding `check` and waiting for `gpu`, neither would ever run.
fn inside(held: &[Lane], lane: Lane) -> Result<bool> {
    if held.contains(&lane) {
        return Ok(true);
    }
    match held.iter().max() {
        Some(last) if *last > lane => Err(format!(
            "this was started inside a turn in the {last} lane, and what holds that may not wait for the {lane} lane: \
             two such jobs could wait for each other for ever. Start it without `jw queue run {last}`: it takes the \
             turns it needs itself"
        )),
        _ => Ok(false),
    }
}

/// A turn in a lane, given back when dropped.
#[derive(Debug)]
pub struct Turn {
    /// None inside the turn of the job that started this one.
    _ticket: Option<Ticket>,
    /// Whether it had to wait, so that what was read before may have changed.
    pub waited: bool,
}

/// Take a turn in `lane`: join at the back, say on standard error what it waits for, and return when first. Inside a
/// job that already holds the lane ([`held`]) that is at once; inside one that holds a later lane it is refused.
pub fn take(lane: Lane, job: Job) -> Result<Turn> {
    let mut waited = false;
    if inside(&held(), lane)? {
        return Ok(Turn {
            _ticket: None,
            waited,
        });
    }
    let tool = job.tool.clone();
    let mut ticket = Queue::open().join(lane, job)?;
    ticket.wait(|first, ahead| {
        waited = true;
        // A job that has only just become first may not have said so yet.
        let began = first.started.as_ref().unwrap_or(&first.queued);
        eprintln!(
            "{tool}: waiting in the {lane} lane ({ahead} ahead), and starts by itself when its turn comes; running: \
             {} {} (process {}, for {}, since {began})",
            first.job.tool,
            first.job.what,
            first.pid,
            since(began)
        )
    })?;
    Ok(Turn {
        _ticket: Some(ticket),
        waited,
    })
}

/// Run `work` in a turn in `lane` ([`take`]), given back however `work` ends.
pub fn run<T>(lane: Lane, job: Job, work: impl FnOnce() -> Result<T>) -> Result<T> {
    let _turn = take(lane, job)?;
    work()
}

#[cfg(test)]
mod tests;
