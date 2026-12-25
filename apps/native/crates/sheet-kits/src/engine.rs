//! Runs a kit's source in processes of their own: an interpreter with no files, network or
//! database, which stops when a kit computes too long or takes too much memory. Several draw
//! one kit together, since its components do not depend on each other.

use std::cell::Cell;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel, sync_channel};
use std::time::{Duration, Instant};

use rquickjs::{CatchResultExt, CaughtError, Context, Ctx, Function, Promise, Value as Js};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Atom, DEFAULT, Item, Kit, Layer, Skipped, Token, store::Sources};

/// The argument that makes this program a kit worker.
pub const WORKER: &str = "--kit-worker";
const RUNTIME: &str = include_str!("runtime.js");
/// How long one component may take to draw.
const TIME: Duration = Duration::from_secs(6);
/// How long a worker may stay silent: a little more, for one that cannot stop itself.
const SILENCE: Duration = Duration::from_secs(10);
const MEMORY: usize = 512 << 20;
/// The worker parses and draws on this stack, deeper than a main thread has.
const STACK: usize = 64 << 20;
const WORKERS: usize = 8;
/// Fewer components than this are not worth another worker.
const SHARE: usize = 6;

const SLOW: &str = "It took too long to draw.";
const LARGE: &str = "It used too much memory.";
const STOPPED: &str = "Stopped. Nothing was added.";

/// Calls by name with JSON in and out, and icons, which are drawn here.
const CALLS: &str = "
const icon = globalThis.__icon, icons = new Map();
globalThis.__icon = (library, name) => {
  const key = `${library}/${name}`;
  if (!icons.has(key)) { const found = icon(library, name); icons.set(key, found ? JSON.parse(found) : undefined); }
  return icons.get(key);
};
globalThis.__call = (name, args) => {
  const text = (v) => JSON.stringify(v ?? null), got = SheetKit[name](...JSON.parse(args));
  return got instanceof Promise ? got.then(text) : text(got);
};
";

#[derive(Serialize, Deserialize)]
struct Job {
    kit: Value,
    shared: Option<Value>,
    #[serde(default)]
    jsx: Option<Value>,
}

/// What agents' JSX drew.
#[derive(Debug, Deserialize)]
pub struct Drawn {
    pub nodes: Vec<Layer>,
    uses: Vec<Value>,
}

fn host_icon(library: String, name: String) -> Option<String> {
    let library = sheet_icons::Library::parse(&library)?;
    let draw = |library: sheet_icons::Library, name: &str| {
        let nodes = sheet_icons::nodes(library, name, &sheet_icons::Options::default())?;
        let shapes: Vec<_> = nodes.iter().skip(1).filter_map(|n| n.as_element()).map(|e| json!([e.tag, e.attributes])).collect();
        Some(json!({ "name": name, "viewBox": format!("0 0 {0} {0}", library.view_box()), "nodes": shapes }).to_string())
    };
    draw(library, &name).or_else(|| {
        // Other sets name the same picture a little differently.
        let words: Vec<&str> = name.split('-').collect();
        (1..=words.len()).rev().find_map(|n| {
            let best = sheet_icons::search(&words[..n].join("-"), Some(sheet_icons::Library::Lucide), 1).pop()?;
            draw(best.library, &best.name)
        })
    })
}

/// Why a call gave nothing. After `Spent` the interpreter is in no state to go on.
#[derive(Debug)]
pub(crate) enum Failure {
    Kit(String),
    Spent(&'static str),
}

pub(crate) struct Runtime {
    context: Context,
    until: Rc<Cell<Instant>>,
}

impl Runtime {
    pub(crate) fn new() -> Result<Runtime, String> {
        let broken = |e: rquickjs::Error| format!("The kit reader could not start ({e}).");
        let engine = rquickjs::Runtime::new().map_err(broken)?;
        engine.set_memory_limit(MEMORY);
        engine.set_max_stack_size(STACK - (8 << 20));
        let until = Rc::new(Cell::new(Instant::now() + TIME));
        let end = until.clone();
        engine.set_interrupt_handler(Some(Box::new(move || Instant::now() > end.get())));
        let context = Context::full(&engine).map_err(broken)?;
        context.with(|ctx| {
            ctx.globals().set("__icon", Function::new(ctx.clone(), host_icon)?)?;
            ctx.eval::<(), _>(RUNTIME)?;
            ctx.eval::<(), _>(CALLS)
        }).map_err(broken)?;
        Ok(Runtime { context, until })
    }

    /// `SheetKit.<name>(...args)` as JSON, waiting for a promise.
    pub(crate) fn call(&mut self, name: &str, args: &Value) -> Result<Value, Failure> {
        self.until.set(Instant::now() + TIME);
        let text = self.context.with(|ctx| {
            let run = |ctx: &Ctx<'_>| -> rquickjs::Result<String> {
                let call: Function = ctx.globals().get("__call")?;
                let got: Js = call.call((name, args.to_string()))?;
                if got.is_promise() { got.get::<Promise>()?.finish() } else { got.get() }
            };
            run(&ctx).catch(&ctx).map_err(|e| {
                let said = match e {
                    CaughtError::Exception(e) => {
                        let kind: String = e.get("name").unwrap_or_default();
                        format!("{kind}: {}", e.message().unwrap_or_default())
                    }
                    CaughtError::Error(rquickjs::Error::WouldBlock) => "The kit is waiting on something that never happens.".into(),
                    CaughtError::Error(e) => e.to_string(),
                    CaughtError::Value(v) => v.as_string().and_then(|s| s.to_string().ok()).unwrap_or_else(|| "It stopped without a reason.".into()),
                };
                if Instant::now() > self.until.get() { Failure::Spent(SLOW) }
                else if said.contains("out of memory") { Failure::Spent(LARGE) }
                else { Failure::Kit(said) }
            })
        })?;
        serde_json::from_str(&text).map_err(|e| Failure::Kit(e.to_string()))
    }
}

fn say(value: &Value) {
    let mut out = std::io::stdout().lock();
    // A closed pipe means nobody is waiting for the kit any more.
    if writeln!(out, "{value}").and_then(|()| out.flush()).is_err() {
        std::process::exit(1);
    }
}

/// Opens the kit, then draws each component its parent names until there are no more.
fn work(job: Job, names: impl Iterator<Item = String>) -> Result<(), Failure> {
    let mut runtime = Runtime::new().map_err(Failure::Kit)?;
    runtime.call("open", &json!([job.kit, job.shared]))?;
    if let Some(jsx) = &job.jsx {
        say(&json!({ "drawn": runtime.call("jsx", &json!([jsx]))? }));
        return Ok(());
    }
    say(&json!({ "tokens": runtime.call("tokens", &json!([]))?, "names": runtime.call("catalogue", &json!([]))? }));
    for name in names {
        match runtime.call("component", &json!([name])) {
            Ok(item) => say(&json!({ "item": item })),
            Err(Failure::Kit(reason)) => say(&json!({ "skipped": plain(&reason) })),
            Err(spent) => return Err(spent),
        }
    }
    Ok(())
}

/// The child's side: one job from stdin and then names, each answered with a line on stdout.
pub fn worker() -> i32 {
    let run = || {
        let mut lines = std::io::stdin().lines().map_while(Result::ok);
        let Some(job) = lines.next() else { return 1 };
        let done = serde_json::from_str::<Job>(&job).map_err(|e| Failure::Kit(e.to_string())).and_then(|job| work(job, lines));
        let error = match done {
            Ok(()) => return 0,
            Err(Failure::Kit(reason)) => plain(&reason),
            Err(Failure::Spent(reason)) => reason.into(),
        };
        say(&json!({ "error": error }));
        1
    };
    std::thread::Builder::new().stack_size(STACK).spawn(run).ok().and_then(|t| t.join().ok()).unwrap_or(1)
}

/// Why a component can't be drawn, for a person. Code that trips over a value it was never
/// given wants data its kit has no example of.
fn plain(error: &str) -> String {
    if error.starts_with("TypeError") {
        return "It needs data its kit gives no example of.".into();
    }
    error.lines().next().unwrap_or_default().trim_start_matches("Error: ").to_owned()
}

struct Worker {
    child: Child,
    input: ChildStdin,
    answers: Receiver<String>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    /// A worker that has begun `job`, one line of JSON.
    fn start(job: &str) -> Result<Worker, String> {
        let failed = |e: std::io::Error| format!("The kit reader could not start ({e}).");
        let program = match std::env::var_os("SHEET_KIT_WORKER") {
            Some(program) => program.into(),
            // On Linux this still names the running program after an update replaced its file.
            None if cfg!(target_os = "linux") => "/proc/self/exe".into(),
            None => std::env::current_exe().map_err(failed)?,
        };
        let mut child = Command::new::<std::path::PathBuf>(program).args(["mcp", WORKER]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(failed)?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else { return Err("The kit reader could not start.".into()) };
        let (lines, answers) = sync_channel(4);
        std::thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if lines.send(line).is_err() { break }
            }
        });
        let mut worker = Worker { child, input, answers };
        worker.tell(job)?;
        Ok(worker)
    }

    fn tell(&mut self, line: &str) -> Result<(), String> {
        writeln!(self.input, "{line}").and_then(|()| self.input.flush()).map_err(|e| format!("The kit reader stopped ({e})."))
    }

    /// Its next line. An error is the worker's own, or why it was stopped.
    fn answer(&self, stop: &AtomicBool) -> Result<Value, String> {
        let asked = Instant::now();
        loop {
            match self.answers.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => {
                    let value: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
                    return match value["error"].as_str() { Some(error) => Err(error.to_owned()), None => Ok(value) };
                }
                Err(_) if stop.load(Ordering::Relaxed) => return Err(STOPPED.into()),
                Err(RecvTimeoutError::Disconnected) => return Err("It needs more than the kit reader can give it.".into()),
                Err(RecvTimeoutError::Timeout) if asked.elapsed() > SILENCE => return Err(SLOW.into()),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// Adds a component a drawing uses. Its own page knows its best default content, and any use
/// that fills its slot needs it to have one.
fn keep_atom(kit: &mut Kit, mut value: Value, own_item: bool) -> Option<String> {
    let own = value["own"] == true;
    value["kit"] = json!(if own { &kit.id } else { DEFAULT });
    let atom: Atom = serde_json::from_value(value).ok()?;
    let key = kit.atom_key(&atom.symbol, own);
    let better = match kit.atoms.get(&key) {
        None => true,
        Some(had) if had.slot == atom.slot => own_item,
        Some(_) => atom.slot,
    };
    if better {
        kit.atoms.insert(key.clone(), atom);
    }
    Some(key)
}

fn job(sources: &Sources, jsx: Option<Value>) -> Result<String, String> {
    let shared = (sources.id != DEFAULT).then(|| crate::store::shadcn_sources().and_then(|s| serde_json::to_value(s).ok())).flatten();
    let kit = serde_json::to_value(sources).map_err(|e| e.to_string())?;
    serde_json::to_string(&Job { kit, shared, jsx }).map_err(|e| e.to_string())
}

/// What workers say as they draw a kit together.
enum Said {
    /// The kit's variables, and how many components it has.
    Opened(Value, usize),
    Drew(usize, Value),
    Skipped(usize, Skipped),
    Failed(String),
}

/// One worker's share: components from `next` until none are left. One that brings the worker
/// down costs only itself, and a new worker goes on after it.
fn share(job: &str, next: &AtomicUsize, stop: &AtomicBool, say: &dyn Fn(Said)) -> Result<(), String> {
    loop {
        let mut worker = Worker::start(job)?;
        let mut opened = worker.answer(stop)?;
        let names: Vec<String> = serde_json::from_value(opened["names"].take()).map_err(|e| e.to_string())?;
        say(Said::Opened(opened["tokens"].take(), names.len()));
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(name) = names.get(i).filter(|_| !stop.load(Ordering::Relaxed)) else { return Ok(()) };
            match worker.tell(name).and_then(|()| worker.answer(stop)) {
                Ok(mut line) => match line["skipped"].as_str() {
                    Some(reason) => say(Said::Skipped(i, Skipped { name: name.clone(), reason: reason.into() })),
                    None => say(Said::Drew(i, line["item"].take())),
                },
                Err(reason) => {
                    say(Said::Skipped(i, Skipped { name: name.clone(), reason }));
                    break;
                }
            }
        }
    }
}

/// Draws every component of a kit. `progress` hears how many are done and stops it with false.
pub fn compile(sources: &Sources, mut kit: Kit, progress: &mut dyn FnMut(usize, usize) -> bool) -> Result<Kit, String> {
    kit.drawing = crate::DRAWING;
    let job = job(sources, None)?;
    let (next, stop) = (AtomicUsize::new(0), AtomicBool::new(false));
    let parts = sources.items.iter().filter(|i| i["type"] != "registry:example").count();
    let workers = std::thread::available_parallelism().map_or(2, usize::from).min(WORKERS).min(parts.div_ceil(SHARE)).max(1);
    let (mut total, mut done) = (0, Vec::new());
    let mut failure = None;
    std::thread::scope(|scope| {
        let (send, inbox) = channel();
        for _ in 0..workers {
            let (send, job, next, stop) = (send.clone(), &job, &next, &stop);
            scope.spawn(move || {
                // The kit is given up on once nobody listens.
                let say = |said| { let _ = send.send(said); };
                if let Err(e) = share(job, next, stop, &say) { say(Said::Failed(e)) }
            });
        }
        drop(send);
        loop {
            match inbox.recv_timeout(Duration::from_millis(100)) {
                Ok(Said::Opened(tokens, names)) => {
                    total = names;
                    if kit.tokens.is_empty() {
                        kit.tokens = serde_json::from_value::<std::collections::BTreeMap<String, Token>>(tokens).unwrap_or_default();
                    }
                }
                Ok(Said::Drew(i, item)) => done.push((i, Ok(item))),
                Ok(Said::Skipped(i, skipped)) => done.push((i, Err(skipped))),
                Ok(Said::Failed(e)) => { failure.get_or_insert(e); }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if !stop.load(Ordering::Relaxed) && !progress(done.len(), total) {
                stop.store(true, Ordering::Relaxed);
            }
        }
    });
    if stop.into_inner() {
        return Err(STOPPED.into());
    }
    // One worker that could not start leaves its share to the others.
    if let Some(reason) = failure.filter(|_| total == 0 || done.len() < total) {
        return Err(reason);
    }
    // Workers finish in any order. The kit is put together in its own.
    done.sort_by_key(|(i, _)| *i);
    for (_, drew) in done {
        let mut value = match drew {
            Ok(value) => value,
            Err(skipped) => { kit.skipped.push(skipped); continue }
        };
        let (atom, uses) = (value["atom"].take(), value["uses"].take());
        let Ok(mut item) = serde_json::from_value::<Item>(value) else { continue };
        for used in uses.as_array().into_iter().flatten() {
            keep_atom(&mut kit, used.clone(), false);
        }
        item.atom = keep_atom(&mut kit, atom, true);
        kit.items.push(item);
    }
    kit.items.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));
    if kit.items.is_empty() {
        let why = kit.skipped.first().map(|s| format!(" {}: {}", s.name, s.reason)).unwrap_or_default();
        return Err(format!("None of {}'s components can be drawn without a browser.{why}", kit.name));
    }
    Ok(kit)
}

/// Draws `code`, JSX that uses the kit's components, for a parent `width` pixels wide. Linked
/// components it needs are added to `kit`.
pub fn draw(sources: &Sources, kit: &mut Kit, code: &str, width: f64, open: bool, loose: bool) -> Result<Vec<Layer>, String> {
    let worker = Worker::start(&job(sources, Some(json!({ "code": code, "width": width, "open": open, "loose": loose })))?)?;
    let mut line = worker.answer(&AtomicBool::new(false))?;
    let drawn: Drawn = serde_json::from_value(line["drawn"].take()).map_err(|_| "The kit reader gave no answer. Try again.")?;
    for used in drawn.uses {
        keep_atom(kit, used, false);
    }
    Ok(drawn.nodes)
}
